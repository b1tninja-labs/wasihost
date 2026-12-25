//! The capability and grant model, streams and their flow control, and teardown.

mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{Client, LONG, echo, host, open_message};
use wasihost::proto::{Code, MAX_DATA, Message, VERSION, WINDOW};
use wasihost::{Capability, Channel, Fault, Sink, TcpConnect, ws};

fn refused_version(c: &mut Client, channel: u32, capability: &str, params: &[u8]) {
    c.send(&open_message(channel, capability, 2, params));
    assert!(matches!(
        c.message(),
        Message::Error {
            code: Code::Version,
            ..
        }
    ));
    assert_eq!(c.message(), Message::Close { channel });
}

#[test]
fn cap_negotiate() {
    let (granted, _accepted) = echo();
    let target = granted.to_string();
    let running = host()
        .capability(TcpConnect::new(vec![target.clone()]))
        .start(0)
        .unwrap();
    let mut c = Client::connect(&running);
    c.send(&Message::Hello { version: VERSION });
    let Message::Welcome { version, offers } = c.message() else {
        panic!("no welcome");
    };
    assert_eq!(version, VERSION);
    assert_eq!(offers.len(), 1);
    assert_eq!(
        (offers[0].name.as_str(), offers[0].version),
        ("tcp.connect", 1)
    );
    assert_eq!(offers[0].grants, std::slice::from_ref(&target));

    assert!(matches!(
        c.open(1, "tcp.connect", target.as_bytes()),
        Message::Opened { channel: 1, .. }
    ));
    assert_eq!(c.refused(2, "fs.read", b""), Code::UnknownCapability);
    refused_version(&mut c, 3, "tcp.connect", target.as_bytes());
    // The channel that was open and the grant are as before.
    c.echoed(1, b"still here");
    assert!(matches!(
        c.open(4, "tcp.connect", target.as_bytes()),
        Message::Opened { channel: 4, .. }
    ));

    // A protocol version that is not spoken ends the connection with a typed error.
    let mut c = Client::connect(&running);
    c.send(&Message::Hello { version: 99 });
    assert!(matches!(
        c.message(),
        Message::Error {
            code: Code::Version,
            ..
        }
    ));
    assert_eq!(c.closed_with(), ws::POLICY);
}

#[test]
fn cap_deny() {
    let running = host().start(0).unwrap();
    let mut c = Client::connect(&running);
    c.send(&Message::Hello { version: VERSION });
    assert_eq!(
        c.message(),
        Message::Welcome {
            version: VERSION,
            offers: vec![]
        }
    );
    let (listening, accepted) = echo();
    let target = listening.to_string();
    for (channel, capability) in [(1, "tcp.connect"), (2, "fs.read")] {
        assert_eq!(
            c.refused(channel, capability, target.as_bytes()),
            Code::UnknownCapability
        );
    }
    // What follows for the refused channel does nothing; the connection answers the ping after it.
    c.send(&Message::Data {
        channel: 1,
        data: b"x".to_vec(),
    });
    c.send(&Message::Request {
        channel: 2,
        id: 1,
        method: 1,
        payload: vec![],
    });
    c.send_raw(&ws::client_frame(true, ws::PING, [1; 4], b"hi"));
    assert_eq!(c.frame(), Some((ws::PONG, b"hi".to_vec())));
    assert!(accepted.recv_timeout(Duration::from_millis(200)).is_err());
}

/// A stream capability that takes data and never hands the credit back; it says when it is dropped.
struct Hoard(mpsc::Sender<()>);

struct Hoarded(mpsc::Sender<()>);

impl Capability for Hoard {
    fn name(&self) -> &'static str {
        "test.hoard"
    }

    fn version(&self) -> u16 {
        1
    }

    fn grants(&self) -> Vec<String> {
        Vec::new()
    }

    fn open(&self, _: &[u8], sink: Sink) -> Result<Box<dyn Channel>, Fault> {
        sink.opened();
        Ok(Box::new(Hoarded(self.0.clone())))
    }
}

impl Channel for Hoarded {
    fn data(&mut self, data: Vec<u8>) -> Result<(), Fault> {
        // An empty one costs no credit, so it must not get this far: a channel may queue what it is given.
        if data.is_empty() {
            return Err(Fault::new(Code::BadRequest, "empty data"));
        }
        Ok(())
    }
}

impl Drop for Hoarded {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// A server that writes more than a window, then reports how its connection ended.
fn flood() -> (String, mpsc::Receiver<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let _ = s.write_all(&vec![7u8; 64 * WINDOW as usize]);
        let _ = s.read(&mut [0u8; 1]);
        let _ = tx.send(());
    });
    (addr, rx)
}

/// Reads channel 1 up to its window and gives nothing back.
fn fill_window(c: &mut Client) {
    let mut got = 0;
    while got < WINDOW as usize {
        let Message::Data { channel: 1, data } = c.message() else {
            panic!("only data");
        };
        got += data.len();
    }
    assert_eq!(got, WINDOW as usize);
}

#[test]
fn cap_streams() {
    let (flooding, _ended) = flood();
    let (echoing, _accepted) = echo();
    let echoing = echoing.to_string();
    let (dropped, _) = mpsc::channel();
    let deaf = silent();
    let targets = vec![flooding.clone(), echoing.clone(), deaf.clone()];
    let running = host()
        .capability(TcpConnect::new(targets))
        .capability(Hoard(dropped))
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    c.open(1, "tcp.connect", flooding.as_bytes());
    fill_window(&mut c);
    c.stream
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    assert_eq!(c.frame(), None, "nothing beyond the window");
    c.stream.set_read_timeout(Some(LONG)).unwrap();

    // The stream that is not read does not stall another one.
    assert!(matches!(
        c.open(2, "tcp.connect", echoing.as_bytes()),
        Message::Opened { channel: 2, .. }
    ));
    c.echoed(2, b"ping");
    // Credit lets exactly that much more through.
    c.send(&Message::Credit {
        channel: 1,
        credit: 100,
    });
    assert!(matches!(c.message(), Message::Data { channel: 1, data } if data.len() == 100));

    // Nor does a target that never reads. Data goes to it until the credit stops coming back, so that the writer is
    // stuck with more waiting behind it.
    let mut c = Client::greeted(&running);
    c.open(1, "tcp.connect", deaf.as_bytes());
    c.stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let (mut allowed, mut sent) = (WINDOW as usize, 0);
    loop {
        while allowed >= MAX_DATA {
            c.send(&Message::Data {
                channel: 1,
                data: vec![0; MAX_DATA],
            });
            allowed -= MAX_DATA;
            sent += MAX_DATA;
            assert!(sent < 1024 * WINDOW as usize, "the target takes it all");
        }
        let Some((_, frame)) = c.frame() else {
            break;
        };
        let Ok(Message::Credit { credit, .. }) = Message::decode(&frame) else {
            panic!("only credit");
        };
        allowed += credit as usize;
    }
    // Well within the time a write to the target may block.
    c.stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    assert!(matches!(
        c.open(2, "tcp.connect", echoing.as_bytes()),
        Message::Opened { channel: 2, .. }
    ));
    c.echoed(2, b"ping");
    c.send_raw(&ws::client_frame(true, ws::PING, [1; 4], b"deaf"));
    assert_eq!(c.frame(), Some((ws::PONG, b"deaf".to_vec())));

    // The other direction: a window of data is taken, one octet more ends the connection.
    let mut c = Client::greeted(&running);
    c.open(1, "test.hoard", b"");
    // Empty data is dropped: the channel never sees it and the connection lives.
    c.send(&Message::Data {
        channel: 1,
        data: vec![],
    });
    c.send_raw(&ws::client_frame(true, ws::PING, [1; 4], b"empty"));
    assert_eq!(c.frame(), Some((ws::PONG, b"empty".to_vec())));
    for _ in 0..WINDOW as usize / MAX_DATA {
        c.send(&Message::Data {
            channel: 1,
            data: vec![0; MAX_DATA],
        });
    }
    c.send_raw(&ws::client_frame(true, ws::PING, [1; 4], b"in"));
    assert_eq!(c.frame(), Some((ws::PONG, b"in".to_vec())));
    c.send(&Message::Data {
        channel: 1,
        data: vec![0],
    });
    assert_eq!(c.closed_with(), ws::POLICY);
}

/// A target that accepts and then neither reads, writes nor closes.
fn silent() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    thread::spawn(move || {
        let _held: Vec<_> = l.incoming().collect();
    });
    addr
}

fn eventually(done: impl Fn() -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "still there: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cap_teardown() {
    // One target that only reads, one that only writes and is stopped by the missing credit.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let reading = l.local_addr().unwrap().to_string();
    let (tx, read_ended) = mpsc::channel();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let _ = s.read_to_end(&mut Vec::new());
        let _ = tx.send(());
    });
    let (flooding, write_ended) = flood();
    let silent = silent();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let ending = l.local_addr().unwrap().to_string();
    let (tx, ending_read_ended) = mpsc::channel();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let _ = s.shutdown(Shutdown::Write);
        let _ = tx.send(s.read_to_end(&mut Vec::new()).is_ok());
    });
    let (dropped, channel_dropped) = mpsc::channel();
    let targets = [&flooding, &reading, &silent, &ending];
    let tcp = TcpConnect::new(targets.map(Clone::clone).to_vec());
    let running = host()
        .capability(tcp.clone())
        .capability(Hoard(dropped))
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    c.open(1, "tcp.connect", flooding.as_bytes());
    fill_window(&mut c);
    assert!(matches!(
        c.open(2, "tcp.connect", reading.as_bytes()),
        Message::Opened { channel: 2, .. }
    ));
    assert!(matches!(
        c.open(3, "test.hoard", b""),
        Message::Opened { channel: 3, .. }
    ));
    // To a target that never sends or closes: one channel stays open, one is closed, one half closed and then closed.
    for channel in 4..=6 {
        assert!(matches!(
            c.open(channel, "tcp.connect", silent.as_bytes()),
            Message::Opened { .. }
        ));
    }
    c.send(&Message::Close { channel: 5 });
    c.send(&Message::End { channel: 6 });
    c.send(&Message::Close { channel: 6 });
    // A target that ends its side first and then reads: the client hears the end and keeps the channel.
    assert!(matches!(
        c.open(7, "tcp.connect", ending.as_bytes()),
        Message::Opened { channel: 7, .. }
    ));
    assert_eq!(c.message(), Message::End { channel: 7 });
    // The closed ones are let go while the connection lives.
    eventually(|| tcp.connections() == 4, "the closed channels");
    assert!(read_ended.try_recv().is_err() && channel_dropped.try_recv().is_err());
    // The client goes away without a word.
    drop(c);
    channel_dropped.recv_timeout(LONG).expect("the channel");
    read_ended.recv_timeout(LONG).expect("the reading target");
    write_ended.recv_timeout(LONG).expect("the writing target");
    let ended = ending_read_ended.recv_timeout(LONG);
    assert!(ended.expect("the target that ended first"));
    eventually(|| tcp.connections() == 0, "the silent target's channel");
}

#[test]
fn a_client_that_breaks_the_protocol_is_dropped() {
    let (granted, _rx) = echo();
    let target = granted.to_string();
    let running = host()
        .capability(TcpConnect::new(vec![target.clone()]))
        .start(0)
        .unwrap();
    let open = open_message(1, "tcp.connect", 1, target.as_bytes());
    // Open before hello.
    let mut c = Client::connect(&running);
    c.send(&open);
    assert_eq!(c.closed_with(), ws::POLICY);
    // A reused channel, a channel never opened, a message only a host sends.
    let response = Message::Response {
        channel: 1,
        id: 1,
        payload: vec![],
    };
    for bad in [open, Message::Close { channel: 9 }, response] {
        let mut c = Client::greeted(&running);
        c.open(1, "tcp.connect", target.as_bytes());
        c.send(&bad);
        assert_eq!(c.closed_with(), ws::POLICY, "{bad:?}");
    }
}
