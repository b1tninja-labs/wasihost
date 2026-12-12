//! `tcp.connect` version 1: a stream to one of the targets named on the command line.
//!
//! The parameters are the target, octet for octet one of the grants. `Opened` follows the TCP connect; `Data` goes
//! both ways under the credit rules. Each direction ends by itself: the target's end of stream becomes `End`, the
//! client's `End` shuts the socket's write side, and the channel closes when both have happened. A connection that
//! breaks fails its channel. When the client closes the channel, what it had sent is written to the socket first;
//! before `Opened`, the connection attempt is abandoned.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crate::capability::{Capability, Channel, Fault, Sink};
use crate::proto::Code;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The most connection attempts in progress at once. A channel closed while it is connecting frees its place in the
/// session at once but not its thread, so this is what bounds them.
const MAX_CONNECTING: usize = 64;

/// The capability. It connects to nothing that is not in its list.
#[derive(Clone, Debug)]
pub struct TcpConnect {
    targets: Vec<String>,
    connecting: Arc<AtomicUsize>,
}

/// One of the [`MAX_CONNECTING`] places, given back on drop.
struct Attempt(Arc<AtomicUsize>);

impl Drop for Attempt {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl TcpConnect {
    /// Grants these `host:port` targets.
    #[must_use]
    pub fn new(targets: Vec<String>) -> Self {
        Self {
            targets,
            connecting: Arc::default(),
        }
    }
}

/// How long one write to the target may block, so that a closed channel is always let go.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// What the client's side of a channel hands to the socket's writer.
enum Up {
    Data(Vec<u8>),
    End,
}

struct Tcp {
    queue: mpsc::Sender<Up>,
    sink: Sink,
}

fn gone() -> Fault {
    Fault::new(Code::Io, "the connection is gone")
}

impl Channel for Tcp {
    fn data(&mut self, data: Vec<u8>) -> Result<(), Fault> {
        // The queue holds no more than the window: the session refuses what has no credit.
        self.queue.send(Up::Data(data)).map_err(|_| gone())
    }

    fn end(&mut self) -> Result<(), Fault> {
        self.queue.send(Up::End).map_err(|_| gone())
    }
}

impl Drop for Tcp {
    fn drop(&mut self) {
        // Dropping the queue with it tells the writer to finish and shut the socket.
        self.sink.end();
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

/// From the client to the socket, until the channel is dropped.
fn upward(mut writer: TcpStream, queue: mpsc::Receiver<Up>, sink: &Sink, ended: &AtomicUsize) {
    for up in queue {
        let done = match up {
            Up::Data(data) => writer.write_all(&data).map(|()| sink.grant(data.len())),
            Up::End => writer
                .shutdown(Shutdown::Write)
                .map(|()| direction_ended(ended, sink)),
        };
        if done.is_err() {
            sink.fail(failed());
            break;
        }
    }
    // Also what releases the read.
    let _ = writer.shutdown(Shutdown::Both);
}

fn run(target: &str, attempt: Attempt, sink: &Sink, queue: mpsc::Receiver<Up>) {
    let connected = connect(target);
    drop(attempt);
    let Some(mut reader) = connected else {
        sink.fail(failed());
        return;
    };
    let _ = reader.set_nodelay(true);
    let Ok(writer) = reader.try_clone() else {
        sink.fail(failed());
        return;
    };
    let _ = writer.set_write_timeout(Some(WRITE_TIMEOUT));
    if sink.is_closed() {
        return;
    }
    sink.opened();
    let ended = Arc::new(AtomicUsize::new(0));
    let (up, up_ended) = (sink.clone(), Arc::clone(&ended));
    thread::spawn(move || upward(writer, queue, &up, &up_ended));
    let mut chunk = std::vec![0u8; 16 * 1024];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if !sink.data(&chunk[..n]) {
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => {
                // Nothing more once the channel is over, which is how the writer's shutdown arrives here.
                sink.fail(failed());
                let _ = reader.shutdown(Shutdown::Both);
                return;
            }
        }
    }
    sink.finish();
    direction_ended(&ended, sink);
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
        let attempt = Attempt(Arc::clone(&self.connecting));
        if self.connecting.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTING {
            return Err(Fault::new(Code::Limit, "too many connections being made"));
        }
        let (queue, received) = mpsc::channel();
        let channel = Tcp {
            queue,
            sink: sink.clone(),
        };
        thread::spawn(move || run(&target, attempt, &sink, received));
        Ok(Box::new(channel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::Out;
    use std::net::TcpListener;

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
}
