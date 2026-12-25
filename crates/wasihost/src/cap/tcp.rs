//! `tcp.connect` version 1: a stream to one of the targets named on the command line.
//!
//! The parameters are the target, octet for octet one of the grants. `Opened` follows the TCP connect; `Data` goes
//! both ways under the credit rules. Each direction ends by itself: the target's end of stream becomes `End`, the
//! client's `End` shuts the socket's write side, and the channel closes when both have happened. A connection that
//! breaks fails its channel. When the client closes the channel, what it had sent is written to the socket first, for
//! as long as the target takes it in reasonable time, and what the target still sends is thrown away for a short while,
//! so that closing does not reset the connection; before `Opened`, the connection attempt is abandoned.
//!
//! Each connection has two threads, one for each direction, and both end once the channel is closed, whatever the
//! target does.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::capability::{Capability, Channel, Fault, Sink};
use crate::proto::{Code, MAX_CHANNELS, MAX_DATA};
use crate::server::MAX_CONNECTIONS;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The most connection attempts in progress at once. A channel closed while it is connecting frees its place in the
/// session at once but not its thread, so this is what bounds them.
const MAX_CONNECTING: usize = 64;

/// The most connections of one session that have threads at once: the open channels, and closed ones that are still
/// connecting or writing what was sent. It bounds what opening and closing over and over can hold.
const MAX_SESSION_CONNECTIONS: usize = 4 * MAX_CHANNELS;

/// The same for all sessions together: every channel of every connection, so that reconnecting does not add to it.
const MAX_TOTAL_CONNECTIONS: usize = MAX_CONNECTIONS * MAX_CHANNELS;

/// The capability. It connects to nothing that is not in its list.
#[derive(Clone, Debug)]
pub struct TcpConnect {
    targets: Vec<String>,
    connecting: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
}

/// One of a bounded number of places, given back on drop.
struct Place(Arc<AtomicUsize>);

impl Place {
    /// One of `most` places counted by `count`, `None` when they are all taken.
    fn take(count: &Arc<AtomicUsize>, most: usize) -> Option<Self> {
        let place = Self(Arc::clone(count));
        (count.fetch_add(1, Ordering::SeqCst) < most).then_some(place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A connection's places, of its session and of all. Each of its threads holds them.
type Places = Arc<[Place; 2]>;

impl TcpConnect {
    /// Grants these `host:port` targets.
    #[must_use]
    pub fn new(targets: Vec<String>) -> Self {
        Self {
            targets,
            connecting: Arc::default(),
            connections: Arc::default(),
        }
    }

    /// The connections that have threads, in all sessions: those of open channels, and of closed ones that are not
    /// yet let go. Clones count together.
    #[must_use]
    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

/// How long one write to the target may block, and how long in all what was sent before a close may take to be
/// written after it, so that a closed channel is always let go.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long, after all was written, the target's own end is waited for while its input is thrown away. A socket closed
/// with unread input is reset, and a reset loses what was written and not yet delivered.
const DRAIN: Duration = Duration::from_secs(2);

/// How long the reader waits for the target before it looks whether the channel is closed. Closing a channel cannot
/// wake a read that is blocked: shutting down a clone of the socket does not, on Windows.
const LOOK: Duration = Duration::from_millis(100);

/// What the client's side of a channel hands to the socket's writer.
enum Up {
    Data(Vec<u8>),
    End,
}

/// What waits for the writer. The octets are joined, so that what waits costs what its length says however small the
/// messages were; the session takes no more than the window before the writer grants it back.
#[derive(Default)]
struct Waiting {
    data: Vec<u8>,
    end: bool,
    /// The channel is gone: nothing more comes.
    closed: bool,
}

#[derive(Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, change: impl FnOnce(&mut Waiting)) {
        change(&mut self.lock());
        self.changed.notify_one();
    }

    /// Waits for what is next; `None` when the channel is gone and everything was taken.
    fn take(&self) -> Option<Up> {
        let mut w = self.lock();
        loop {
            if !w.data.is_empty() {
                return Some(Up::Data(std::mem::take(&mut w.data)));
            }
            if std::mem::take(&mut w.end) {
                return Some(Up::End);
            }
            if w.closed {
                return None;
            }
            w = self.changed.wait(w).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

struct Tcp {
    queue: Arc<Queue>,
    sink: Sink,
}

impl Channel for Tcp {
    fn data(&mut self, data: Vec<u8>) -> Result<(), Fault> {
        self.queue.put(|w| w.data.extend_from_slice(&data));
        Ok(())
    }

    fn end(&mut self) -> Result<(), Fault> {
        self.queue.put(|w| w.end = true);
        Ok(())
    }
}

impl Drop for Tcp {
    fn drop(&mut self) {
        self.sink.end();
        // The writer finishes what waits and shuts the socket.
        self.queue.put(|w| w.closed = true);
    }
}

fn connect(target: &str) -> Option<TcpStream> {
    target
        .to_socket_addrs()
        .ok()?
        .find_map(|a| TcpStream::connect_timeout(&a, CONNECT_TIMEOUT).ok())
}

fn failed() -> Fault {
    Fault::new(Code::Io, "the connection failed")
}

/// Counts the directions that ended in order; the second closes the channel.
fn direction_ended(ended: &AtomicUsize, sink: &Sink) {
    if ended.fetch_add(1, Ordering::SeqCst) == 1 {
        sink.close();
    }
}

/// Writes all of `data`. Once the channel is closed, no write starts after `deadline`, which the first look at a
/// closed channel sets.
fn write(
    mut writer: &TcpStream,
    mut data: &[u8],
    sink: &Sink,
    deadline: &mut Option<Instant>,
) -> io::Result<()> {
    while !data.is_empty() {
        if sink.is_closed()
            && Instant::now() >= *deadline.get_or_insert_with(|| Instant::now() + WRITE_TIMEOUT)
        {
            return Err(ErrorKind::TimedOut.into());
        }
        match writer.write(data) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// From the client to the socket, until the channel is dropped.
fn upward(writer: &TcpStream, queue: &Queue, sink: &Sink, ended: &AtomicUsize) {
    let mut deadline = None;
    let mut written = true;
    while let Some(up) = queue.take() {
        let done = match up {
            Up::Data(data) => data.chunks(MAX_DATA).try_for_each(|chunk| {
                write(writer, chunk, sink, &mut deadline).map(|()| sink.grant(chunk.len()))
            }),
            Up::End => writer
                .shutdown(Shutdown::Write)
                .map(|()| direction_ended(ended, sink)),
        };
        if done.is_err() {
            sink.fail(failed());
            written = false;
            break;
        }
        // The client's end was the second one: nothing more comes.
        if sink.is_closed() && queue.lock().data.is_empty() {
            break;
        }
    }
    if written {
        drain(writer);
    }
    let _ = writer.shutdown(Shutdown::Both);
}

/// Ends the write side, then reads and discards until the target ends too, the connection breaks or [`DRAIN`] passed.
/// It looks before it reads, as [`downward`] does, and relies on the socket's read timeout.
fn drain(mut socket: &TcpStream) {
    // It may be shut already, by the client's `End`.
    let _ = socket.shutdown(Shutdown::Write);
    let deadline = Instant::now() + DRAIN;
    let mut chunk = std::vec![0u8; 16 * 1024];
    while Instant::now() < deadline {
        match socket
            .peek(&mut chunk[..1])
            .and_then(|_| socket.read(&mut chunk))
        {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted || only_waited(&e) => {}
            Err(_) => break,
        }
    }
}

/// Windows' `ERROR_IO_PENDING`, which a look now and then gives when data arrives as its time runs out.
const IO_PENDING: i32 = 997;

/// Whether a read gave up only because its time passed. Elsewhere than on Windows a timed out connection is a
/// different error from a timed out read, and must stay a failure.
fn only_waited(e: &io::Error) -> bool {
    e.kind() == ErrorKind::WouldBlock
        || (cfg!(windows)
            && (e.kind() == ErrorKind::TimedOut || e.raw_os_error() == Some(IO_PENDING)))
}

/// From the socket to the client, until the target ends, the connection breaks or the channel is closed.
fn downward(mut reader: &TcpStream, sink: &Sink, ended: &AtomicUsize) {
    let mut chunk = std::vec![0u8; 16 * 1024];
    loop {
        // It looks before it reads, so that only a look ever times out: a look takes nothing from the stream, and on
        // Windows a read that times out can lose what arrives as it does. The look can then still give an error that
        // is not a time out, which `only_waited` knows.
        match reader
            .peek(&mut chunk[..1])
            .and_then(|_| reader.read(&mut chunk))
        {
            Ok(0) => break,
            Ok(n) => {
                if !sink.data(&chunk[..n]) {
                    return;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if only_waited(&e) => {
                if sink.is_closed() {
                    return;
                }
            }
            Err(_) => {
                // Nothing more once the channel is over, which is how the writer's shutdown arrives here.
                sink.fail(failed());
                let _ = reader.shutdown(Shutdown::Both);
                return;
            }
        }
    }
    sink.finish();
    direction_ended(ended, sink);
}

fn run(target: &str, attempt: Place, places: &Places, sink: &Sink, queue: &Arc<Queue>) {
    let connected = connect(target);
    drop(attempt);
    let Some(reader) = connected else {
        sink.fail(failed());
        return;
    };
    let _ = reader.set_nodelay(true);
    if reader.set_read_timeout(Some(LOOK)).is_err() {
        sink.fail(failed());
        return;
    }
    // One socket for both threads, not a duplicate of its handle: on Windows, a duplicate of a socket that
    // `connect_timeout` made now and then says it is not connected, so that `shutdown` on it fails.
    let reader = Arc::new(reader);
    let writer = Arc::clone(&reader);
    let _ = writer.set_write_timeout(Some(WRITE_TIMEOUT));
    if sink.is_closed() {
        return;
    }
    sink.opened();
    let ended = Arc::new(AtomicUsize::new(0));
    let (up, up_ended) = (sink.clone(), Arc::clone(&ended));
    let (writers, waiting) = (Arc::clone(places), Arc::clone(queue));
    thread::spawn(move || {
        let _places = writers;
        upward(&writer, &waiting, &up, &up_ended);
    });
    downward(&reader, sink, &ended);
    // The host may have closed the channel, and the session drops it only at a later message: tell the writer now.
    if sink.is_closed() {
        queue.put(|w| w.closed = true);
    }
}

impl Capability for TcpConnect {
    fn name(&self) -> &'static str {
        "tcp.connect"
    }

    fn version(&self) -> u16 {
        1
    }

    fn grants(&self) -> Vec<String> {
        self.targets.clone()
    }

    fn open(&self, params: &[u8], sink: Sink) -> Result<Box<dyn Channel>, Fault> {
        // The stored string is what is resolved, never the client's.
        let Some(target) = self.targets.iter().find(|t| t.as_bytes() == params) else {
            return Err(Fault::new(Code::NotGranted, "that target was not granted"));
        };
        let target = target.clone();
        let Some(attempt) = Place::take(&self.connecting, MAX_CONNECTING) else {
            return Err(Fault::new(Code::Limit, "too many connections being made"));
        };
        let (Some(session), Some(total)) = (
            Place::take(sink.connections(), MAX_SESSION_CONNECTIONS),
            Place::take(&self.connections, MAX_TOTAL_CONNECTIONS),
        ) else {
            return Err(Fault::new(Code::Limit, "too many connections"));
        };
        let places = Arc::new([session, total]);
        let queue = Arc::new(Queue::default());
        let channel = Tcp {
            queue: Arc::clone(&queue),
            sink: sink.clone(),
        };
        thread::spawn(move || run(&target, attempt, &places, &sink, &queue));
        Ok(Box::new(channel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::Out;
    use crate::proto::WINDOW;
    use std::net::TcpListener;
    use std::sync::mpsc;

    #[test]
    fn attempts_in_progress_are_bounded() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = l.local_addr().unwrap().to_string();
        let socket = TcpStream::connect(&target).unwrap();
        let sink = Sink::new(1, Arc::new(Out::new(socket)));
        let tcp = TcpConnect::new(vec![target.clone()]);
        tcp.connecting.store(MAX_CONNECTING, Ordering::SeqCst);
        let refused = tcp.open(target.as_bytes(), sink.clone()).map(drop);
        assert_eq!(refused.map_err(|f| f.code), Err(Code::Limit));
        assert_eq!(tcp.connecting.load(Ordering::SeqCst), MAX_CONNECTING);
        tcp.connecting.store(MAX_CONNECTING - 1, Ordering::SeqCst);
        assert!(tcp.open(target.as_bytes(), sink).is_ok(), "one place left");
    }

    #[test]
    fn connections_of_a_session_and_of_all_are_bounded() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = l.local_addr().unwrap().to_string();
        let (out, _page) = websocket();
        let sink = Sink::new(1, out);
        let tcp = TcpConnect::new(vec![target.clone()]);
        let open = || tcp.open(target.as_bytes(), sink.clone()).map(drop);
        for (count, most) in [
            (sink.connections(), MAX_SESSION_CONNECTIONS),
            (&tcp.connections, MAX_TOTAL_CONNECTIONS),
        ] {
            count.store(most, Ordering::SeqCst);
            assert_eq!(open().map_err(|f| f.code), Err(Code::Limit));
            assert_eq!(count.load(Ordering::SeqCst), most);
            count.store(0, Ordering::SeqCst);
        }
        assert!(open().is_ok());
    }

    /// The WebSocket a sink answers on: the host's end and the page's.
    fn websocket() -> (Arc<Out>, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (page, _) = l.accept().unwrap();
        page.set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        (Arc::new(Out::new(host)), page)
    }

    #[test]
    fn a_closed_channel_lets_its_threads_go_though_the_target_stays_silent() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = l.local_addr().unwrap().to_string();
        let (out, mut page) = websocket();
        let sink = Sink::new(1, Arc::clone(&out));
        let tcp = TcpConnect::new(vec![target.clone()]);
        let channel = tcp.open(target.as_bytes(), sink.clone()).unwrap();
        let _silent = l.accept().unwrap();
        page.read_exact(&mut [0u8; 1]).expect("the channel opens");
        // As the session closes it.
        sink.end();
        drop(channel);
        drop(sink);
        // Every thread of the channel holds the sink, and the sink holds the WebSocket.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&out) > 1 {
            assert!(Instant::now() < deadline, "a thread is still there");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_closed_channel_gives_up_on_a_target_that_trickles() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let writer = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (mut slow, _) = l.accept().unwrap();
        // Each write gets through in time, and all of them would take far longer than the bound.
        thread::spawn(move || {
            let mut some = std::vec![0u8; 16 * 1024];
            while slow.read(&mut some).is_ok_and(|n| n > 0) {
                thread::sleep(Duration::from_millis(50));
            }
        });
        writer.set_write_timeout(Some(WRITE_TIMEOUT)).unwrap();
        let (out, _page) = websocket();
        let sink = Sink::new(1, out);
        // Far more than the window, so that writing it all would outlast the bound by much.
        let queue = Queue::default();
        queue.put(|w| {
            w.data = std::vec![0; 4 << 20];
            w.closed = true;
        });
        sink.end();
        let (done, finished) = mpsc::channel();
        thread::spawn(move || {
            upward(&writer, &queue, &sink, &AtomicUsize::new(0));
            let _ = done.send(());
        });
        finished
            .recv_timeout(WRITE_TIMEOUT + Duration::from_secs(5))
            .expect("the writer gives up");
    }

    #[test]
    fn a_closed_channel_gives_up_on_a_target_that_never_stops_sending() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = l.local_addr().unwrap().to_string();
        let (out, mut page) = websocket();
        let sink = Sink::new(1, out);
        let tcp = TcpConnect::new(vec![target.clone()]);
        let channel = tcp.open(target.as_bytes(), sink.clone()).unwrap();
        let (mut server, _) = l.accept().unwrap();
        page.read_exact(&mut [0u8; 1]).expect("the channel opens");
        thread::spawn(move || while server.write_all(&[0; 1024]).is_ok() {});
        sink.end();
        drop(channel);
        let deadline = Instant::now() + DRAIN + Duration::from_secs(3);
        while tcp.connections() > 0 {
            assert!(Instant::now() < deadline, "a thread is still there");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_look_that_lost_a_race_with_its_timeout_only_waited() {
        // ERROR_IO_PENDING, which `peek` gives now and then when data arrives as its time runs out.
        assert!(only_waited(&io::Error::from_raw_os_error(997)));
        assert!(!only_waited(&ErrorKind::ConnectionReset.into()));
    }

    #[test]
    fn a_channel_the_host_closes_lets_its_threads_go_by_itself() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = l.local_addr().unwrap().to_string();
        for client_first in [true, false] {
            let (out, mut page) = websocket();
            let sink = Sink::new(1, out);
            let tcp = TcpConnect::new(vec![target.clone()]);
            // Held throughout, as the session holds it until a later message.
            let mut channel = tcp.open(target.as_bytes(), sink).unwrap();
            let (server, _) = l.accept().unwrap();
            page.read_exact(&mut [0u8; 1]).expect("the channel opens");
            if client_first {
                channel.end().unwrap();
                server.shutdown(Shutdown::Write).unwrap();
            } else {
                server.shutdown(Shutdown::Write).unwrap();
                thread::sleep(LOOK * 3);
                channel.end().unwrap();
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while tcp.connections() > 0 {
                assert!(
                    Instant::now() < deadline,
                    "a thread is still there, client first: {client_first}"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn small_data_messages_are_joined_while_they_wait() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let writer = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (mut server, _) = l.accept().unwrap();
        let (out, mut page) = websocket();
        let sink = Sink::new(1, out);
        // Credit is given on an open channel only. The `Opened` it sends is taken first.
        sink.opened();
        let opened = crate::proto::Message::Opened {
            channel: 1,
            credit: WINDOW,
        };
        let opened = crate::ws::frame(crate::ws::BINARY, &opened.encode().unwrap());
        page.read_exact(&mut std::vec![0u8; opened.len()]).unwrap();
        let queue = Arc::new(Queue::default());
        let mut channel = Tcp {
            queue: Arc::clone(&queue),
            sink: sink.clone(),
        };
        // Nothing takes them yet, as when the target is slow.
        for _ in 0..1000 {
            channel.data(std::vec![5]).unwrap();
        }
        channel.end().unwrap();
        let up = sink.clone();
        thread::spawn(move || upward(&writer, &queue, &up, &AtomicUsize::new(0)));
        let mut heard = Vec::new();
        server.read_to_end(&mut heard).unwrap();
        assert_eq!(heard, std::vec![5u8; 1000]);
        // One write, so one credit for all of it.
        let expected = crate::ws::frame(
            crate::ws::BINARY,
            &crate::proto::Message::Credit {
                channel: 1,
                credit: 1000,
            }
            .encode()
            .unwrap(),
        );
        let mut got = std::vec![0u8; expected.len()];
        page.read_exact(&mut got).unwrap();
        assert_eq!(got, expected);
        drop(channel);
    }
}
