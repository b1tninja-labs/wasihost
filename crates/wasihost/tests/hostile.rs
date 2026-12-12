//! Truncation, mutation and floods over the handshake, the frames and the protocol, against a running host.
//!
//! A panic on a connection's thread would not fail a test by itself, so the panic hook counts them.
//!
//! Each connection leaves a local port unusable for a while, so the round counts are kept small: a few runs in a row
//! with thousands of connections each ran a Windows machine out of ports.

mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::{Client, Dir, LONG, echo, host, open_message, upgrade_request};
use wasihost::proto::{Code, MAX_CHANNELS, Message, VERSION};
use wasihost::{FsRead, MAX_CONNECTIONS, Running, TcpConnect, ws};

static PANICS: AtomicUsize = AtomicUsize::new(0);

/// A repeatable stream of numbers: a failure names its round and happens again.
struct Noise(u64);

impl Noise {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }

    /// One to four octets changed, removed or added, and sometimes the end cut off.
    fn mutate(&mut self, original: &[u8]) -> Vec<u8> {
        const AWKWARD: [u8; 8] = [0, b'\r', b'\n', b' ', b':', b'/', 0x7F, 0xFF];
        let mut bytes = original.to_vec();
        for _ in 0..=self.below(4) {
            let at = self.below(bytes.len().max(1)).min(bytes.len());
            let value = match self.below(2) {
                0 => AWKWARD[self.below(AWKWARD.len())],
                _ => u8::try_from(self.below(256)).unwrap(),
            };
            match self.below(3) {
                0 if at < bytes.len() => bytes[at] = value,
                1 if at < bytes.len() => drop(bytes.remove(at)),
                _ => bytes.insert(at, value),
            }
        }
        if self.below(4) == 0 {
            bytes.truncate(self.below(bytes.len().max(1)));
        }
        bytes
    }
}

/// Sends `bytes`, says there is no more, and returns everything that came back. Fails if the host does not end the
/// connection.
fn finish(mut stream: TcpStream, bytes: &[u8]) -> Vec<u8> {
    // The host may close before it has taken everything.
    let _ = stream.write_all(bytes);
    let _ = stream.shutdown(Shutdown::Write);
    stream.set_read_timeout(Some(LONG)).unwrap();
    let mut back = Vec::new();
    if let Err(e) = stream.read_to_end(&mut back) {
        let kind = e.kind();
        assert!(
            kind != std::io::ErrorKind::WouldBlock && kind != std::io::ErrorKind::TimedOut,
            "the host kept the connection open"
        );
    }
    back
}

fn exchange(addr: SocketAddr, bytes: &[u8]) -> Vec<u8> {
    finish(TcpStream::connect(addr).unwrap(), bytes)
}

/// The host still serves a whole session.
fn alive(running: &Running) {
    drop(Client::greeted(running));
}

fn handshake(running: &Running, noise: &mut Noise) {
    let addr = running.addr();
    let here = addr.to_string();
    let path = format!("/{}/ws", running.token());
    let origin = format!("http://{here}");
    let good = upgrade_request(&path, &here, Some(&origin));
    assert!(exchange(addr, good.as_bytes()).starts_with(b"HTTP/1.1 101"));

    // Every cut before the end of the head gets no upgrade.
    for cut in 0..good.len() {
        let back = exchange(addr, &good.as_bytes()[..cut]);
        assert!(!back.starts_with(b"HTTP/1.1 101"), "cut at {cut}");
    }
    // A mutation is upgraded only if what admits a request survived it.
    for round in 0..200 {
        let request = noise.mutate(good.as_bytes());
        let back = exchange(addr, &request);
        if back.starts_with(b"HTTP/1.1 101") {
            let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
            let header = |name: &str| {
                text.split("\r\n")
                    .filter_map(|line| line.split_once(':'))
                    .find(|(n, _)| *n == name)
                    .map(|(_, value)| value.trim())
            };
            assert!(
                text.starts_with(&format!("get {path} http/1.1\r\n"))
                    && header("host") == Some(here.as_str())
                    && header("origin") == Some(origin.as_str()),
                "round {round}: {text:?}"
            );
        }
    }
    alive(running);
}

fn frames(running: &Running, noise: &mut Noise) {
    let hello = Message::Hello { version: VERSION }.encode().unwrap();
    let good = ws::client_frame(true, ws::BINARY, [1, 2, 3, 4], &hello);
    for cut in 0..good.len() {
        let c = Client::connect(running);
        let back = finish(c.stream, &good[..cut]);
        // A welcome would be a binary frame.
        assert_ne!(back.first(), Some(&0x82), "cut at {cut}");
    }
    let mut two = good.clone();
    two.extend(ws::client_frame(true, ws::PING, [5, 6, 7, 8], b"p"));
    for _ in 0..100 {
        let c = Client::connect(running);
        finish(c.stream, &noise.mutate(&two));
    }
    alive(running);
}

fn protocol(running: &Running, noise: &mut Noise, target: &str) {
    let messages = [
        Message::Hello { version: VERSION },
        open_message(1, "tcp.connect", 1, target.as_bytes()),
        open_message(2, "fs.read", 1, b""),
        Message::Data {
            channel: 1,
            data: b"abc".to_vec(),
        },
        Message::Credit {
            channel: 1,
            credit: u32::MAX,
        },
        Message::Request {
            channel: 2,
            id: 9,
            method: 2,
            payload: [&[0u8; 8][..], &64u32.to_le_bytes(), b"a.txt"].concat(),
        },
        Message::Request {
            channel: 2,
            id: 10,
            method: 1,
            payload: 0u32.to_le_bytes().to_vec(),
        },
        Message::Cancel { channel: 2, id: 9 },
        Message::End { channel: 1 },
        Message::Close { channel: 1 },
    ];
    for _ in 0..100 {
        let mut c = Client::greeted(running);
        let mut bytes = Vec::new();
        for _ in 0..12 {
            // Mostly in order after the hello, so that channels exist for the later ones to reach.
            let m = &messages[1 + noise.below(messages.len() - 1)];
            let mut encoded = m.encode().unwrap();
            if noise.below(3) == 0 {
                encoded = noise.mutate(&encoded);
            }
            bytes.extend(ws::client_frame(true, ws::BINARY, [2, 4, 6, 8], &encoded));
        }
        c.send_raw(&messages[1..3].iter().fold(Vec::new(), |mut all, m| {
            all.extend(ws::client_frame(
                true,
                ws::BINARY,
                [1, 1, 1, 1],
                &m.encode().unwrap(),
            ));
            all
        }));
        finish(c.stream, &bytes);
    }
    alive(running);
}

fn connection_flood(running: &Running) {
    let addr = running.addr();
    let flood: Vec<TcpStream> = (0..MAX_CONNECTIONS * 4)
        .map(|_| TcpStream::connect(addr).unwrap())
        .collect();
    // Those over the bound are closed at once, not queued and not given a thread until the time limit.
    let mut kept = 0;
    for mut s in &flood {
        s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        match s.read(&mut [0u8; 1]) {
            Ok(0) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                kept += 1;
            }
            Ok(_) => panic!("served without asking"),
            Err(_) => {}
        }
    }
    assert!(kept <= MAX_CONNECTIONS, "{kept} connections held");
    drop(flood);
    // The slots come back.
    let deadline = Instant::now() + LONG;
    let path = format!("/{}/wasihost.js", running.token());
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    while !exchange(addr, request.as_bytes()).starts_with(b"HTTP/1.1 200") {
        assert!(Instant::now() < deadline, "the flood was not let go");
        thread::sleep(Duration::from_millis(50));
    }
}

fn message_flood(running: &Running, target: &str) {
    // Channels past the bound are refused, and the connection lives.
    let mut c = Client::greeted(running);
    let bound = u32::try_from(MAX_CHANNELS).unwrap();
    for channel in 1..=bound {
        assert!(matches!(
            c.open(channel, "tcp.connect", target.as_bytes()),
            Message::Opened { .. }
        ));
    }
    for channel in bound + 1..bound + 200 {
        assert_eq!(
            c.refused(channel, "tcp.connect", target.as_bytes()),
            Code::Limit
        );
    }
    // Pings and channels opened and closed at once, as fast as they can be written.
    let mut c = Client::greeted(running);
    let mut bytes = Vec::new();
    for channel in 1..=200u32 {
        for m in [
            open_message(channel, "tcp.connect", 1, target.as_bytes()),
            Message::Close { channel },
        ] {
            bytes.extend(ws::client_frame(
                true,
                ws::BINARY,
                [3, 3, 3, 3],
                &m.encode().unwrap(),
            ));
        }
        bytes.extend(ws::client_frame(true, ws::PING, [4, 4, 4, 4], b"p"));
    }
    c.send_raw(&bytes);
    let mut pongs = 0;
    while pongs < 200 {
        match c.frame().expect("the connection lives") {
            (ws::PONG, _) => pongs += 1,
            (ws::CLOSE, p) => panic!("closed: {p:?}"),
            _ => {}
        }
    }
    alive(running);
}

#[test]
fn h_hostile() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PANICS.fetch_add(1, Ordering::SeqCst);
        previous(info);
    }));
    let (granted, _accepted) = echo();
    let target = granted.to_string();
    // Granted to nobody: nothing a mutation produces may reach it.
    let forbidden = TcpListener::bind("127.0.0.1:0").unwrap();
    forbidden.set_nonblocking(true).unwrap();
    let dir = Dir::new("hostile");
    std::fs::write(dir.0.join("a.txt"), b"contents").unwrap();
    let running = host()
        .capability(TcpConnect::new(vec![target.clone()]))
        .capability(FsRead::new("docs", &dir.0).unwrap())
        .start(0)
        .unwrap();
    let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
    handshake(&running, &mut noise);
    frames(&running, &mut noise);
    protocol(&running, &mut noise, &target);
    connection_flood(&running);
    message_flood(&running, &target);
    assert!(
        forbidden.accept().is_err(),
        "an ungranted target was reached"
    );
    assert_eq!(PANICS.load(Ordering::SeqCst), 0, "a thread panicked");
}
