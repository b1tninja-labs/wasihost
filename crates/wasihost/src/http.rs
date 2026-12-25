//! Just enough HTTP/1.1: static files and the WebSocket opening handshake (RFC 6455 section 4.2).
//!
//! Refused before anything else happens:
//!
//! * a `Host` that is not `127.0.0.1:PORT` or `localhost:PORT` (a name that resolves to loopback: DNS rebinding);
//! * an `Origin` that is not `http://` followed by that `Host`, and a WebSocket request without one;
//! * a path that does not start with the run's token;
//! * any method but `GET`, a request body, a head over [`MAX_HEAD`] octets or one that takes over five seconds.
//!
//! Each is answered with an HTTP error and no upgrade. A head that is too long gets 431, one that takes too long 408,
//! one that is cut short or is not UTF-8 gets 400, and an admitted one for which there is no place 503. A connection that
//! is already broken is closed without a reply, and so is one that is not admitted when newer ones need its room
//! (`gate`).
//!
//! No request line, path or header is logged.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::server::{GLUE, Shared};
use crate::{safepath, session, sha1};

/// The most octets of request line and headers, the empty line that ends them included.
pub(crate) const MAX_HEAD: usize = 8 * 1024;
/// The largest static file served.
const MAX_FILE: u64 = 64 << 20;
pub(crate) const READ_BUDGET: Duration = Duration::from_secs(5);
/// How long, in all, unread input is taken after a reply.
pub(crate) const DRAIN_BUDGET: Duration = Duration::from_millis(200);

pub(crate) struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The value of a header that appears exactly once.
    fn header<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        let mut found = self.values(name);
        match (found.next(), found.next()) {
            (Some(v), None) => Some(v),
            _ => None,
        }
    }

    fn has<'a>(&'a self, name: &'a str) -> bool {
        self.values(name).next().is_some()
    }

    fn lists<'a>(&'a self, name: &'a str, token: &str) -> bool {
        self.values(name)
            .flat_map(|v| v.split(','))
            .any(|v| v.trim().eq_ignore_ascii_case(token))
    }
}

fn parse(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path, version) = (first.next()?, first.next()?, first.next()?);
    if first.next().is_some() || version != "HTTP/1.1" || !path.starts_with('/') {
        return None;
    }
    let mut headers = Vec::new();
    for line in lines.filter(|l| !l.is_empty()) {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.bytes().any(|b| !b.is_ascii_graphic()) {
            return None;
        }
        headers.push((name.into(), value.trim().into()));
    }
    Some(Request {
        method: method.into(),
        path: path.into(),
        headers,
    })
}

const BAD_REQUEST: &str = "400 Bad Request";
pub(crate) const TIMED_OUT: &str = "408 Request Timeout";
const HEAD_TOO_LARGE: &str = "431 Request Header Fields Too Large";
pub(crate) const UNAVAILABLE: &str = "503 Service Unavailable";

/// What has arrived of a request head.
pub(crate) enum Head {
    /// Not the end of it yet.
    Partial,
    /// The request and whatever followed it.
    Whole(Request, Vec<u8>),
    /// Refused with this status.
    Refused(&'static str),
    /// The connection is broken: there is no one to answer.
    Broken,
}

/// Takes into `buf` what a stream that does not block has for the head.
pub(crate) fn read_head(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Head {
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(end + 4);
            return match std::str::from_utf8(buf).ok().and_then(parse) {
                Some(request) => Head::Whole(request, rest),
                None => Head::Refused(BAD_REQUEST),
            };
        }
        // No read goes past the bound, so no head longer than it is ever complete.
        let room = chunk.len().min(MAX_HEAD - buf.len());
        if room == 0 {
            return Head::Refused(HEAD_TOO_LARGE);
        }
        match stream.read(&mut chunk[..room]) {
            Ok(0) => return Head::Refused(BAD_REQUEST),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Head::Partial,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Head::Broken,
        }
    }
}

/// Equality that does not stop at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

struct Reply {
    status: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
    extra: &'static str,
}

fn ok(content_type: &'static str, body: Vec<u8>) -> Reply {
    Reply {
        status: "200 OK",
        content_type,
        body,
        extra: "",
    }
}

fn refusal(status: &'static str) -> Reply {
    Reply {
        status,
        content_type: "text/plain; charset=utf-8",
        body: Vec::new(),
        extra: "",
    }
}

fn send(stream: &mut impl Write, port: u16, r: &Reply) -> io::Result<()> {
    // `wasm-unsafe-eval` is what lets a page compile WebAssembly; nothing inline and nothing from elsewhere runs.
    write!(
        stream,
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; \
         img-src 'self' data: blob:; connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port}; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n",
        r.status,
        r.content_type,
        r.body.len(),
        r.extra,
    )?;
    stream.write_all(&r.body)?;
    stream.flush()
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, e)| e) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn asset(shared: &Shared, name: &str) -> Reply {
    let name = if name.is_empty() { "index.html" } else { name };
    if name == "wasihost.js" {
        return ok(content_type(name), GLUE.as_bytes().to_vec());
    }
    if let Some(f) = shared.files.iter().find(|f| f.name == name) {
        return ok(f.content_type, f.body.clone());
    }
    let found = shared
        .static_dir
        .as_deref()
        .and_then(|root| safepath::resolve(root, name).ok())
        .filter(|p| p.is_file())
        .and_then(|p| read_capped(&p, MAX_FILE));
    match found {
        Some(body) => ok(content_type(name), body),
        None => refusal("404 Not Found"),
    }
}

/// The whole file, or nothing when it is longer than `most`: the bound holds on what is read, so a file that grows
/// while it is being read cannot pass it.
fn read_capped(path: &Path, most: u64) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    let file = File::open(path).ok()?;
    file.take(most + 1).read_to_end(&mut body).ok()?;
    (body.len() as u64 <= most).then_some(body)
}

enum Decision {
    Reply(Reply),
    Upgrade(String),
}

fn websocket(r: &Request) -> Decision {
    // A 16-octet value in base64 is 22 characters and two pad characters.
    let key = r.header("sec-websocket-key").filter(|k| {
        k.len() == 24
            && k.ends_with("==")
            && k.bytes()
                .take(22)
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    });
    let upgrade = r.lists("upgrade", "websocket") && r.lists("connection", "upgrade");
    let Some(key) = key.filter(|_| upgrade) else {
        return Decision::Reply(refusal("400 Bad Request"));
    };
    if r.header("sec-websocket-version") != Some("13") {
        return Decision::Reply(Reply {
            extra: "Sec-WebSocket-Version: 13\r\n",
            ..refusal("426 Upgrade Required")
        });
    }
    Decision::Upgrade(sha1::accept_value(key))
}

/// The octets of an empty reply that refuses.
pub(crate) fn refusal_octets(port: u16, status: &'static str) -> Vec<u8> {
    let mut octets = Vec::new();
    // Writing to a `Vec` does not fail.
    let _ = send(&mut octets, port, &refusal(status));
    octets
}

/// A request that showed the run's token to the right `Host`, from no foreign `Origin`.
pub(crate) struct Admitted {
    request: Request,
    same_origin: bool,
}

/// Who is served, decided from the head alone, or the status that refuses it.
pub(crate) fn admit(shared: &Shared, request: Request) -> Result<Admitted, &'static str> {
    let port = shared.port;
    let host = request.header("host").filter(|h| {
        h.eq_ignore_ascii_case(&std::format!("127.0.0.1:{port}"))
            || h.eq_ignore_ascii_case(&std::format!("localhost:{port}"))
    });
    let Some(host) = host else {
        return Err("403 Forbidden");
    };
    let same_origin = request
        .header("origin")
        .is_some_and(|o| o.eq_ignore_ascii_case(&std::format!("http://{host}")));
    if request.has("origin") && !same_origin {
        return Err("403 Forbidden");
    }
    let token = request.path[1..]
        .split_once('/')
        .is_some_and(|(t, _)| same(t.as_bytes(), shared.token.as_bytes()));
    if !token {
        return Err("404 Not Found");
    }
    Ok(Admitted {
        request,
        same_origin,
    })
}

fn decide(shared: &Shared, admitted: &Admitted) -> Decision {
    let r = &admitted.request;
    // After the slash, the token and the slash.
    let rest = &r.path[shared.token.len() + 2..];
    if r.method != "GET"
        || r.has("transfer-encoding")
        || (r.has("content-length") && r.header("content-length") != Some("0"))
    {
        return Decision::Reply(refusal(BAD_REQUEST));
    }
    if rest != "ws" {
        return Decision::Reply(asset(shared, rest));
    }
    if !admitted.same_origin {
        return Decision::Reply(refusal("403 Forbidden"));
    }
    websocket(r)
}

/// Sends a reply that ends the connection.
fn answer(stream: &mut TcpStream, port: u16, reply: &Reply) {
    let _ = send(stream, port, reply);
    drain(stream);
}

/// Ends the sending side and takes what still arrives, for a short while.
pub(crate) fn drain(stream: &mut TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    // So that unread input does not turn the close into a reset that loses the reply. The bound is on the whole, so
    // that a client that keeps sending does not keep the thread.
    let deadline = Instant::now() + DRAIN_BUDGET;
    let mut sink = [0u8; 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero()
            || stream.set_read_timeout(Some(left)).is_err()
            || !stream.read(&mut sink).is_ok_and(|n| n > 0)
        {
            break;
        }
    }
}

/// Answers an admitted request, and runs the session when it asked for one. The stream blocks.
pub(crate) fn serve(mut stream: TcpStream, shared: &Shared, admitted: &Admitted, early: &[u8]) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    match decide(shared, admitted) {
        Decision::Reply(reply) => answer(&mut stream, shared.port, &reply),
        Decision::Upgrade(accept) => {
            let sent = write!(
                stream,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            if sent.is_ok() && stream.set_read_timeout(None).is_ok() {
                session::run(stream, early, shared);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_static_file_is_read_no_further_than_the_bound() {
        let p = std::env::temp_dir().join(format!("wasihost-capped-{}", std::process::id()));
        std::fs::write(&p, b"12345").unwrap();
        let (within, over) = (read_capped(&p, 5), read_capped(&p, 4));
        std::fs::remove_file(&p).unwrap();
        assert_eq!(within.as_deref(), Some(&b"12345"[..]));
        assert_eq!(over, None);
    }
}
