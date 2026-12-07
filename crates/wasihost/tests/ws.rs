//! The WebSocket server side: handshake, frames, control frames and limits.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use common::{Client, KEY, LONG, host, http, upgrade_request};
use wasihost::proto::{MAX_MESSAGE, Message};
use wasihost::ws::{self, Decoder, Incoming, client_frame, frame};

const MASK: [u8; 4] = [1, 2, 3, 4];
const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;

fn masked(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    client_frame(fin, opcode, MASK, payload)
}

fn one(bytes: &[u8]) -> Result<Option<Incoming>, u16> {
    let mut d = Decoder::default();
    d.push(bytes);
    d.next()
}

#[test]
fn ws_handshake() {
    let running = host().start(0).unwrap();
    let addr = running.addr();
    let here = addr.to_string();
    let path = format!("/{}/ws", running.token());
    let good = upgrade_request(&path, &here, Some(&format!("http://{here}")));
    // The good request is upgraded, with the accept value of the example in RFC 6455 section 4.2.2.
    drop(Client::connect(&running));
    for (request, status) in [
        (good.replace("GET ", "POST "), 400),
        (good.replace("HTTP/1.1\r\n", "HTTP/1.0\r\n"), 400),
        (good.replace("Upgrade: websocket\r\n", ""), 400),
        (good.replace("Upgrade: websocket", "Upgrade: h2c"), 400),
        (good.replace("keep-alive, Upgrade", "keep-alive"), 400),
        (good.replace(KEY, "c2hvcnQ="), 400),
        (
            good.replace(&format!("Sec-WebSocket-Key: {KEY}\r\n"), ""),
            400,
        ),
        (good.replace("Version: 13", "Version: 8"), 426),
        (good.replace("Sec-WebSocket-Version: 13\r\n", ""), 426),
        (
            good.replace("\r\n\r\n", "\r\nContent-Length: 2\r\n\r\nhi"),
            400,
        ),
    ] {
        assert_ne!(request, good);
        let (got, reply) = http(addr, &request);
        assert_eq!(got, status, "{request}");
        assert!(!reply.contains("Sec-WebSocket-Accept"), "{reply}");
    }
}

#[test]
fn ws_frames() {
    // Every length form decodes, and only once the last octet is there.
    for n in [0, 1, 125, 126, 65_535, MAX_MESSAGE] {
        let payload = vec![0x5A; n];
        let f = masked(true, ws::BINARY, &payload);
        let mut d = Decoder::default();
        d.push(&f[..f.len() - 1]);
        assert_eq!(d.next(), Ok(None), "{n}");
        d.push(&f[f.len() - 1..]);
        assert_eq!(d.next(), Ok(Some(Incoming::Message(payload))), "{n}");
    }
    let bad = |bytes: &[u8], status| assert_eq!(one(bytes), Err(status), "{bytes:?}");
    // Unmasked, a reserved bit, reserved opcodes, a continuation of nothing.
    bad(&frame(ws::BINARY, b"x"), ws::PROTOCOL_ERROR);
    let mut f = masked(true, ws::BINARY, b"x");
    f[0] |= 0x40;
    bad(&f, ws::PROTOCOL_ERROR);
    bad(&masked(true, 3, b""), ws::PROTOCOL_ERROR);
    bad(&masked(true, 0xB, b""), ws::PROTOCOL_ERROR);
    bad(&masked(true, CONTINUATION, b""), ws::PROTOCOL_ERROR);
    // A new message inside a fragmented one.
    let mut two = masked(false, ws::BINARY, b"a");
    two.extend(masked(true, ws::BINARY, b"b"));
    bad(&two, ws::PROTOCOL_ERROR);
    // A fragmented or long control frame, and text.
    bad(&masked(false, ws::PING, b""), ws::PROTOCOL_ERROR);
    bad(&masked(true, ws::PING, &[0; 126]), ws::PROTOCOL_ERROR);
    bad(&masked(true, TEXT, b"x"), ws::UNSUPPORTED_DATA);
    // Lengths not in the shortest form, or with the top bit set.
    bad(&[0x82, 0xFE, 0, 125], ws::PROTOCOL_ERROR);
    bad(
        &[0x82, 0xFF, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF],
        ws::PROTOCOL_ERROR,
    );
    bad(&[0x82, 0xFF, 0x80, 0, 0, 0, 0, 0, 0, 0], ws::PROTOCOL_ERROR);
    // A server frame is final and unmasked.
    assert_eq!(frame(ws::BINARY, b"hi"), [0x82, 2, b'h', b'i']);

    // Over a socket the status is sent and the connection ends.
    let running = host().start(0).unwrap();
    for (bytes, status) in [
        (frame(ws::BINARY, b"x"), ws::PROTOCOL_ERROR),
        (masked(true, TEXT, b"x"), ws::UNSUPPORTED_DATA),
        // A binary message that is no protocol message.
        (masked(true, ws::BINARY, &vec![0; MAX_MESSAGE]), ws::POLICY),
    ] {
        let mut c = Client::greeted(&running);
        c.send_raw(&bytes);
        assert_eq!(c.closed_with(), status);
        assert_eq!(c.frame(), None);
    }
}

#[test]
fn ws_control() {
    let mut d = Decoder::default();
    d.push(&masked(false, ws::BINARY, b"ab"));
    d.push(&masked(true, ws::PING, b"p"));
    d.push(&masked(true, ws::PONG, b"unasked"));
    d.push(&masked(true, CONTINUATION, b"cd"));
    assert_eq!(d.next(), Ok(Some(Incoming::Ping(b"p".to_vec()))));
    assert_eq!(d.next(), Ok(Some(Incoming::Message(b"abcd".to_vec()))));
    assert_eq!(d.next(), Ok(None));

    let running = host().start(0).unwrap();
    let mut c = Client::connect(&running);
    // A hello in two fragments with a ping between them: the ping is answered, then the hello.
    let hello = Message::Hello { version: 1 }.encode().unwrap();
    c.send_raw(&masked(false, ws::BINARY, &hello[..3]));
    c.send_raw(&masked(true, ws::PING, b"hi"));
    assert_eq!(c.frame(), Some((ws::PONG, b"hi".to_vec())));
    c.send_raw(&masked(true, CONTINUATION, &hello[3..]));
    assert!(matches!(c.message(), Message::Welcome { .. }));
    // A close is answered and the TCP connection closed.
    c.send_raw(&masked(true, ws::CLOSE, &ws::NORMAL.to_be_bytes()));
    assert_eq!(c.closed_with(), ws::NORMAL);
    assert_eq!(c.stream.read(&mut [0u8; 16]).ok(), Some(0));
}

#[test]
fn ws_limits() {
    // A frame over the bound is refused from its header, before any payload arrives.
    assert_eq!(
        one(&[0x82, 0xFF, 0x7F, 0, 0, 0, 0, 0, 0, 0]),
        Err(ws::TOO_BIG)
    );
    assert_eq!(one(&[0x82, 0xFF, 0, 0, 0, 0, 0, 1, 0, 1]), Err(ws::TOO_BIG));
    // Fragments that add up past the bound, again from the header of the one too many.
    let mut d = Decoder::default();
    d.push(&masked(false, ws::BINARY, &vec![0; MAX_MESSAGE]));
    assert_eq!(d.next(), Ok(None));
    d.push(&masked(true, CONTINUATION, b"x")[..2]);
    assert_eq!(d.next(), Err(ws::TOO_BIG));

    let running = host().start(0).unwrap();
    let addr = running.addr();
    let mut c = Client::greeted(&running);
    c.send_raw(&[0x82, 0xFF, 0, 0, 0, 1, 0, 0, 0, 0]);
    assert_eq!(c.closed_with(), ws::TOO_BIG);

    // A request head over the bound is not served.
    let head = |pad: usize| {
        format!(
            "GET /{}/wasihost.js HTTP/1.1\r\nHost: {addr}\r\nX: {}\r\n\r\n",
            running.token(),
            "a".repeat(pad)
        )
    };
    assert_eq!(http(addr, &head(4000)).0, 200);
    assert_eq!(http(addr, &head(20_000)).0, 0);

    // Nor is one that does not finish in time (five seconds).
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(LONG)).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\n").unwrap();
    let start = Instant::now();
    assert_eq!(s.read(&mut [0u8; 16]).ok(), Some(0), "closed, not served");
    let waited = start.elapsed();
    assert!(
        waited > Duration::from_secs(3) && waited < Duration::from_secs(15),
        "{waited:?}"
    );
}

#[test]
fn arbitrary_octets_never_panic_the_decoder() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for _ in 0..4000 {
        let mut d = Decoder::default();
        let mut bytes = Vec::new();
        for _ in 0..40 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            bytes.extend_from_slice(&seed.to_le_bytes()[..2]);
        }
        d.push(&bytes);
        for _ in 0..50 {
            if !matches!(d.next(), Ok(Some(_))) {
                break;
            }
        }
    }
}
