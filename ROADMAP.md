# wasihost roadmap: the obligation matrix and the open decisions

Written 2026-12-06. Rows are `Status | Obligation | Anchor | Test`, the grammar `projecthub sync` reads for Rust
projects; the row id leads the Obligation cell and the milestone closes it. `PLAN.md` holds scope and ladder,
`docs/sources.md` the sources.

- `[open]` not built; the named test is an `#[ignore]` stub, never deleted, moved to the owning module's tests when the
  row is built.
- `[ok]` the named test exists, passes, and was shown to fail when the behaviour was broken once.

The implementation was moved in on 2026-12-06 (`PLAN.md`). A row marked **Code differs** is `[ok]` for what its test
shows; the difference from the obligation's wording is stated and not settled.

## Obligations

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `plan.matrix`: every row names a test that exists, open rows are `#[ignore]` stubs, done rows are not, and no stub lacks a row (M0) | `AGENTS.md` invariant 5 | `crates/wasihost-client/tests/roadmap_rows.rs::roadmap_rows_match_the_tests` |
| [ok] | `ws.handshake`: the host completes the opening handshake only for a well-formed request and answers anything else with an HTTP error and no upgrade (M1) | RFC 6455 4.2.1, 4.2.2 | `crates/wasihost/tests/ws.rs::ws_handshake` |
| [ok] | `ws.frames`: frame decode and encode; an unmasked client frame, a reserved bit, an unknown opcode, a non-minimal length or a long or fragmented control frame ends the connection (M1) | RFC 6455 5.2 to 5.5; 5.1 | `crates/wasihost/tests/ws.rs::ws_frames` |
| [ok] | `ws.control`: fragmentation with interleaved control frames, ping answered, close answered and the TCP connection closed (M1) | RFC 6455 5.4, 5.5; 7.4.1; 7 otherwise not read | `crates/wasihost/tests/ws.rs::ws_control` |
| [ok] | `ws.limits`: frame, message, request-head and handshake-time limits, enforced before allocation (M1) | RFC 6455 10.4 | `crates/wasihost/tests/ws.rs::ws_limits` |
| [ok] | `adm.loopback`: the host listens only on a loopback address and refuses to be configured otherwise. `Host::start` takes a port and no address (M2) | `AGENTS.md` invariant 3 | `crates/wasihost/tests/admission.rs::adm_loopback` |
| [ok] | `adm.host`: a request whose `Host` is not one of the host's own literal authorities is refused before anything else (DNS rebinding) (M2) | `docs/research.md`; RFC 6455 4.2.1 | `crates/wasihost/tests/admission.rs::adm_host` |
| [ok] | `adm.origin`: an upgrade whose `Origin` is absent, `null`, repeated or not on the allowlist gets 403. **Code differs:** the allowlist is fixed to the host's own origin; no other origin can be allowed (`PLAN.md`) (M2) | RFC 6455 4.2.2, 10.2; RFC 6454 7.3 | `crates/wasihost/tests/admission.rs::adm_origin` |
| [open] | `adm.token`: a fresh random per-run token is required before any capability message is acted on, compared in constant time and never logged; where it travels is decision D3. **Open:** the code requires the token and keeps it out of `Debug` and logs (`admission.rs`, not named by this row), but no test would notice a comparison that is not constant-time, and freshness is the caller's: `Host::new` takes the 16 octets (M2) | RFC 6455 10.1, 10.5 | `crates/wasihost/tests/roadmap_stubs.rs::adm_token` |
| [ok] | `adm.starve`: connections that have not shown the run token cannot take the places of those that have, however many are held open; they are bounded on their own and a newer one ends the oldest. Not covered: a process that keeps connecting can still end a connection whose request is late, or keep it from being accepted (`PLAN.md`, "Threats") (M2) | `PLAN.md` "Threats" | `crates/wasihost/tests/admission.rs::adm_starve` |
| [ok] | `cap.negotiate`: capabilities have a name and a version; the client asks, the host answers with the granted set; an unknown name or version is refused without ending other grants. **Code differs:** the client does not name what it wants; its hello is answered with everything granted, and refusal comes when it opens a channel (M3) | `PLAN.md` "Shape"; RFC 6455 1.9 | `crates/wasihost/tests/capabilities.rs::cap_negotiate` |
| [ok] | `cap.deny`: with no grant configured nothing is offered, and a message for an ungranted capability does nothing but report refusal (M3) | `AGENTS.md` invariant 1 | `crates/wasihost/tests/capabilities.rs::cap_deny` |
| [ok] | `cap.codec`: protocol messages round-trip, and truncated or hostile input is an error, never a panic or an unbounded allocation. **Code differs:** a message has no length of its own, so a cut inside a trailing payload is a shorter message, not an error; the WebSocket message is the boundary (M3) | `docs/layout.md` | `crates/wasihost-client/tests/codec.rs::cap_codec` |
| [ok] | `cap.streams`: several streams share the connection, each with credit-based flow control; a slow reader bounds the host's buffering and does not stall the others. Stream data only: responses to requests have no credit (`DESIGN.md`, "Not done") (M3) | `docs/research.md` "WebSocket" | `crates/wasihost/tests/capabilities.rs::cap_streams` |
| [ok] | `cap.teardown`: closing the WebSocket releases every socket and handle the session opened (M3) | `PLAN.md` "Threats" | `crates/wasihost/tests/capabilities.rs::cap_teardown` |
| [ok] | `tcp.allow`: `tcp.connect` reaches only exact allowlisted host and port pairs; anything else is refused without a lookup or a connection attempt. That no lookup happens is from reading `TcpConnect::open`; the test sees connections only (M4) | `AGENTS.md` invariant 1 | `crates/wasihost/tests/tcp.rs::tcp_allow` |
| [ok] | `tcp.resolve`: for an allowlisted name the host resolves and connects to what it resolved; the page cannot supply the address (M4) | `PLAN.md` "Threats" | `crates/wasihost/tests/tcp.rs::tcp_resolve` |
| [ok] | `tcp.relay`: bytes pass both ways in order and unchanged, with half-close and errors reported per stream; payload is never logged. That nothing logs payload is from reading the code, which logs nothing; the test sees only that a message's `Debug` output holds lengths (M4) | `AGENTS.md` invariant 4 | `crates/wasihost/tests/tcp.rs::tcp_relay` |
| [ok] | `cli.client`: a sans-I/O client state machine that builds for `wasm32-unknown-unknown`, drives negotiation and streams, and runs against the real host in a test. The wasm32 build is a command and a CI job, not part of the test (M5) | `docs/layout.md` | `crates/wasihost-client/tests/client.rs::cli_client` |
| [open] | `cli.consumer`: `rdpkit`'s wasm client completes an RDP connection sequence through the bridge, with nothing about RDP added here. **Open here:** `rdpkit`'s `tools/rdpweb/host/tests/e2e.rs` runs its client's logic natively through this host, but this matrix can only name tests in this repository (M5) | `PLAN.md` "The problem" | `crates/wasihost-client/tests/roadmap_stubs.rs::cli_consumer` |
| [ok] | `fs.confine`: a granted directory is read-only; no path, link or platform spelling reaches outside it. Not guarded: a hard link placed inside the share, and a local process that swaps a directory for a link between check and use. D4 is still open (M6, subject to decision D4) | `PLAN.md` "Threats" | `crates/wasihost/tests/fs.rs::fs_confine` |
| [ok] | `h.hostile`: truncation, mutation and flood tests over handshake, frames and protocol. Inputs come from a fixed seed, so it is a regression check and not a search; a panic on any thread fails it (M7) | RFC 6455 10.4, 10.7 | `crates/wasihost/tests/hostile.rs::h_hostile` |
| [open] | `h.browser`: a recorded run in real browsers from a loopback page and from a public `https` page (permission prompt, mixed content, refusal of a foreign origin), with versions and dates. **Open:** one Chromium-based pane on loopback only (`rdpkit` `tools/rdpweb`); a public page cannot be tried while only the host's own origin is allowed (M7) | `docs/research.md` "A loopback host" | `crates/wasihost/tests/roadmap_stubs.rs::h_browser` |
| [open] | `p1.imports`: **proposal.** the shim supplies exactly the preview1 imports a module declares, one it does not serve returns an error without a host message, and any other import module refuses instantiation. **Open:** `crates/wasihost/js/preview1.js`; `cargo test` cannot run JavaScript, so only the manual `examples/p1_demo/check.mjs` shows it. One not served answers `nosys`, or `rofs` if it would change the directory (M8) | `docs/rebinding.md` "The smallest proof" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_imports` |
| [open] | `p1.memory`: **proposal.** every guest pointer, length and iovec is bounds-checked, a bad one yields an errno, and no guest address reaches the kernel or the host. **Open:** `crates/wasihost/js/preview1.js`; `cargo test` cannot run JavaScript, so only the manual `examples/p1_demo/check.mjs` shows it, for bad pointers to the calls that do not wait. The descriptor table is JavaScript, not a Rust kernel (D5) (M8) | `docs/rebinding.md` "Recommendation" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_memory` |
| [open] | `p1.fd`: **proposal.** standard streams, one preopen per granted directory, no write rights on it, unknown descriptors and write or create attempts fail with an errno. **Open:** `crates/wasihost/js/preview1.js`; `cargo test` cannot run JavaScript, so only the manual `examples/p1_demo/check.mjs` shows it. **Code differs:** the preopened directory names `fd_write` among the rights it passes on, so that an open for writing arrives as one and is refused `rofs` (M8) | `wasi-0.1` `application-abi.md`; `docs/rebinding.md` | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_fd` |
| [open] | `p1.errno`: **proposal.** each protocol refusal maps to one fixed errno, and no host path or message text reaches the guest. **Open:** `crates/wasihost/js/preview1.js`; `cargo test` cannot run JavaScript, so only the manual `examples/p1_demo/check.mjs` shows it for `noent`, `inval`, `acces` and `rofs`; the table is `ERRNO_OF_CODE` (M8) | `wasi-0.1` `preview1/witx` | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_errno` |
| [open] | `p1.local`: **proposal.** arguments, environment, clocks, random, standard streams and exit are answered in the page; the environment is only what the embedding page passed. **Open:** `crates/wasihost/js/preview1.js`; `cargo test` cannot run JavaScript, so only the manual `examples/p1_demo/check.mjs` shows it, for arguments, standard output, an environment that holds what was passed and is empty when nothing was, `random_get` and a nonzero exit; the wall clock is printed and not asserted, and the monotonic clock, standard error and standard input are not asserted (M8) | `docs/rebinding.md` "Recommendation" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_local` |
| [ok] | `fs.stat`: `fs.read` reports the kind and size of one path, confined exactly as reading is. The limits of `fs.confine` apply; no times are reported (M8) | `docs/rebinding.md` "What it costs" | `crates/wasihost/tests/fs.rs::fs_stat` |
| [open] | `p1.proof`: **proposal.** an unmodified `std` program built for `wasm32-wasip1` reads a granted file through the real host; an outside path, `..` and a write fail, also when sent past the shim. **Open:** run by hand on 2026-12-06 in one Chromium-based pane (Chrome 156) and under Node 25.9.0, Windows; no test in this repository can run the module (M8) | `docs/rebinding.md` "The smallest proof" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_proof` |
| [open] | `p1.browser`: **proposal.** the proof run by hand in current Chrome, Firefox and Safari with JSPI, with versions and dates, and a clear refusal where JSPI is missing. **Open:** one Chromium-based pane only; no Firefox and no Safari. The refusal without JSPI was seen only under Node, with `WebAssembly.Suspending` removed, in the manual `examples/p1_demo/check.mjs`: `run` and the demo page both say so; no browser without JSPI was tried (M8) | `docs/rebinding.md` "Making a synchronous call wait" | `crates/wasihost-client/tests/roadmap_stubs.rs::p1_browser` |

The M8 rows began as a **proposal** (decision D9). On 2026-12-06 the `wasm32-wasip1` target was approved so that the
smallest proof could be built; that proof is what exists. Anything beyond it still waits for D9.

## Open owner decisions

- **D1, name: `wasihost`** (owner, 2026-12-06). The names of the three crates (`wasihost`, `wasihost-proto`,
  `wasihost-client`) answered 404 on crates.io, and `wasihost` also on npm and PyPI. **Trademarks, including any in
  "WASI", were not checked.** `publish = false` stays until the owner says to publish. The repository is public at
  `github.com/b1tninja-labs/wasihost`. Since then `wasihost-proto` has been folded
  into `wasihost-client` as its `proto` module, so there are two of these crates.
- **D2, licence.** Apache-2.0, as the sibling Rust projects. Confirm.
- **D3, where the run token travels:** URL (simple; ends up in history), subprotocol list (echoed in the handshake), or
  first message (admission completes after the upgrade). The code that was moved in uses the URL: the token is the
  first path segment of the page and of the WebSocket. Not confirmed by the owner.
- **D4, scope of the first release:** `tcp.connect` only, or also the read-only directory. Both are in the
  code.
- **D5, `unsafe` for wasm FFI:** whether the client needs any. `forbid` cannot be lifted for one module, so a yes means
  changing that crate's lint level. So far none: the client has no
  exports of its own, and the consuming app writes the `wh_*` functions.
- **D6, sibling dependencies:** use `httpkit` and `tlskit` for the request head and SHA-1, or stay self-contained.
  The code is self-contained.
- **D7, sessions:** one page at a time, or several, each with its own grants; and whether non-browser clients are served.
  Today: up to 32 admitted connections, every one with the same grants, and any client with the token that sends the right
  `Host` and `Origin` is served.
- **D8, who serves the app page:** whether the host also serves static files (which avoids the Local Network Access
  prompt) or only the WebSocket. Today it serves
  both.
- **D9, the preview1 front end** (`docs/rebinding.md`): accept it as M8, after the protocol design; or drop it. The
  smallest proof was asked for and built (2026-12-06); keeping and widening it is not decided.
- **D10, how the shim waits:** JSPI only (proposed; browser floor, no isolation headers), or also a worker with
  `Atomics.wait` (older browsers, a killable guest; needs COOP and COEP). The proof uses JSPI only.
- **D11, sockets for preview1 programs:** none (proposed for M8), a granted target shown as a file, a preopened
  descriptor, or wait for components. Preview1 itself has no `connect`. The proof has none.
- **D12, tools for M8:** install the `wasm32-wasip1` target, and whether tests may require Node. The target was approved
  and is installed. `cargo test` does not use Node, which is why the M8 rows written in JavaScript stay open; letting
  tests require it, or an `unsafe` exception (D5) so that the logic can be Rust, would close that.
