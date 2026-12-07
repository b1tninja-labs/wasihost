//! The client state machine against the real host over a real socket.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use wasihost::proto::WINDOW;
use wasihost::{Host, TcpConnect, ws};
use wasihost_client::{Client, Event};

/// The page's part: a WebSocket and the loop that moves messages.
struct Page {
    client: Client,
    socket: TcpStream,
    buffer: Vec<u8>,
}

impl Page {
    fn open(addr: std::net::SocketAddr, token: &str) -> Self {
        let mut socket = TcpStream::connect(addr).unwrap();
        write!(
            socket,
            "GET /{token}/ws HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        let mut one = [0u8];
        while !head.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut one).unwrap();
            head.push(one[0]);
        }
        assert!(head.starts_with(b"HTTP/1.1 101"));
        socket
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        Self {
            client: Client::new(),
            socket,
            buffer: Vec::new(),
        }
    }

    /// Sends what is queued, reads what there is, and returns what it meant.
    fn turn(&mut self) -> Vec<Event> {
        while let Some(m) = self.client.next_message() {
            let frame = ws::client_frame(true, ws::BINARY, [3, 1, 4, 1], &m);
            self.socket.write_all(&frame).unwrap();
        }
        let mut chunk = vec![0u8; 32 * 1024];
        match self.socket.read(&mut chunk) {
            Ok(0) => panic!("the host closed the socket"),
            Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
            Err(_) => {}
        }
        let mut events = Vec::new();
        loop {
            let b = &self.buffer;
            let (header, length) = match b.get(1) {
                Some(126) if b.len() >= 4 => (4, usize::from(u16::from_be_bytes([b[2], b[3]]))),
                Some(&n) if n < 126 => (2, usize::from(n)),
                _ => break,
            };
            if b.len() < header + length {
                break;
            }
            let payload = b[header..header + length].to_vec();
            self.buffer.drain(..header + length);
            events.extend(self.client.receive(&payload).unwrap());
        }
        events
    }
}

#[test]
fn cli_client() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = l.local_addr().unwrap().to_string();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut r = s.try_clone().unwrap();
        let _ = std::io::copy(&mut r, &mut s);
    });
    let running = Host::new([7; 16])
        .capability(TcpConnect::new(vec![target.clone()]))
        .start(0)
        .unwrap();
    let mut page = Page::open(running.addr(), running.token());

    // Several windows, so that credit has to go round in both directions.
    let sent: Vec<u8> = (0..3 * WINDOW).map(|i| (i % 251) as u8).collect();
    let mut back = Vec::new();
    let mut channel = None;
    let mut opened = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while back.len() < sent.len() {
        assert!(Instant::now() < deadline, "stalled at {}", back.len());
        for event in page.turn() {
            match event {
                Event::Welcome(offers) => {
                    assert_eq!(offers[0].grants, std::slice::from_ref(&target));
                    let id = page.client.open("tcp.connect", 1, target.as_bytes());
                    channel = id;
                    page.client.send(id.unwrap(), &sent).unwrap();
                }
                Event::Opened(id) => {
                    assert_eq!(Some(id), channel);
                    opened = true;
                }
                Event::Data(id, data) => {
                    page.client.consumed(id, data.len());
                    back.extend(data);
                }
                other => panic!("{other:?}"),
            }
        }
    }
    assert!(opened);
    assert!(back == sent, "the octets came back changed");
}
