# Crate layout

A Cargo workspace. The root `Cargo.toml` holds shared package metadata and the lint table; each member lives in
`crates/<name>/` and inherits both with `workspace = true`. `wasihost` and `wasihost-client` depend on `wasihost-proto`
and re-export it as `proto`; the client's tests also depend on the host.

| Crate | std | Depends on | Holds |
|---|---|---|---|
| `wasihost-proto` | `no_std` + `alloc` | nothing | message types, encode and decode, capability names and versions, limits |
| `wasihost` | `std` | `wasihost-proto` | listener, HTTP upgrade, WebSocket server side, admission, grants, capability handlers, the page glue; no binary yet |
| `wasihost-client` | `no_std` + `alloc` | `wasihost-proto` | a sans-I/O client state machine; the page owns the WebSocket |
| `wasihost-p1-guest` | `std` | nothing | the `wasm32-wasip1` program of the preview1 proof; it knows nothing of this project |

- Library code lives under `src/`; keep `lib.rs` to module declarations and re-exports.
- One capability, one module under `wasihost/src/cap/`. The core knows no consumer's protocol: nothing about RDP
  belongs here.
- The JavaScript glue between a page's `WebSocket` and the wasm client is `crates/wasihost/js/wasihost.js`: the host
  builds it in and serves it, so it sits in that crate and not beside `wasihost-client`.
- The preview1 import shim is `crates/wasihost/js/preview1.js`, and its host and page are the example
  `crates/wasihost/examples/p1_demo` (`rebinding.md`, "What was built"). A `preview1` module in `wasihost-client`, as
  proposed, does not exist.
- Integration tests live in `tests/` and use only the public API. A test that a matrix row names is a top-level function
  there. `tests/roadmap_stubs.rs` holds the `#[ignore]` stubs
  of open rows; a stub moves to its module's test file when the row is built, and the row's Test cell moves with it.
- Lints are configured in the manifest, not with `#![...]` attributes scattered in files.
