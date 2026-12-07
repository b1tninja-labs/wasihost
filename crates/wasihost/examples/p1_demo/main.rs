//! Runs a `wasm32-wasip1` command in a page, with one directory granted read-only as `/share`.
//!
//! ```text
//! cargo build -p wasihost-p1-guest --target wasm32-wasip1 --release
//! cargo run -p wasihost --example p1_demo -- <guest.wasm> <directory> [port]
//! ```
//!
//! Then open the printed address. The run token is 32 hexadecimal digits from `WASIHOST_TOKEN`, which must be fresh
//! secure random for each run; where the variable is not set, `/dev/urandom` is read.

use std::io::{self, Read};

use wasihost::{FsRead, Host};

fn token() -> io::Result<[u8; 16]> {
    let mut token = [0u8; 16];
    if let Ok(hex) = std::env::var("WASIHOST_TOKEN") {
        let bad = || io::Error::other("WASIHOST_TOKEN is not 32 hexadecimal digits");
        if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        for (i, octet) in token.iter_mut().enumerate() {
            *octet = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
        }
        return Ok(token);
    }
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut token))
        .map_err(|_| io::Error::other("set WASIHOST_TOKEN to 32 random hexadecimal digits"))?;
    Ok(token)
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(wasm), Some(share)) = (args.next(), args.next()) else {
        return Err(io::Error::other(
            "arguments: <guest.wasm> <directory> [port]",
        ));
    };
    let port = match args.next() {
        Some(p) => p.parse().map_err(io::Error::other)?,
        None => 0,
    };
    let js = "text/javascript; charset=utf-8";
    let running = Host::new(token()?)
        .file(
            "index.html",
            "text/html; charset=utf-8",
            include_bytes!("index.html").to_vec(),
        )
        .file("page.js", js, include_bytes!("page.js").to_vec())
        .file(
            "preview1.js",
            js,
            include_bytes!("../../js/preview1.js").to_vec(),
        )
        .file("guest.wasm", "application/wasm", std::fs::read(wasm)?)
        .capability(FsRead::new("share", share)?)
        .start(port)?;
    println!("{}", running.url());
    running.wait();
    Ok(())
}
