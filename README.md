# wasihost

A bolt-on "extension host" for WebAssembly apps in a browser: a native process on loopback offers **named, versioned,
explicitly granted capabilities** to a page over one WebSocket, plus the small client side the app links in. First
consumer: the WebAssembly RDP client of [`rdpkit`](https://github.com/b1tninja-labs/rdpkit), which needs a TCP
connection a page cannot open. Planned first capabilities: `tcp.connect` to allowlisted targets and, perhaps, a
read-only directory. UDP, files, clipboard, printer, smart card and audio are later.

**Status: scaffold. Nothing is implemented.** The three crates are empty skeletons. An implementation is being written
elsewhere and will be moved in (`PLAN.md`). `publish = false`.

| Crate | What it will hold |
|---|---|
| `crates/wasihost-proto` | the protocol, `no_std` + `alloc`, no I/O |
| `crates/wasihost` | the loopback host, `std` |
| `crates/wasihost-client` | the client the app bolts on, `no_std` + `alloc` |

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
