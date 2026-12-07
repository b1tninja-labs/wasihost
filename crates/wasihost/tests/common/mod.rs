//! A client of the host over real sockets, shared by the integration tests.

#![allow(dead_code)] // each test file uses part of it

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use wasihost::proto::{Code, Message, VERSION};
use wasihost::{Host, Running, ws};

pub const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
pub const LONG: Duration = Duration::from_secs(20);

/// A scratch directory outside the repository, removed on drop.
pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("wasihost-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One request; the status (0 when there is no reply) and everything that came back.
pub fn http(addr: SocketAddr, request: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(LONG)).unwrap();
    // A refusal may close the socket before the whole request is written.
    let _ = s.write_all(request.as_bytes());
    let mut all = Vec::new();
    let _ = s.read_to_end(&mut all);
    let text = String::from_utf8_lossy(&all).into_owned();
    let status = text.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, text)
}

pub fn upgrade_request(path: &str, host: &str, origin: Option<&str>) -> String {
    let origin = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
    format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\n{origin}Upgrade: websocket\r\nConnection: keep-alive, Upgrade\r\n\
         Sec-WebSocket-Key: {KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )
}

pub struct Client {
    pub stream: TcpStream,
    buffer: Vec<u8>,
}

impl Client {
    pub fn connect(host: &Running) -> Self {
        let addr = host.addr();
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        let path = format!("/{}/ws", host.token());
        let origin = format!("http://{addr}");
        let request = upgrade_request(&path, &addr.to_string(), Some(&origin));
        stream.write_all(request.as_bytes()).unwrap();
        let mut head = Vec::new();
        let mut one = [0u8];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut one).unwrap();
            head.push(one[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        assert!(head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
        Self {
            stream,
            buffer: Vec::new(),
        }
    }

    pub fn greeted(host: &Running) -> Self {
        let mut c = Self::connect(host);
        c.send(&Message::Hello { version: VERSION });
        assert!(matches!(c.message(), Message::Welcome { .. }));
        c
    }

    pub fn send_raw(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
    }

    pub fn send(&mut self, m: &Message) {
        let f = ws::client_frame(true, ws::BINARY, [9, 8, 7, 6], &m.encode().unwrap());
        self.send_raw(&f);
    }

    /// The next frame from the server: opcode and payload.
    pub fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        loop {
            let b = &self.buffer;
            if b.len() >= 2 {
                assert_eq!(b[1] & 0x80, 0, "a server frame is not masked");
                let (header, n) = match b[1] {
                    126 if b.len() >= 4 => (4, usize::from(u16::from_be_bytes([b[2], b[3]]))),
                    126 | 127 => (usize::MAX / 2, 0),
                    n => (2, usize::from(n)),
                };
                if b.len() >= header.saturating_add(n) {
                    let opcode = b[0] & 0x0F;
                    let payload = b[header..header + n].to_vec();
                    self.buffer.drain(..header + n);
                    return Some((opcode, payload));
                }
            }
            let mut chunk = [0u8; 8192];
            match self.stream.read(&mut chunk) {
                Ok(0) | Err(_) => return None,
                Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
            }
        }
    }

    pub fn message(&mut self) -> Message {
        let (opcode, payload) = self.frame().expect("a message");
        assert_eq!(opcode, ws::BINARY);
        Message::decode(&payload).unwrap()
    }

    /// The status of the close frame that follows, other frames before it skipped.
    pub fn closed_with(&mut self) -> u16 {
        loop {
            match self.frame() {
                Some((ws::CLOSE, p)) => return u16::from_be_bytes([p[0], p[1]]),
                Some(_) => {}
                None => panic!("no close frame"),
            }
        }
    }

    pub fn open(&mut self, channel: u32, capability: &str, params: &[u8]) -> Message {
        self.send(&open_message(channel, capability, 1, params));
        self.message()
    }

    pub fn refused(&mut self, channel: u32, capability: &str, params: &[u8]) -> Code {
        let Message::Error { code, id: 0, .. } = self.open(channel, capability, params) else {
            panic!("not refused");
        };
        assert_eq!(self.message(), Message::Close { channel });
        code
    }

    pub fn request(&mut self, method: u16, payload: &[u8]) -> Result<Vec<u8>, Code> {
        self.send(&Message::Request {
            channel: 1,
            id: 77,
            method,
            payload: payload.to_vec(),
        });
        match self.message() {
            Message::Response {
                id: 77, payload, ..
            } => Ok(payload),
            Message::Error { id: 77, code, .. } => Err(code),
            m => panic!("{m:?}"),
        }
    }

    /// Sends `data` on `channel` and waits until it and its credit have come back from an echo.
    pub fn echoed(&mut self, channel: u32, data: &[u8]) {
        self.send(&Message::Data {
            channel,
            data: data.to_vec(),
        });
        let (mut back, mut credit) = (Vec::new(), 0);
        while back.len() < data.len() || credit < data.len() {
            match self.message() {
                Message::Data { channel: c, data } if c == channel => back.extend(data),
                Message::Credit {
                    channel: c,
                    credit: n,
                } if c == channel => credit += n as usize,
                m => panic!("{m:?}"),
            }
        }
        assert_eq!((back.as_slice(), credit), (data, data.len()));
    }
}

pub fn open_message(channel: u32, capability: &str, version: u16, params: &[u8]) -> Message {
    Message::Open {
        channel,
        capability: capability.into(),
        version,
        params: params.to_vec(),
    }
}

pub fn host() -> Host {
    Host::new([0xAB; 16])
}

/// A TCP server that echoes every connection and reports each one.
pub fn echo() -> (SocketAddr, mpsc::Receiver<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let _ = tx.send(());
            thread::spawn(move || {
                let mut r = s.try_clone().unwrap();
                let _ = std::io::copy(&mut r, &mut s);
            });
        }
    });
    (addr, rx)
}
