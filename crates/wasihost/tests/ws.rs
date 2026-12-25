//! The WebSocket server side: handshake, frames, control frames and limits.

mod common;

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::thread;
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
        // The right length, with an octet that is not base64, and without the two pad characters.
        (good.replace(KEY, "dGhlIHNhbXBsZSBub25jZ!=="), 400),
        (good.replace(KEY, "dGhlIHNhbXBsZSBub25jZQAA"), 400),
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
    // A head that is not UTF-8, and one cut short by a client that has no more to send.
    let mut not_utf8 = good.clone().into_bytes();
    not_utf8.truncate(good.len() - 2);
    not_utf8.extend_from_slice(b"X: \xFF\r\n\r\n");
    for request in [&not_utf8[..], &good.as_bytes()[..good.len() - 2]] {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(LONG)).unwrap();
        s.write_all(request).unwrap();
        s.shutdown(Shutdown::Write).unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 400 "), "{reply:?}");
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

    // A request head over the bound of 8 KiB is refused, to the octet.
    let head = |length: usize| {
        let start = format!(
            "GET /{}/wasihost.js HTTP/1.1\r\nHost: {addr}\r\nX: ",
            running.token()
        );
        let pad = "a".repeat(length - start.len() - 4);
        format!("{start}{pad}\r\n\r\n")
    };
    // In two parts, so that a read ends short of the bound and the next one could pass it.
    // The last is far more than is read.
    for (length, status) in [(8192, "200"), (8193, "431"), (40_000, "431")] {
        let request = head(length);
        assert_eq!(request.len(), length);
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(LONG)).unwrap();
        s.write_all(&request.as_bytes()[..8100]).unwrap();
        thread::sleep(Duration::from_millis(200));
        s.write_all(&request.as_bytes()[8100..]).unwrap();
        let mut reply = Vec::new();
        s.read_to_end(&mut reply).unwrap();
        let reply = String::from_utf8_lossy(&reply);
        assert_eq!(reply.get(9..12), Some(status), "{length}");
    }

    // A head that does not finish in time (five seconds) is refused too, however it trickles in.
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nX: ").unwrap();
    let start = Instant::now();
    let (mut reply, mut chunk) = (Vec::new(), [0u8; 1024]);
    loop {
        assert!(start.elapsed() < Duration::from_secs(15), "not refused");
        let _ = s.write_all(b"a");
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => reply.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => panic!("{e}"),
        }
    }
    let waited = start.elapsed();
    assert!(reply.starts_with(b"HTTP/1.1 408 "), "{reply:?}");
    assert!(waited > Duration::from_secs(3), "{waited:?}");
    // And the connection is soon let go, though the client goes on sending: a write then fails.
    let refused = Instant::now();
    while s.write_all(b"a").is_ok() {
        assert!(
            refused.elapsed() < Duration::from_millis(1500),
            "still held"
        );
        thread::sleep(Duration::from_millis(150));
    }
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

#[test]
fn a_client_that_is_still_sending_gets_the_close_status() {
    let running = host().start(0).unwrap();
    // A message refused from its header, and a refused frame with more behind it.
    let mut text = masked(true, TEXT, b"x");
    text.extend(vec![0; 100_000]);
    for (bytes, status) in [
        (masked(true, ws::BINARY, &vec![0; 70_000]), ws::TOO_BIG),
        (text, ws::UNSUPPORTED_DATA),
    ] {
        let mut c = Client::greeted(&running);
        // The host may refuse before the last octet is written.
        let _ = c.stream.write_all(&bytes);
        assert_eq!(c.closed_with(), status);
        assert_eq!(c.stream.read(&mut [0u8; 16]).ok(), Some(0));
    }
}

#[test]
fn a_close_frame_body_is_checked() {
    let close = |body: &[u8]| one(&masked(true, ws::CLOSE, body));
    let coded = |code: u16, reason: &[u8]| [&code.to_be_bytes()[..], reason].concat();
    // No body, or a status that may be sent (RFC 6455 section 7.4) and a UTF-8 reason.
    assert_eq!(close(b""), Ok(Some(Incoming::Close)));
    for code in [1000, 1001, 1003, 1007, 1011, 2999, 3000, 4999] {
        let body = coded(code, "bye \u{e9}".as_bytes());
        assert_eq!(close(&body), Ok(Some(Incoming::Close)), "{code}");
    }
    // Half a status, one not used or reserved, and a reason that is not UTF-8 (section 8.1).
    assert_eq!(close(&[3]), Err(ws::PROTOCOL_ERROR));
    for code in [0, 999, 1004, 1005, 1006, 1015, 5000, u16::MAX] {
        assert_eq!(close(&coded(code, b"")), Err(ws::PROTOCOL_ERROR), "{code}");
    }
    assert_eq!(close(&coded(1000, &[0xFF, 0xFE])), Err(1007));

    let running = host().start(0).unwrap();
    let mut c = Client::greeted(&running);
    c.send_raw(&masked(true, ws::CLOSE, &coded(1005, b"")));
    assert_eq!(c.closed_with(), ws::PROTOCOL_ERROR);
}
