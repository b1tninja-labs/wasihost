# wasihost roadmap: the obligation matrix and the open decisions

Written 2026-12-06. Rows are `Status | Obligation | Anchor | Test`, the grammar `projecthub sync` reads for Rust
projects; the row id leads the Obligation cell and the milestone closes it. `PLAN.md` holds scope and ladder,
`docs/sources.md` the sources.

- `[open]` not built; the named test is an `#[ignore]` stub, never deleted, moved to the owning module's tests when the
  row is built.
- `[ok]` the named test exists, passes, and was shown to fail when the behaviour was broken once.

Only the matrix check itself is `[ok]`. No behaviour of the bridge exists in this repository.

## Obligations

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `plan.matrix`: every row names a test that exists, open rows are `#[ignore]` stubs, done rows are not, and no stub lacks a row (M0) | `AGENTS.md` invariant 5 | `crates/wasihost-proto/tests/roadmap_rows.rs::roadmap_rows_match_the_tests` |
| [open] | `ws.handshake`: the host completes the opening handshake only for a well-formed request and answers anything else with an HTTP error and no upgrade (M1) | RFC 6455 4.2.1, 4.2.2 | `crates/wasihost/tests/roadmap_stubs.rs::ws_handshake` |
| [open] | `ws.frames`: frame decode and encode; an unmasked client frame, a reserved bit, an unknown opcode, a non-minimal length or a long or fragmented control frame ends the connection (M1) | RFC 6455 5.2 to 5.5; 5.1 (not read) | `crates/wasihost/tests/roadmap_stubs.rs::ws_frames` |
| [open] | `ws.control`: fragmentation with interleaved control frames, ping answered, close answered and the TCP connection closed (M1) | RFC 6455 5.4, 5.5; 7 (not read) | `crates/wasihost/tests/roadmap_stubs.rs::ws_control` |
| [open] | `ws.limits`: frame, message, request-head and handshake-time limits, enforced before allocation (M1) | RFC 6455 10.4 | `crates/wasihost/tests/roadmap_stubs.rs::ws_limits` |
| [open] | `adm.loopback`: the host listens only on a loopback address and refuses to be configured otherwise (M2) | `AGENTS.md` invariant 3 | `crates/wasihost/tests/roadmap_stubs.rs::adm_loopback` |
| [open] | `adm.host`: a request whose `Host` is not one of the host's own literal authorities is refused before anything else (DNS rebinding) (M2) | `docs/research.md`; RFC 6455 4.2.1 | `crates/wasihost/tests/roadmap_stubs.rs::adm_host` |
| [open] | `adm.origin`: an upgrade whose `Origin` is absent, `null`, repeated or not on the allowlist gets 403 (M2) | RFC 6455 4.2.2, 10.2; RFC 6454 7.3 | `crates/wasihost/tests/roadmap_stubs.rs::adm_origin` |
| [open] | `adm.token`: a fresh random per-run token is required before any capability message is acted on, compared in constant time and never logged; where it travels is decision D3 (M2) | RFC 6455 10.1, 10.5 | `crates/wasihost/tests/roadmap_stubs.rs::adm_token` |
| [open] | `cap.negotiate`: capabilities have a name and a version; the client asks, the host answers with the granted set; an unknown name or version is refused without ending other grants (M3) | `PLAN.md` "Shape"; RFC 6455 1.9 | `crates/wasihost-proto/tests/roadmap_stubs.rs::cap_negotiate` |
| [open] | `cap.deny`: with no grant configured nothing is offered, and a message for an ungranted capability does nothing but report refusal (M3) | `AGENTS.md` invariant 1 | `crates/wasihost/tests/roadmap_stubs.rs::cap_deny` |
| [open] | `cap.codec`: protocol messages round-trip, and truncated or hostile input is an error, never a panic or an unbounded allocation (M3) | `docs/layout.md` | `crates/wasihost-proto/tests/roadmap_stubs.rs::cap_codec` |
| [open] | `cap.streams`: several streams share the connection, each with credit-based flow control; a slow reader bounds the host's buffering and does not stall the others (M3) | `docs/research.md` "WebSocket" | `crates/wasihost/tests/roadmap_stubs.rs::cap_streams` |
| [open] | `cap.teardown`: closing the WebSocket releases every socket and handle the session opened (M3) | `PLAN.md` "Threats" | `crates/wasihost/tests/roadmap_stubs.rs::cap_teardown` |
| [open] | `tcp.allow`: `tcp.connect` reaches only exact allowlisted host and port pairs; anything else is refused without a lookup or a connection attempt (M4) | `AGENTS.md` invariant 1 | `crates/wasihost/tests/roadmap_stubs.rs::tcp_allow` |
| [open] | `tcp.resolve`: for an allowlisted name the host resolves and connects to what it resolved; the page cannot supply the address (M4) | `PLAN.md` "Threats" | `crates/wasihost/tests/roadmap_stubs.rs::tcp_resolve` |
| [open] | `tcp.relay`: bytes pass both ways in order and unchanged, with half-close and errors reported per stream; payload is never logged (M4) | `AGENTS.md` invariant 4 | `crates/wasihost/tests/roadmap_stubs.rs::tcp_relay` |
| [open] | `cli.client`: a sans-I/O client state machine that builds for `wasm32-unknown-unknown`, drives negotiation and streams, and runs against the real host in a test (M5) | `docs/layout.md` | `crates/wasihost-client/tests/roadmap_stubs.rs::cli_client` |
| [open] | `cli.consumer`: `rdpkit`'s wasm client completes an RDP connection sequence through the bridge, with nothing about RDP added here (M5) | `PLAN.md` "The problem" | `crates/wasihost-client/tests/roadmap_stubs.rs::cli_consumer` |
| [open] | `fs.confine`: a granted directory is read-only; no path, link or platform spelling reaches outside it (M6, subject to decision D4) | `PLAN.md` "Threats" | `crates/wasihost/tests/roadmap_stubs.rs::fs_confine` |
| [open] | `h.hostile`: truncation, mutation and flood tests over handshake, frames and protocol (M7) | RFC 6455 10.4; 10.7 (not read) | `crates/wasihost/tests/roadmap_stubs.rs::h_hostile` |
| [open] | `h.browser`: a recorded run in real browsers from a loopback page and from a public `https` page (permission prompt, mixed content, refusal of a foreign origin), with versions and dates (M7) | `docs/research.md` "A loopback host" | `crates/wasihost/tests/roadmap_stubs.rs::h_browser` |
| [open] | `p1.imports`: **proposal.** the shim supplies exactly the preview1 imports a module declares, one it does not serve returns an error without a host message, and any other import module refuses instantiation (M8) | `docs/rebinding.md` "The smallest proof" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_imports` |
| [open] | `p1.memory`: **proposal.** every guest pointer, length and iovec is bounds-checked, a bad one yields an errno, and no guest address reaches the kernel or the host (M8) | `docs/rebinding.md` "Recommendation" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_memory` |
| [open] | `p1.fd`: **proposal.** standard streams, one preopen per granted directory, no write rights on it, unknown descriptors and write or create attempts fail with an errno (M8) | `wasi-0.1` `application-abi.md`; `docs/rebinding.md` | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_fd` |
| [open] | `p1.errno`: **proposal.** each protocol refusal maps to one fixed errno, and no host path or message text reaches the guest (M8) | `wasi-0.1` `preview1/witx` | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_errno` |
| [open] | `p1.local`: **proposal.** arguments, environment, clocks, random, standard streams and exit are answered in the page; the environment is only what the embedding page passed (M8) | `docs/rebinding.md` "Recommendation" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_local` |
| [open] | `fs.stat`: **proposal.** `fs.read` reports the kind and size of one path, confined exactly as reading is (M8) | `docs/rebinding.md` "What it costs" | `crates/wasihost/tests/roadmap_stubs.rs::fs_stat` |
| [open] | `p1.proof`: **proposal.** an unmodified `std` program built for `wasm32-wasip1` reads a granted file through the real host; an outside path, `..` and a write fail, also when sent past the shim (M8) | `docs/rebinding.md` "The smallest proof" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_proof` |
| [open] | `p1.browser`: **proposal.** the proof run by hand in current Chrome, Firefox and Safari with JSPI, with versions and dates, and a clear refusal where JSPI is missing (M8) | `docs/rebinding.md` "Making a synchronous call wait" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_browser` |

The M8 rows are a **proposal** (decision D9). They record what done would mean; do not build them before D9 is accepted.

## Open owner decisions

- **D1, name: `wasihost`** (owner, 2026-12-06). The names of the three crates (`wasihost`, `wasihost-proto`,
  `wasihost-client`) answered 404 on crates.io, and `wasihost` also on npm and PyPI. **Trademarks, including any in
  "WASI", were not checked.** `publish = false` stays until the owner says to publish. No GitHub repository exists.
- **D2, licence.** Apache-2.0, as the sibling Rust projects. Confirm.
- **D3, where the run token travels:** URL (simple; ends up in history), subprotocol list (echoed in the handshake), or
  first message (admission completes after the upgrade). Settle with the implementation being moved in.
- **D4, scope of the first release:** `tcp.connect` only, or also the read-only directory.
- **D5, `unsafe` for wasm FFI:** whether the client needs any. `forbid` cannot be lifted for one module, so a yes means
  changing that crate's lint level.
- **D6, sibling dependencies:** use `httpkit` and `tlskit` for the request head and SHA-1, or stay self-contained.
- **D7, sessions:** one page at a time, or several, each with its own grants; and whether non-browser clients are served.
- **D8, who serves the app page:** whether the host also serves static files (which avoids the Local Network Access
  prompt) or only the WebSocket.
- **D9, the preview1 front end** (`docs/rebinding.md`): accept it as M8, after the protocol design; or drop it.
- **D10, how the shim waits:** JSPI only (proposed; browser floor, no isolation headers), or also a worker with
  `Atomics.wait` (older browsers, a killable guest; needs COOP and COEP).
- **D11, sockets for preview1 programs:** none (proposed for M8), a granted target shown as a file, a preopened
  descriptor, or wait for components. Preview1 itself has no `connect`.
- **D12, tools for M8:** install the `wasm32-wasip1` target, and whether tests may require Node.
