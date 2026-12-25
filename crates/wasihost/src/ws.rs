//! The server side of the WebSocket base framing (RFC 6455 sections 5.1 to 5.5, 7.4 and 8.1).
//!
//! No extension is negotiated, so a reserved bit is an error. A client frame must be masked, a length must be in its
//! shortest form, a control frame at most 125 octets and unfragmented. Only binary messages are taken, up to
//! [`crate::proto::MAX_MESSAGE`] octets however they are fragmented; an oversized frame is refused from its header,
//! before its payload is buffered. A close frame's body is empty, or a status that may be sent and a UTF-8 reason.

use crate::proto::MAX_MESSAGE;

/// Close status 1000, normal closure.
pub const NORMAL: u16 = 1000;
/// Close status 1002, protocol error.
pub const PROTOCOL_ERROR: u16 = 1002;
/// Close status 1003, a type of data that is not accepted.
pub const UNSUPPORTED_DATA: u16 = 1003;
/// Close status 1007, data that does not fit its type, such as a reason that is not UTF-8.
pub const INVALID_DATA: u16 = 1007;
/// Close status 1008, policy violation.
pub const POLICY: u16 = 1008;
/// Close status 1009, a message too big.
pub const TOO_BIG: u16 = 1009;

const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;
/// Opcode of a binary frame.
pub const BINARY: u8 = 0x2;
/// Opcode of a close frame.
pub const CLOSE: u8 = 0x8;
/// Opcode of a ping.
pub const PING: u8 = 0x9;
/// Opcode of a pong.
pub const PONG: u8 = 0xA;

/// What a client's octets amount to. Its `Debug` shows lengths, never payload octets.
#[derive(PartialEq, Eq)]
pub enum Incoming {
    /// A whole binary message.
    Message(Vec<u8>),
    /// A ping, to be answered with the same data.
    Ping(Vec<u8>),
    /// The client closes.
    Close,
}

impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(m) => write!(f, "Message({} octets)", m.len()),
            Self::Ping(data) => write!(f, "Ping({} octets)", data.len()),
            Self::Close => f.write_str("Close"),
        }
    }
}

/// A server frame: final, unmasked (section 5.1).
#[must_use]
pub fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.push(0x80 | opcode);
    match u16::try_from(payload.len()) {
        Ok(n) if n <= 125 => out.push(n.to_be_bytes()[1]),
        Ok(n) => {
            out.push(126);
            out.extend_from_slice(&n.to_be_bytes());
        }
        Err(_) => {
            out.push(127);
            out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
    out
}

/// Reassembles client messages.
#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
    message: Vec<u8>,
    fragmented: bool,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Decoder({} octets buffered, {} of a message)",
            self.buffer.len(),
            self.message.len()
        )
    }
}

/// A frame header: its length, the payload's, the opcode and the FIN bit.
struct Header {
    size: usize,
    payload: usize,
    opcode: u8,
    fin: bool,
}

fn header(b: &[u8]) -> Result<Option<Header>, u16> {
    if b.len() < 2 {
        return Ok(None);
    }
    let (fin, opcode) = (b[0] & 0x80 != 0, b[0] & 0x0F);
    if b[0] & 0x70 != 0
        || b[1] & 0x80 == 0
        || !matches!(opcode, CONTINUATION | TEXT | BINARY | CLOSE | PING | PONG)
    {
        return Err(PROTOCOL_ERROR);
    }
    let short = b[1] & 0x7F;
    if opcode & 0x8 != 0 && (!fin || short > 125) {
        return Err(PROTOCOL_ERROR);
    }
    let (size, length) = match short {
        126 => {
            if b.len() < 4 {
                return Ok(None);
            }
            let n = u16::from_be_bytes([b[2], b[3]]);
            if n < 126 {
                return Err(PROTOCOL_ERROR);
            }
            (4, u64::from(n))
        }
        127 => {
            if b.len() < 10 {
                return Ok(None);
            }
            let mut a = [0; 8];
            a.copy_from_slice(&b[2..10]);
            let n = u64::from_be_bytes(a);
            if n <= 0xFFFF || n >> 63 != 0 {
                return Err(PROTOCOL_ERROR);
            }
            (10, n)
        }
        n => (2, u64::from(n)),
    };
    let payload = usize::try_from(length)
        .ok()
        .filter(|n| *n <= MAX_MESSAGE)
        .ok_or(TOO_BIG)?;
    Ok(Some(Header {
        size,
        payload,
        opcode,
        fin,
    }))
}

/// What a close frame with this body amounts to.
fn close(body: &[u8]) -> Result<Incoming, u16> {
    let Some((status, reason)) = body.split_first_chunk() else {
        return if body.is_empty() {
            Ok(Incoming::Close)
        } else {
            Err(PROTOCOL_ERROR)
        };
    };
    // Section 7.4: below 1000 is not used; 1004 is reserved; 1005, 1006 and 1015 are never sent; no range is given
    // from 5000 on.
    if !matches!(u16::from_be_bytes(*status), 1000..=1003 | 1007..=1014 | 1016..=4999) {
        return Err(PROTOCOL_ERROR);
    }
    std::str::from_utf8(reason).map_err(|_| INVALID_DATA)?;
    Ok(Incoming::Close)
}

impl Decoder {
    /// Takes in octets.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// The next thing, `None` when more octets are needed. Call until `None` after each [`Decoder::push`].
    ///
    /// # Errors
    /// The close status to fail the connection with.
    #[allow(clippy::should_implement_trait)] // fallible, and `None` is not the end
    pub fn next(&mut self) -> Result<Option<Incoming>, u16> {
        loop {
            let Some(h) = header(&self.buffer)? else {
                return Ok(None);
            };
            if h.opcode & 0x8 == 0 && self.message.len() + h.payload > MAX_MESSAGE {
                return Err(TOO_BIG);
            }
            let total = h.size + 4 + h.payload;
            if self.buffer.len() < total {
                return Ok(None);
            }
            let mut mask = [0u8; 4];
            mask.copy_from_slice(&self.buffer[h.size..h.size + 4]);
            let payload: Vec<u8> = self.buffer[h.size + 4..total]
                .iter()
                .enumerate()
                .map(|(i, v)| v ^ mask[i % 4])
                .collect();
            self.buffer.drain(..total);
            match h.opcode {
                CLOSE => return close(&payload).map(Some),
                PING => return Ok(Some(Incoming::Ping(payload))),
                PONG => continue,
                TEXT => return Err(UNSUPPORTED_DATA),
                BINARY if self.fragmented => return Err(PROTOCOL_ERROR),
                CONTINUATION if !self.fragmented => return Err(PROTOCOL_ERROR),
                _ => {}
            }
            self.message.extend_from_slice(&payload);
            self.fragmented = !h.fin;
            if h.fin {
                return Ok(Some(Incoming::Message(std::mem::take(&mut self.message))));
            }
        }
    }
}

/// A masked client frame, for tests and native clients. The mask must be unpredictable when the peer is not trusted
/// (section 5.3); this host's tests do not care.
#[must_use]
pub fn client_frame(fin: bool, opcode: u8, mask: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = frame(opcode, payload);
    let size = out.len() - payload.len();
    if !fin {
        out[0] &= 0x7F;
    }
    out[1] |= 0x80;
    for (i, v) in out[size..].iter_mut().enumerate() {
        *v ^= mask[i % 4];
    }
    out.splice(size..size, mask);
    out
}
