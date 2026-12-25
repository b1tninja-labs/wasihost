//! `tcp.connect`.

mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use common::{Client, LONG, echo, host};
use wasihost::proto::{Code, MAX_DATA, Message, WINDOW};
use wasihost::{TcpConnect, ws};

#[test]
fn tcp_allow() {
    let (granted, accepted) = echo();
    let (other, other_accepted) = echo();
    let target = granted.to_string();
    let running = host()
        .capability(TcpConnect::new(vec![target.clone()]))
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);

    // The other server, a different spelling of the granted one, and an empty target are all refused.
    let alias = format!("localhost:{}", granted.port());
    for (channel, bad) in (1..).zip([other.to_string(), alias, String::new()]) {
        assert_eq!(
            c.refused(channel, "tcp.connect", bad.as_bytes()),
            Code::NotGranted
        );
    }
    assert!(
        other_accepted
            .recv_timeout(Duration::from_millis(200))
            .is_err()
    );
    assert!(accepted.try_recv().is_err(), "nothing was connected yet");

    let opened = c.open(4, "tcp.connect", target.as_bytes());
    assert_eq!(
        opened,
        Message::Opened {
            channel: 4,
            credit: WINDOW
        }
    );
    c.echoed(4, b"ping");
    // After the close, late data for the channel is dropped and the connection lives on.
    c.send(&Message::Close { channel: 4 });
    c.send(&Message::Data {
        channel: 4,
        data: b"late".to_vec(),
    });
    assert!(matches!(
        c.open(5, "tcp.connect", target.as_bytes()),
        Message::Opened { channel: 5, .. }
    ));
}

#[test]
fn tcp_resolve() {
    let (server, accepted) = echo();
    // The grant is a name; the server listens on one of the addresses it may resolve to.
    let name = format!("localhost:{}", server.port());
    let running = host()
        .capability(TcpConnect::new(vec![name.clone()]))
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    // The page cannot put an address where the name was granted.
    assert_eq!(
        c.refused(1, "tcp.connect", server.to_string().as_bytes()),
        Code::NotGranted
    );
    assert!(accepted.try_recv().is_err());
    assert!(matches!(
        c.open(2, "tcp.connect", name.as_bytes()),
        Message::Opened { channel: 2, .. }
    ));
    accepted.recv_timeout(LONG).expect("a connection");
    c.echoed(2, b"by name");
}

/// A host granted one target, a channel to it, and the target's end of the connection.
fn relay() -> (wasihost::Running, Client, TcpStream) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let running = host()
        .capability(TcpConnect::new(vec![addr.clone()]))
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    assert!(matches!(
        c.open(1, "tcp.connect", addr.as_bytes()),
        Message::Opened { .. }
    ));
    let (server, _) = l.accept().unwrap();
    server.set_read_timeout(Some(LONG)).unwrap();
    (running, c, server)
}

fn data(bytes: &[u8]) -> Message {
    Message::Data {
        channel: 1,
        data: bytes.to_vec(),
    }
}

fn credit(n: u32) -> Message {
    Message::Credit {
        channel: 1,
        credit: n,
    }
}

#[test]
fn tcp_relay() {
    let end = Message::End { channel: 1 };
    let close = Message::Close { channel: 1 };

    // The client ends first: the target reads to the end and can still answer.
    let (_running, mut c, mut server) = relay();
    c.send(&data(b"question"));
    c.send(&end);
    let mut heard = Vec::new();
    server.read_to_end(&mut heard).unwrap();
    assert_eq!(heard, b"question");
    assert_eq!(c.message(), credit(8));
    server.write_all(b"answer").unwrap();
    assert_eq!(c.message(), data(b"answer"));
    server.shutdown(Shutdown::Write).unwrap();
    assert_eq!(c.message(), end);
    assert_eq!(c.message(), close);

    // Many distinct messages to a target that is late to read, so that they wait for the writer: all of them arrive,
    // in order.
    let (_running, mut c, mut server) = relay();
    let reading = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        let mut heard = Vec::new();
        server.read_to_end(&mut heard).unwrap();
        heard
    });
    let chunks: Vec<Vec<u8>> = (0..=255).map(|i| vec![i; MAX_DATA]).collect();
    let mut allowed = WINDOW as usize;
    for chunk in &chunks {
        while allowed < chunk.len() {
            let Message::Credit { credit, .. } = c.message() else {
                panic!("only credit");
            };
            allowed += credit as usize;
        }
        allowed -= chunk.len();
        c.send(&data(chunk));
    }
    c.send(&end);
    let heard = reading.join().unwrap();
    assert_eq!(heard.len(), 256 * MAX_DATA);
    assert!(heard == chunks.concat(), "the octets changed on the way");

    // The target ends first: the client hears of it and can still send.
    let (_running, mut c, mut server) = relay();
    server.write_all(b"greeting").unwrap();
    server.shutdown(Shutdown::Write).unwrap();
    assert_eq!(c.message(), data(b"greeting"));
    assert_eq!(c.message(), end);
    c.send(&data(b"reply"));
    assert_eq!(c.message(), credit(5));
    c.send(&end);
    assert_eq!(c.message(), close);
    let mut heard = Vec::new();
    server.read_to_end(&mut heard).unwrap();
    assert_eq!(heard, b"reply");

    // A connection that breaks is an error on its stream, not an end, and the session lives on. Closing a socket with
    // unread data resets it.
    let (_running, mut c, server) = relay();
    c.send(&data(b"unread"));
    assert_eq!(c.message(), credit(6));
    server.peek(&mut [0u8; 1]).unwrap();
    drop(server);
    assert!(matches!(
        c.message(),
        Message::Error {
            channel: 1,
            id: 0,
            code: Code::Io,
            ..
        }
    ));
    assert_eq!(c.message(), close);
    assert_eq!(c.refused(2, "tcp.connect", b"nowhere:1"), Code::NotGranted);

    // Data after the client's own end breaks the protocol, empty data too.
    for late in [&b"more"[..], b""] {
        let (_running, mut c, _server) = relay();
        c.send(&end);
        c.send(&data(late));
        assert_eq!(c.closed_with(), ws::POLICY);
    }

    // Payload octets are not in what a message prints.
    let shown = format!("{:?}", data(b"secret"));
    assert_eq!(shown, "Data(1, 6 octets)");
    // Nor in what the frame decoder prints, holding them or handing them out.
    let shown = format!("{:?}", ws::Incoming::Message(b"secret".to_vec()));
    assert_eq!(shown, "Message(6 octets)");
    let shown = format!("{:?}", ws::Incoming::Ping(b"secret".to_vec()));
    assert_eq!(shown, "Ping(6 octets)");
    let mut decoder = ws::Decoder::default();
    let part = ws::client_frame(false, ws::BINARY, [1; 4], b"secret");
    decoder.push(&part);
    decoder.push(&part[..7]);
    assert_eq!(decoder.next(), Ok(None));
    let shown = format!("{decoder:?}");
    assert_eq!(shown, "Decoder(7 octets buffered, 6 of a message)");
}

#[test]
fn an_idle_channel_stays_open() {
    let (_running, mut c, mut server) = relay();
    // Longer than several of the reader's looks at whether the channel is closed.
    thread::sleep(Duration::from_millis(600));
    server.write_all(b"late").unwrap();
    assert_eq!(c.message(), data(b"late"));
    c.send(&data(b"still"));
    assert_eq!(c.message(), credit(5));
    let mut heard = [0u8; 5];
    server.read_exact(&mut heard).unwrap();
    assert_eq!(&heard, b"still");
}

#[test]
fn what_was_sent_before_a_close_still_arrives_and_the_socket_ends() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut all = Vec::new();
        let _ = s.read_to_end(&mut all);
        let _ = tx.send(all.len());
    });
    let running = host()
        .capability(TcpConnect::new(vec![addr.clone()]))
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    c.open(1, "tcp.connect", addr.as_bytes());
    for _ in 0..4 {
        c.send(&Message::Data {
            channel: 1,
            data: vec![1; MAX_DATA],
        });
    }
    c.send(&Message::Close { channel: 1 });
    assert_eq!(rx.recv_timeout(LONG).unwrap(), 4 * MAX_DATA);
}

#[test]
fn a_close_with_unread_target_data_does_not_lose_what_was_sent() {
    let (_running, mut c, server) = relay();
    let mut reading = server.try_clone().unwrap();
    // Far more than the window, so that the host holds some of it unread.
    let mut sending = server;
    thread::spawn(move || {
        let _ = sending.write_all(&vec![7; 4 * WINDOW as usize]);
    });
    // The client takes a window and grants nothing back.
    let mut got = 0;
    while got < WINDOW as usize {
        let Message::Data { data, .. } = c.message() else {
            panic!("only data");
        };
        got += data.len();
    }
    for _ in 0..WINDOW as usize / MAX_DATA {
        c.send(&data(&vec![1; MAX_DATA]));
    }
    c.send(&Message::Close { channel: 1 });
    // The target gets to reading only later.
    thread::sleep(Duration::from_millis(500));
    let mut heard = Vec::new();
    // What it had sent may come back as an error; what matters is what it could read.
    let mut chunk = vec![0; MAX_DATA];
    let ended = loop {
        match reading.read(&mut chunk) {
            Ok(0) => break Ok(()),
            Ok(n) => heard.extend_from_slice(&chunk[..n]),
            Err(e) => break Err(e.kind()),
        }
    };
    assert_eq!((heard.len(), ended), (WINDOW as usize, Ok(())));
}

#[test]
fn a_channel_ended_as_soon_as_it_opens_ends_in_order() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let running = host()
        .capability(TcpConnect::new(vec![addr.clone()]))
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    // Many times: what this guards against struck only some of the connections.
    for channel in 1..=16 {
        assert!(matches!(
            c.open(channel, "tcp.connect", addr.as_bytes()),
            Message::Opened { .. }
        ));
        c.send(&Message::End { channel });
        let (mut server, _) = l.accept().unwrap();
        server.set_read_timeout(Some(LONG)).unwrap();
        assert_eq!(server.read_to_end(&mut Vec::new()).unwrap(), 0);
        drop(server);
        assert_eq!(c.message(), Message::End { channel }, "channel {channel}");
        assert_eq!(c.message(), Message::Close { channel });
    }
}
