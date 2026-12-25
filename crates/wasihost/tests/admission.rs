//! Who is served: the address, `Host`, `Origin`, the run's token and the pages.

mod common;

use std::io::{ErrorKind, Read};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::time::Duration;

use common::{Client, Dir, LONG, host, http, upgrade_request};
use wasihost::proto::Code;
use wasihost::{Capability, Channel, Fault, MAX_CONNECTIONS, MAX_PENDING, Running, Sink, ws};

fn get(running: &Running, path: &str, host: &str, extra: &str) -> (u16, String) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n");
    http(running.addr(), &request)
}

#[test]
fn adm_loopback() {
    // `Host::start` takes a port and no address, so this is all there is to configure.
    let running = host().start(0).unwrap();
    assert_eq!(running.addr().ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
}

#[test]
fn adm_host() {
    let running = host().start(0).unwrap();
    let here = running.addr().to_string();
    let port = running.addr().port();
    let page = format!("/{}/wasihost.js", running.token());
    assert_eq!(get(&running, &page, &here, "").0, 200);
    assert_eq!(
        get(&running, &page, &format!("localhost:{port}"), "").0,
        200
    );
    for bad in [
        "evil.example",
        "127.0.0.1",
        "127.0.0.1:1",
        &format!("evil.example:{port}"),
    ] {
        assert_eq!(get(&running, &page, bad, "").0, 403, "{bad}");
        // Before the token is looked at: a wrong path gets the same answer.
        assert_eq!(get(&running, "/x", bad, "").0, 403, "{bad}");
    }
    let twice = format!("Host: {here}\r\n");
    assert_eq!(get(&running, &page, &here, &twice).0, 403);
    let none = format!("GET {page} HTTP/1.1\r\n\r\n");
    assert_eq!(http(running.addr(), &none).0, 403);
}

#[test]
fn adm_origin() {
    let running = host().start(0).unwrap();
    let addr = running.addr();
    let here = addr.to_string();
    let path = format!("/{}/ws", running.token());
    let origin = format!("http://{here}");
    let good = upgrade_request(&path, &here, Some(&origin));
    let repeated = good.replace(
        "Upgrade: websocket",
        &format!("Origin: {origin}\r\nUpgrade: websocket"),
    );
    for request in [
        upgrade_request(&path, &here, None),
        upgrade_request(&path, &here, Some("null")),
        upgrade_request(&path, &here, Some("http://localhost:1")),
        upgrade_request(&path, &here, Some("http://evil.example")),
        upgrade_request(&path, &here, Some(&format!("https://{here}"))),
        repeated,
    ] {
        assert_eq!(http(addr, &request).0, 403, "{request}");
    }
    // A page request needs no Origin, but a foreign one is refused there too.
    let page = format!("/{}/wasihost.js", running.token());
    let foreign = "Origin: http://evil.example\r\n";
    assert_eq!(get(&running, &page, &here, foreign).0, 403);
}

/// Whether the host ends a connection that has sent nothing within `wait`, which is under the time a head is given.
fn ended(mut stream: &TcpStream, wait: Duration) -> bool {
    stream.set_read_timeout(Some(wait)).unwrap();
    match stream.read(&mut [0u8]) {
        Ok(n) => n == 0,
        Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
    }
}

#[test]
fn adm_starve() {
    let running = host().start(0).unwrap();
    let here = running.addr().to_string();
    let silent = |_| TcpStream::connect(running.addr()).unwrap();
    // More connections than are served or held, none of which shows the token or anything else.
    let idle: Vec<TcpStream> = (0..MAX_CONNECTIONS + 8).map(silent).collect();
    let page = format!("/{}/wasihost.js", running.token());
    assert_eq!(get(&running, &page, &here, "").0, 200);
    let mut session = Client::greeted(&running);

    // What has not shown the token is bounded: of one more than that, the oldest is ended and the next is not.
    let newer: Vec<TcpStream> = (0..=MAX_PENDING).map(silent).collect();
    assert!(ended(&newer[0], Duration::from_secs(2)), "not bounded");
    assert!(!ended(&newer[1], Duration::from_millis(200)), "ended early");
    // And none of them touches what was admitted.
    session.send_raw(&ws::client_frame(true, ws::PING, [1, 2, 3, 4], b"p"));
    assert_eq!(session.frame(), Some((ws::PONG, b"p".to_vec())));
    drop(idle);
}

#[test]
fn admitted_connections_are_bounded() {
    let running = host().start(0).unwrap();
    let here = running.addr().to_string();
    let mut sessions: Vec<Client> = (0..MAX_CONNECTIONS)
        .map(|_| Client::connect(&running))
        .collect();
    let page = format!("/{}/wasihost.js", running.token());
    assert_eq!(get(&running, &page, &here, "").0, 503);
    // The place of one that ends comes back.
    sessions.pop();
    let start = std::time::Instant::now();
    while get(&running, &page, &here, "").0 != 200 {
        assert!(start.elapsed() < LONG, "the place did not come back");
        std::thread::sleep(Duration::from_millis(100));
    }
}

// Part of `adm.token`, which stays open: constant-time comparison and the caller's randomness have no test.
#[test]
fn the_token_is_required_and_not_in_debug_output() {
    let running = host().start(0).unwrap();
    let here = running.addr().to_string();
    let t = running.token().to_string();
    assert_eq!(t, "ab".repeat(16));
    let near = format!("/{}ac/", "ab".repeat(15));
    for path in ["/", "/index.html", &near, &format!("/{t}")] {
        assert_eq!(get(&running, path, &here, "").0, 404, "{path}");
    }
    let origin = format!("http://{here}");
    let wrong = upgrade_request("/x/ws", &here, Some(&origin));
    assert_eq!(http(running.addr(), &wrong).0, 404);
    assert!(!format!("{running:?} {:?}", host()).contains("abab"));
}

#[test]
fn the_page_is_served_with_its_policy_and_nothing_above_it() {
    let dir = Dir::new("static");
    std::fs::write(dir.0.join("index.html"), "<p>app</p>").unwrap();
    let running = host()
        .static_dir(&dir.0)
        .file("mem.wasm", "application/wasm", vec![0, 97])
        .start(0)
        .unwrap();
    let here = running.addr().to_string();
    let t = running.token().to_string();
    let (status, page) = get(&running, &format!("/{t}/"), &here, "");
    assert_eq!(status, 200);
    assert!(page.ends_with("<p>app</p>"));
    assert!(page.contains("script-src 'self' 'wasm-unsafe-eval'"));
    assert!(page.contains("frame-ancestors 'none'"));
    assert_eq!(get(&running, &format!("/{t}/mem.wasm"), &here, "").0, 200);
    let (status, glue) = get(&running, &format!("/{t}/wasihost.js"), &here, "");
    assert_eq!(status, 200);
    assert!(glue.contains("window.wasihost = {"));
    assert_eq!(get(&running, &format!("/{t}/../secret"), &here, "").0, 404);
}

/// A capability that only has grants to list.
struct Grants(Vec<String>);

impl Capability for Grants {
    fn name(&self) -> &'static str {
        "test.grants"
    }
    fn version(&self) -> u16 {
        1
    }
    fn grants(&self) -> Vec<String> {
        self.0.clone()
    }
    fn open(&self, _: &[u8], _: Sink) -> Result<Box<dyn Channel>, Fault> {
        Err(Fault::new(Code::Unsupported, "nothing to open"))
    }
}

#[test]
fn a_welcome_that_cannot_be_sent_fails_at_start() {
    // More grants than the count holds, and more octets than a message.
    for grants in [vec![String::new(); 256], vec!["a".repeat(40_000); 2]] {
        let refused = host().capability(Grants(grants)).start(0);
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::InvalidInput);
    }
    let running = host()
        .capability(Grants(vec![String::new(); 255]))
        .start(0)
        .unwrap();
    Client::greeted(&running);
}
