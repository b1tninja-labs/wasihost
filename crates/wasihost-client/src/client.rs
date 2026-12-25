//! The wasm side: a state machine that speaks [`crate::proto`], with no I/O.
//!
//! The caller moves messages: [`Client::receive`] takes what the WebSocket delivered, [`Client::next_message`] gives
//! what it must send. Stream data handed to [`Client::send`] beyond the host's credit waits here, up to
//! [`MAX_BACKLOG`]; data received is acknowledged by [`Client::consumed`], which is what lets the host send more.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;

use crate::proto::{Code, MAX_CHANNELS, MAX_DATA, Message, Offer, VERSION, WINDOW};

/// The most octets waiting for credit on one channel.
pub const MAX_BACKLOG: usize = 1 << 20;

/// What a received message means to the application. Its `Debug` shows payload lengths, never payload octets.
#[derive(PartialEq, Eq)]
pub enum Event {
    /// The host's offers.
    Welcome(Vec<Offer>),
    /// A channel is ready.
    Opened(u32),
    /// Stream octets on a channel; call [`Client::consumed`] when they are dealt with.
    Data(u32, Vec<u8>),
    /// The answer to a request: channel, request, payload.
    Response(u32, u32, Vec<u8>),
    /// A refusal: channel and request (0 where it is not about one).
    Failed {
        /// Channel.
        channel: u32,
        /// Request.
        id: u32,
        /// Why.
        code: Code,
        /// The host's fixed text.
        text: String,
    },
    /// The host ended a channel.
    Closed(u32),
    /// The host has no more `Data` for a channel kept half open ([`Client::keep_half_open`]).
    Ended(u32),
}

impl core::fmt::Debug for Event {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Welcome(offers) => write!(f, "Welcome({offers:?})"),
            Self::Opened(channel) => write!(f, "Opened({channel})"),
            Self::Data(channel, data) => write!(f, "Data({channel}, {} octets)", data.len()),
            Self::Response(channel, id, payload) => {
                write!(f, "Response({channel}, {id}, {} octets)", payload.len())
            }
            Self::Failed {
                channel,
                id,
                code,
                text,
            } => write!(f, "Failed({channel}, {id}, {code:?}, {text:?})"),
            Self::Closed(channel) => write!(f, "Closed({channel})"),
            Self::Ended(channel) => write!(f, "Ended({channel})"),
        }
    }
}

/// The connection must be dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fatal(pub &'static str);

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // independent flags, not one state
struct Channel {
    send_credit: u32,
    backlog: VecDeque<u8>,
    unacknowledged: u32,
    owed: u32,
    opened: bool,
    /// The application asked to outlive the host's `End`.
    half_open: bool,
    /// [`Client::end`] was called; `End` follows the backlog.
    ending: bool,
    end_sent: bool,
    end_received: bool,
}

/// The client.
#[derive(Default)]
pub struct Client {
    out: VecDeque<Vec<u8>>,
    channels: BTreeMap<u32, Channel>,
    last_channel: u32,
    last_request: u32,
    welcomed: bool,
}

impl core::fmt::Debug for Client {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Client({} channels)", self.channels.len())
    }
}

impl Client {
    /// A client with `Hello` queued.
    #[must_use]
    pub fn new() -> Self {
        let mut c = Self::default();
        c.queue(&Message::Hello { version: VERSION });
        c
    }

    fn queue(&mut self, m: &Message) {
        // Every message built here is within the bounds: payloads are chunked or checked first.
        if let Ok(bytes) = m.encode() {
            self.out.push_back(bytes);
        }
    }

    /// The next message to send.
    pub fn next_message(&mut self) -> Option<Vec<u8>> {
        self.out.pop_front()
    }

    /// Asks for a channel. `None` before the welcome, at the channel bound or for parameters over [`MAX_DATA`].
    pub fn open(&mut self, capability: &str, version: u16, params: &[u8]) -> Option<u32> {
        if !self.welcomed
            || self.channels.len() >= MAX_CHANNELS
            || params.len() > MAX_DATA
            || capability.len() > 255
        {
            return None;
        }
        self.last_channel = self.last_channel.checked_add(1)?;
        let channel = self.last_channel;
        self.channels.insert(channel, Channel::default());
        self.queue(&Message::Open {
            channel,
            capability: capability.into(),
            version,
            params: params.to_vec(),
        });
        Some(channel)
    }

    /// Sends stream data, or holds it until there is credit.
    ///
    /// # Errors
    /// [`Fatal`] when the channel is gone or the backlog would pass [`MAX_BACKLOG`].
    pub fn send(&mut self, channel: u32, data: &[u8]) -> Result<(), Fatal> {
        let Some(c) = self.channels.get_mut(&channel) else {
            return Err(Fatal("no such channel"));
        };
        if c.ending {
            return Err(Fatal("data after the end"));
        }
        if c.backlog.len() + data.len() > MAX_BACKLOG {
            return Err(Fatal("the send backlog is full"));
        }
        c.backlog.extend(data);
        self.pump(channel);
        Ok(())
    }

    fn pump(&mut self, channel: u32) {
        loop {
            let Some(c) = self.channels.get_mut(&channel) else {
                return;
            };
            let n = c.backlog.len().min(c.send_credit as usize).min(MAX_DATA);
            if n == 0 {
                if c.ending && !c.end_sent && c.opened && c.backlog.is_empty() {
                    c.end_sent = true;
                    self.queue(&Message::End { channel });
                }
                return;
            }
            let data: Vec<u8> = c.backlog.drain(..n).collect();
            c.send_credit -= u32::try_from(n).unwrap_or(0);
            self.queue(&Message::Data { channel, data });
        }
    }

    /// Says there is nothing more to send on a channel: `End` goes out after what is waiting for credit, and the host
    /// keeps delivering until it closes the channel. For `tcp.connect` this shuts the write side of the socket.
    pub fn end(&mut self, channel: u32) {
        if let Some(c) = self.channels.get_mut(&channel) {
            c.half_open = true;
            c.ending = true;
            self.pump(channel);
        }
    }

    /// Keeps a channel when the host says [`Event::Ended`], so that more can still be sent; [`Client::end`] or
    /// [`Client::close`] then finishes it. Without this the host's `End` closes the channel.
    pub fn keep_half_open(&mut self, channel: u32) {
        if let Some(c) = self.channels.get_mut(&channel) {
            c.half_open = true;
        }
    }

    /// Says `n` received octets are dealt with.
    pub fn consumed(&mut self, channel: u32, n: usize) {
        let Some(c) = self.channels.get_mut(&channel) else {
            return;
        };
        let n = u32::try_from(n).unwrap_or(u32::MAX).min(c.unacknowledged);
        c.unacknowledged -= n;
        c.owed += n;
        if c.owed >= WINDOW / 4 {
            let credit = core::mem::take(&mut c.owed);
            self.queue(&Message::Credit { channel, credit });
        }
    }

    /// Sends a request and returns its identifier.
    pub fn request(&mut self, channel: u32, method: u16, payload: &[u8]) -> Option<u32> {
        if !self.channels.contains_key(&channel) || payload.len() > MAX_DATA {
            return None;
        }
        self.last_request = self.last_request.checked_add(1)?;
        let id = self.last_request;
        self.queue(&Message::Request {
            channel,
            id,
            method,
            payload: payload.to_vec(),
        });
        Some(id)
    }

    /// Gives up a request.
    pub fn cancel(&mut self, channel: u32, id: u32) {
        if self.channels.contains_key(&channel) {
            self.queue(&Message::Cancel { channel, id });
        }
    }

    /// Ends a channel; what still arrives for it is ignored.
    pub fn close(&mut self, channel: u32) {
        if self.channels.remove(&channel).is_some() {
            self.queue(&Message::Close { channel });
        }
    }

    /// Takes in one WebSocket message.
    ///
    /// # Errors
    /// [`Fatal`] when the host broke the protocol.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Option<Event>, Fatal> {
        let message = Message::decode(bytes).map_err(|_| Fatal("a message does not decode"))?;
        let channel = match &message {
            Message::Welcome { .. } => 0,
            Message::Opened { channel, .. }
            | Message::Data { channel, .. }
            | Message::Credit { channel, .. }
            | Message::Response { channel, .. }
            | Message::Error { channel, .. }
            | Message::Close { channel }
            | Message::End { channel } => *channel,
            _ => return Err(Fatal("a client message from the host")),
        };
        if channel > self.last_channel {
            return Err(Fatal("a channel that was never opened"));
        }
        // Closed here while the host was still talking.
        if channel != 0 && !self.channels.contains_key(&channel) {
            return Ok(None);
        }
        Ok(match message {
            Message::Welcome { version, offers } => {
                if version != VERSION || self.welcomed {
                    return Err(Fatal("an unexpected welcome"));
                }
                self.welcomed = true;
                Some(Event::Welcome(offers))
            }
            Message::Opened { credit, .. } => {
                if let Some(c) = self.channels.get_mut(&channel) {
                    if c.opened {
                        return Err(Fatal("a channel opened twice"));
                    }
                    c.send_credit = credit.min(WINDOW);
                    c.opened = true;
                }
                self.pump(channel);
                Some(Event::Opened(channel))
            }
            Message::Data { data, .. } => {
                let Some(c) = self.channels.get_mut(&channel) else {
                    return Ok(None);
                };
                if c.end_received {
                    return Err(Fatal("data after the host's end"));
                }
                let n = u32::try_from(data.len()).unwrap_or(u32::MAX);
                c.unacknowledged = c.unacknowledged.saturating_add(n);
                if c.unacknowledged.saturating_add(c.owed) > WINDOW {
                    return Err(Fatal("the host passed the window"));
                }
                Some(Event::Data(channel, data))
            }
            Message::Credit { credit, .. } => {
                if let Some(c) = self.channels.get_mut(&channel) {
                    if !c.opened {
                        return Err(Fatal("credit before the channel opened"));
                    }
                    c.send_credit = c.send_credit.saturating_add(credit).min(WINDOW);
                }
                self.pump(channel);
                None
            }
            Message::Response { id, payload, .. } => Some(Event::Response(channel, id, payload)),
            Message::Error { id, code, text, .. } => Some(Event::Failed {
                channel,
                id,
                code,
                text,
            }),
            Message::End { .. } => {
                let Some(c) = self.channels.get_mut(&channel) else {
                    return Ok(None);
                };
                if c.end_received {
                    return Err(Fatal("a second end from the host"));
                }
                c.end_received = true;
                if c.half_open {
                    Some(Event::Ended(channel))
                } else {
                    self.close(channel);
                    Some(Event::Closed(channel))
                }
            }
            Message::Close { .. } => {
                self.channels.remove(&channel);
                Some(Event::Closed(channel))
            }
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn welcomed() -> Client {
        let mut c = Client::new();
        assert_eq!(c.open("x", 1, b""), None, "nothing before the welcome");
        let w = Message::Welcome {
            version: VERSION,
            offers: vec![],
        };
        from_host(&mut c, &w).unwrap();
        while c.next_message().is_some() {}
        c
    }

    fn sent(c: &mut Client) -> Vec<Message> {
        core::iter::from_fn(|| c.next_message())
            .map(|m| Message::decode(&m).unwrap())
            .collect()
    }

    fn from_host(c: &mut Client, m: &Message) -> Result<Option<Event>, Fatal> {
        c.receive(&m.encode().unwrap())
    }

    #[test]
    fn data_waits_for_credit_and_is_chunked() {
        let mut c = welcomed();
        let channel = c.open("tcp.connect", 1, b"a:1").unwrap();
        c.send(channel, &vec![0; MAX_DATA + 10]).unwrap();
        assert_eq!(sent(&mut c).len(), 1, "only the open");
        let opened = Message::Opened {
            channel,
            credit: 100,
        };
        from_host(&mut c, &opened).unwrap();
        let data = |n| Message::Data {
            channel,
            data: vec![0; n],
        };
        assert_eq!(sent(&mut c), [data(100)]);
        let credit = Message::Credit {
            channel,
            credit: WINDOW,
        };
        from_host(&mut c, &credit).unwrap();
        // MAX_DATA + 10 octets, 100 of them already sent.
        assert_eq!(sent(&mut c), [data(MAX_DATA - 90)]);
    }

    #[test]
    fn credit_goes_back_after_consumption_and_an_overrun_is_fatal() {
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        sent(&mut c);
        let block = Message::Data {
            channel,
            data: vec![0; MAX_DATA],
        };
        for _ in 0..(WINDOW as usize / MAX_DATA) {
            from_host(&mut c, &block).unwrap();
        }
        assert!(from_host(&mut c, &block).is_err(), "past the window");
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        sent(&mut c);
        from_host(&mut c, &block).unwrap();
        c.consumed(channel, MAX_DATA);
        assert_eq!(sent(&mut c), []);
        from_host(&mut c, &block).unwrap();
        c.consumed(channel, MAX_DATA);
        assert_eq!(
            sent(&mut c),
            [Message::Credit {
                channel,
                credit: 64 * 1024
            }]
        );
    }

    #[test]
    fn end_follows_the_backlog_and_the_hosts_end_closes_unless_kept() {
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        c.send(channel, b"abc").unwrap();
        c.end(channel);
        assert!(c.send(channel, b"d").is_err(), "nothing after the end");
        assert_eq!(sent(&mut c).len(), 1, "only the open");
        let opened = Message::Opened { channel, credit: 2 };
        from_host(&mut c, &opened).unwrap();
        let data = |d: &[u8]| Message::Data {
            channel,
            data: d.to_vec(),
        };
        assert_eq!(sent(&mut c), [data(b"ab")]);
        let credit = Message::Credit { channel, credit: 2 };
        from_host(&mut c, &credit).unwrap();
        assert_eq!(sent(&mut c), [data(b"c"), Message::End { channel }]);
        // The host's end is reported, the channel stays, and nothing may follow it.
        let end = Message::End { channel };
        assert_eq!(from_host(&mut c, &end), Ok(Some(Event::Ended(channel))));
        assert!(from_host(&mut c, &data(b"x")).is_err());
        // A channel that did not ask to outlive it is closed, as before there was an `End`.
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        sent(&mut c);
        let end = Message::End { channel };
        assert_eq!(from_host(&mut c, &end), Ok(Some(Event::Closed(channel))));
        assert_eq!(sent(&mut c), [Message::Close { channel }]);
    }

    #[test]
    fn debug_of_an_event_shows_lengths_never_payload() {
        let data = Event::Data(1, b"secret".to_vec());
        assert_eq!(alloc::format!("{data:?}"), "Data(1, 6 octets)");
        let response = Event::Response(1, 2, b"secret".to_vec());
        assert_eq!(alloc::format!("{response:?}"), "Response(1, 2, 6 octets)");
    }

    #[test]
    fn a_host_that_breaks_a_channels_order_is_fatal() {
        let opened = |channel| Message::Opened {
            channel,
            credit: 10,
        };
        // Credit before Opened: nothing that was waiting goes out.
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        c.send(channel, b"hello").unwrap();
        sent(&mut c);
        let credit = Message::Credit { channel, credit: 3 };
        assert!(from_host(&mut c, &credit).is_err(), "credit before opened");
        assert_eq!(sent(&mut c), []);
        // A second Opened.
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        from_host(&mut c, &opened(channel)).unwrap();
        c.send(channel, &[0; 30]).unwrap();
        sent(&mut c);
        assert!(from_host(&mut c, &opened(channel)).is_err(), "opened twice");
        assert_eq!(sent(&mut c), []);
        // A second End, on a channel kept half open.
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        c.keep_half_open(channel);
        from_host(&mut c, &opened(channel)).unwrap();
        let end = Message::End { channel };
        assert_eq!(from_host(&mut c, &end), Ok(Some(Event::Ended(channel))));
        assert!(from_host(&mut c, &end).is_err(), "a second end");
    }

    #[test]
    fn late_messages_are_ignored_and_unknown_channels_are_fatal() {
        let mut c = welcomed();
        let channel = c.open("t", 1, b"").unwrap();
        c.close(channel);
        let data = Message::Data {
            channel,
            data: vec![1],
        };
        assert_eq!(from_host(&mut c, &data), Ok(None));
        assert!(
            from_host(
                &mut c,
                &Message::Close {
                    channel: channel + 1
                }
            )
            .is_err()
        );
        assert!(from_host(&mut c, &Message::Hello { version: 1 }).is_err());
    }
}
