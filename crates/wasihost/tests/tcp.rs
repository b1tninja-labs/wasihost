//! `tcp.connect`.

mod common;

use std::io::Read;
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use common::{Client, LONG, echo, host};
use wasihost::TcpConnect;
use wasihost::proto::{Code, MAX_DATA, Message, WINDOW};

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

// Part of `tcp.relay`, which stays open: there is no half-close.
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
