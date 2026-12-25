//! What a capability implements, and the handle it answers through.

use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::proto::{Code, MAX_DATA, Message, WINDOW};
use crate::ws;

/// A refusal or failure: a code and fixed text that says nothing about the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    /// The code.
    pub code: Code,
    /// The text, at most 255 octets.
    pub text: &'static str,
}

impl Fault {
    /// A fault.
    #[must_use]
    pub fn new(code: Code, text: &'static str) -> Self {
        Self { code, text }
    }
}

/// A named, versioned service of the host. One value serves every connection; what it holds is the grant, taken from
/// the command line. Adding a capability is writing one of these and one [`Channel`] in a module of its own.
pub trait Capability: Send + Sync {
    /// Its name on the wire.
    fn name(&self) -> &'static str;
    /// Its version; a client must ask for this one.
    fn version(&self) -> u16;
    /// What was granted, as the client may see it.
    fn grants(&self) -> Vec<String>;
    /// Opens a channel. The implementation calls [`Sink::opened`] when it is ready, at once or from a thread of its
    /// own. It must refuse whatever was not granted.
    ///
    /// # Errors
    /// The refusal; the channel then does not exist.
    fn open(&self, params: &[u8], sink: Sink) -> Result<Box<dyn Channel>, Fault>;
}

fn unsupported() -> Fault {
    Fault::new(Code::Unsupported, "this capability does not do that")
}

/// One open channel. The methods are called on the connection's reading thread and must not block for long.
/// Dropping it must release what it holds.
pub trait Channel: Send {
    /// Stream octets from the client, at least one and never more than [`WINDOW`] ahead of [`Sink::grant`].
    ///
    /// # Errors
    /// Ends the channel.
    fn data(&mut self, data: Vec<u8>) -> Result<(), Fault> {
        let _ = data;
        Err(unsupported())
    }

    /// The client has no more stream octets; what goes to it continues. Called at most once, after every
    /// [`Channel::data`].
    ///
    /// # Errors
    /// Ends the channel.
    fn end(&mut self) -> Result<(), Fault> {
        Err(unsupported())
    }

    /// A request. The answer is the return value.
    ///
    /// # Errors
    /// Answers the request with the fault; the channel stays.
    fn request(&mut self, method: u16, payload: &[u8]) -> Result<Vec<u8>, Fault> {
        let _ = (method, payload);
        Err(unsupported())
    }

    /// The client gave up a request. Requests answered by [`Channel::request`] are already over.
    fn cancel(&mut self, id: u32) {
        let _ = id;
    }
}

/// The WebSocket's sending side, shared by the channels.
pub(crate) struct Out {
    /// The stream, and whether the close frame went out on it.
    stream: Mutex<(TcpStream, bool)>,
    /// The session's `tcp.connect` connections whose threads are still there, for their bound.
    connections: Arc<AtomicUsize>,
}

impl Out {
    pub(crate) fn new(stream: TcpStream) -> Self {
        Self {
            stream: Mutex::new((stream, false)),
            connections: Arc::default(),
        }
    }

    pub(crate) fn frame(&self, opcode: u8, payload: &[u8]) {
        let bytes = ws::frame(opcode, payload);
        let mut sender = self.stream.lock().unwrap_or_else(PoisonError::into_inner);
        let (s, closed) = &mut *sender;
        // Nothing follows a close frame (RFC 6455 section 5.5.1), whichever thread has something left to say.
        if *closed {
            return;
        }
        *closed = opcode == ws::CLOSE;
        if s.write_all(&bytes).is_err() {
            // A peer that does not read ends the connection; the reading thread sees it.
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    pub(crate) fn message(&self, m: &Message) {
        if let Ok(bytes) = m.encode() {
            self.frame(ws::BINARY, &bytes);
        }
    }

    pub(crate) fn shutdown(&self) {
        let s = self.stream.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = s.0.shutdown(Shutdown::Both);
    }
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // independent flags, not one state
struct Flow {
    /// Octets the channel may still send to the client.
    send: u32,
    /// Octets the client may still send to the channel.
    receive: u32,
    opened: bool,
    closed: bool,
    /// The client said `End`.
    received_end: bool,
    /// The host said `End`.
    sent_end: bool,
}

struct State {
    channel: u32,
    out: Arc<Out>,
    flow: Mutex<Flow>,
    changed: Condvar,
}

/// A channel's way back to the client. Cloneable and usable from any thread.
#[derive(Clone)]
pub struct Sink(Arc<State>);

impl std::fmt::Debug for Sink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sink({})", self.0.channel)
    }
}

impl Sink {
    pub(crate) fn new(channel: u32, out: Arc<Out>) -> Self {
        Self(Arc::new(State {
            channel,
            out,
            flow: Mutex::default(),
            changed: Condvar::new(),
        }))
    }

    /// The count of the session's connections.
    pub(crate) fn connections(&self) -> &Arc<AtomicUsize> {
        &self.0.out.connections
    }

    fn flow(&self) -> MutexGuard<'_, Flow> {
        self.0.flow.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Says the channel is ready.
    pub fn opened(&self) {
        let mut f = self.flow();
        if f.closed || f.opened {
            return;
        }
        f.opened = true;
        f.send = WINDOW;
        f.receive = WINDOW;
        // Sent under the lock so that nothing overtakes it.
        self.0.out.message(&Message::Opened {
            channel: self.0.channel,
            credit: WINDOW,
        });
    }

    /// Sends stream octets, waiting for credit. `false` once the channel is over.
    pub fn data(&self, mut data: &[u8]) -> bool {
        while !data.is_empty() {
            let n = {
                let mut f = self.flow();
                while f.opened && f.send == 0 && !f.closed {
                    f = self
                        .0
                        .changed
                        .wait(f)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                if f.closed || !f.opened || f.sent_end {
                    return false;
                }
                let n = data.len().min(f.send as usize).min(MAX_DATA);
                f.send -= u32::try_from(n).unwrap_or(0);
                n
            };
            self.0.out.message(&Message::Data {
                channel: self.0.channel,
                data: data[..n].to_vec(),
            });
            data = &data[n..];
        }
        true
    }

    /// Says there are no more stream octets for the client; the channel stays, for what the client still sends.
    /// Call it from the thread that calls [`Sink::data`].
    pub fn finish(&self) {
        let mut f = self.flow();
        if f.closed || !f.opened || f.sent_end {
            return;
        }
        f.sent_end = true;
        drop(f);
        self.0.out.message(&Message::End {
            channel: self.0.channel,
        });
    }

    /// Says `n` octets from the client are dealt with.
    pub fn grant(&self, n: usize) {
        let n = u32::try_from(n).unwrap_or(WINDOW);
        let mut f = self.flow();
        // Before `Opened` there is nothing to grant: the client holds the whole window and refuses a `Credit`.
        if f.closed || !f.opened {
            return;
        }
        f.receive = f.receive.saturating_add(n).min(WINDOW);
        drop(f);
        self.0.out.message(&Message::Credit {
            channel: self.0.channel,
            credit: n,
        });
    }

    /// Whether the channel is over.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.flow().closed
    }

    /// Ends the channel and tells the client.
    pub fn close(&self) {
        if self.end() {
            self.0.out.message(&Message::Close {
                channel: self.0.channel,
            });
        }
    }

    /// Ends the channel with a fault.
    pub fn fail(&self, fault: Fault) {
        if self.end() {
            self.0.out.message(&Message::Error {
                channel: self.0.channel,
                id: 0,
                code: fault.code,
                text: fault.text.into(),
            });
            self.0.out.message(&Message::Close {
                channel: self.0.channel,
            });
        }
    }

    /// Marks the channel over without a word (the client closed it); `true` the first time.
    pub(crate) fn end(&self) -> bool {
        let mut f = self.flow();
        let first = !f.closed;
        f.closed = true;
        drop(f);
        self.0.changed.notify_all();
        first
    }

    pub(crate) fn add_credit(&self, n: u32) {
        let mut f = self.flow();
        f.send = f.send.saturating_add(n).min(WINDOW);
        drop(f);
        self.0.changed.notify_all();
    }

    /// Books the client's `End`; `false` when it may not send one.
    pub(crate) fn take_end(&self) -> bool {
        let mut f = self.flow();
        let first = f.opened && !f.received_end;
        f.received_end = true;
        first
    }

    /// Books `n` octets from the client; `false` when it had no allowance for them.
    pub(crate) fn take_receive(&self, n: usize) -> bool {
        let mut f = self.flow();
        match u32::try_from(n) {
            Ok(n) if f.opened && !f.received_end && n <= f.receive => {
                f.receive -= n;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::{Ipv4Addr, TcpListener};

    use super::*;

    /// RFC 6455 section 5.5.1. A channel's thread may be between its own check and the write when the session closes.
    #[test]
    fn nothing_follows_a_close_frame() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let out = Out::new(listener.accept().unwrap().0);
        let status = ws::NORMAL.to_be_bytes();
        out.frame(ws::CLOSE, &status);
        out.message(&Message::Data {
            channel: 1,
            data: std::vec![1],
        });
        out.frame(ws::PONG, b"late");
        out.shutdown();
        let mut received = Vec::new();
        client.read_to_end(&mut received).unwrap();
        assert_eq!(received, ws::frame(ws::CLOSE, &status));
    }

    #[test]
    fn nothing_is_granted_before_the_channel_is_opened() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let out = Arc::new(Out::new(listener.accept().unwrap().0));
        let sink = Sink::new(1, Arc::clone(&out));
        sink.grant(5);
        sink.opened();
        out.shutdown();
        let mut received = Vec::new();
        client.read_to_end(&mut received).unwrap();
        let opened = Message::Opened {
            channel: 1,
            credit: WINDOW,
        };
        let expected = ws::frame(ws::BINARY, &opened.encode().unwrap());
        assert_eq!(received, expected);
    }
}
