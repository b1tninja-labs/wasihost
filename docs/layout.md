# Crate layout

A Cargo workspace. The root `Cargo.toml` holds shared package metadata and the lint table; each member lives in
`crates/<name>/` and inherits both with `workspace = true`. The skeletons declare no dependency yet; `host` and `client`
gain `wasmbridge-proto` when they first use it.

| Crate | std | Will depend on | Holds |
|---|---|---|---|
| `wasmbridge-proto` | `no_std` + `alloc` | nothing | message types, encode and decode, capability names and versions, limits |
| `wasmbridge-host` | `std` | `wasmbridge-proto` | listener, HTTP upgrade, WebSocket server side, admission, grants, capability handlers, the host binary |
| `wasmbridge-client` | `no_std` + `alloc` | `wasmbridge-proto` | a sans-I/O client state machine; the page owns the WebSocket |

- Library code lives under `src/`; keep `lib.rs` to module declarations and re-exports.
- One capability, one module under `wasmbridge-host/src/cap/`. The core knows no consumer's protocol: nothing about RDP
  belongs here.
- The JavaScript glue between a page's `WebSocket` and the wasm client belongs beside `wasmbridge-client`; where exactly
  is open until the implementation is moved in.
- Integration tests live in `tests/` and use only the public API. `tests/roadmap_stubs.rs` holds the `#[ignore]` stubs
  of open rows; a stub moves to its module's test file when the row is built, and the row's Test cell moves with it.
- Lints are configured in the manifest, not with `#![...]` attributes scattered in files.
