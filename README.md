# wasihost

A bolt-on "extension host" for WebAssembly apps in a browser: a native process on loopback offers **named, versioned,
explicitly granted capabilities** to a page over one WebSocket, plus the small client side the app links in. First
consumer: the WebAssembly RDP client of [`rdpkit`](https://github.com/b1tninja-labs/rdpkit), which needs a TCP
connection a page cannot open. Planned first capabilities: `tcp.connect` to allowlisted targets and, perhaps, a
read-only directory. UDP, files, clipboard, printer, smart card and audio are later.

**Status: first implementation, moved in from `rdpkit` on 2026-12-06.** `tcp.connect` and a read-only `fs.read` work,
with their tests; [ROADMAP.md](ROADMAP.md) says what is shown and what is open. `publish = false`; local repository,
no remote.

| Crate | What it holds |
|---|---|
| `crates/wasihost-proto` | the protocol, `no_std` + `alloc`, no I/O ([docs/protocol.md](docs/protocol.md)) |
| `crates/wasihost` | the loopback host, `std`: HTTP, WebSocket, static files, the `Capability` trait, the capabilities, the page glue `js/wasihost.js` |
| `crates/wasihost-client` | the client state machine the app bolts on, `no_std` + `alloc` |

## Using it

Host side (the token must come from a secure generator; `std` has none, so the caller supplies it):

```rust
use wasihost::{FsRead, Host, TcpConnect};

let running = Host::new(token) // [u8; 16], fresh each run
    .static_dir("web") // index.html, your script, your .wasm
    .capability(TcpConnect::new(vec!["127.0.0.1:3389".into()]))
    .capability(FsRead::new("docs", "C:/some/dir")?)
    .start(0)?; // always 127.0.0.1
println!("{}", running.url());
running.wait();
```

Module side: depend on `wasihost-client`, drive its `Client`, and export the `wh_*` functions that `wasihost.js`
documents. Page side:

```html
<script src="wasihost.js"></script>
```

```js
const bridge = await wasihost.start({ wasm: "app.wasm" });
bridge.call((exports, stage, out) => { /* your exports */ });
```

The host's Content-Security-Policy allows no inline script or style and nothing from another origin.

## What it guards against, and what it does not

Guarded: other web sites (token, `Host` and `Origin` checks, loopback bind, frame ancestors), a hostile or broken
client (bounded heads, frames, messages, channels, connections and windows), and escapes from a shared directory.
**Not** guarded: another process or account on the same machine that learns the URL (it then has what was granted), and
a local process that rearranges a shared directory while it is being read. There is no TLS between browser and host;
the octets do not leave the machine. An application that needs secrecy from the host must encrypt inside the module.

Tried in one Chromium-based browser pane, before the move and rename; no other browser, and no browser since.

**Proposed, not accepted:** also run an unmodified `wasm32-wasip1` program by supplying its system imports from the
page ([docs/rebinding.md](docs/rebinding.md)).

Read [PLAN.md](PLAN.md), [ROADMAP.md](ROADMAP.md), [docs/research.md](docs/research.md) (what already exists, and when
to use that instead) and [docs/sources.md](docs/sources.md).

## Develop

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    cargo doc --no-deps
    cargo build -p wasihost-proto -p wasihost-client --target wasm32-unknown-unknown

Minimum supported Rust version: 1.85 (`docs/msrv.md`). Licence: Apache-2.0. Contributing: `CONTRIBUTING.md`.
