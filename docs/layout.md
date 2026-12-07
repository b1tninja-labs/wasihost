# Crate layout

A Cargo workspace. The root `Cargo.toml` holds shared package metadata and the lint table; each member lives in
`crates/<name>/` and inherits both with `workspace = true`. The skeletons declare no dependency yet; `host` and `client`
gain `wasihost-proto` when they first use it.

| Crate | std | Will depend on | Holds |
|---|---|---|---|
| `wasihost-proto` | `no_std` + `alloc` | nothing | message types, encode and decode, capability names and versions, limits |
| `wasihost` | `std` | `wasihost-proto` | listener, HTTP upgrade, WebSocket server side, admission, grants, capability handlers, the host binary |
| `wasihost-client` | `no_std` + `alloc` | `wasihost-proto` | a sans-I/O client state machine; the page owns the WebSocket |

- Library code lives under `src/`; keep `lib.rs` to module declarations and re-exports.
- One capability, one module under `wasihost/src/cap/`. The core knows no consumer's protocol: nothing about RDP
  belongs here.
- The JavaScript glue between a page's `WebSocket` and the wasm client belongs beside `wasihost-client`; where exactly
  is open until the implementation is moved in.
- Proposed, not to be created before `ROADMAP.md` D9: a `preview1` module in `wasihost-client` (descriptor table,
  preopens, errno mapping) and its JavaScript import shim (`rebinding.md`).
- Integration tests live in `tests/` and use only the public API. `tests/roadmap_stubs.rs` holds the `#[ignore]` stubs
  of open rows; a stub moves to its module's test file when the row is built, and the row's Test cell moves with it.
- Lints are configured in the manifest, not with `#![...]` attributes scattered in files.
