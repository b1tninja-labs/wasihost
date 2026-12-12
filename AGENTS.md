# Instructions for coding agents

`wasihost` is a Rust workspace (edition 2024, MSRV 1.85): a loopback host that grants capabilities to a WebAssembly app
in a browser over one WebSocket, and the client side of it. `PLAN.md` is the design, `ROADMAP.md` the obligation matrix
and the open owner decisions, `docs/sources.md` the sources. This file takes precedence over `D:\code\AGENTS.md` for work
in this project. Read `docs/layout.md` before adding modules.

**The implementation is in**, moved here from `rdpkit` on 2026-12-06 (`PLAN.md`); do not start a second one.
`rdpkit`'s `tools/rdpweb` builds against these crates by path, so check it when a public API or the protocol changes. Of
the preview1 front end (`docs/rebinding.md`) only the smallest proof exists, built at the owner's request: build nothing
beyond it before the owner accepts it (`ROADMAP.md`, D9).

## Commands

Run these from this directory; all must pass before a change is done.

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    cargo doc --no-deps          # with RUSTDOCFLAGS=-D warnings
    cargo build -p wasihost-proto -p wasihost-client --target wasm32-unknown-unknown

On a memory-tight machine add `-j1` and set `RUSTC_WRAPPER` empty.

## Invariants

1. **Deny by default.** A capability is offered only when the person running the host granted it. The page can ask; it can
   never widen a grant, add a target or name a path outside one.
2. **The page is untrusted input.** So is every non-browser client, which can send any `Origin` (RFC 6455 section 10.1).
3. **Loopback only.** The host never listens on another address.
4. **No secret in a log, an error message or `Debug` output:** the run token, credentials and relayed payload.
5. **The matrix and the code agree.** `ROADMAP.md` rows are `Status | Obligation | Anchor | Test`. A row is `[ok]` only
   when the named test exists and would fail if the behaviour regressed. Open rows have `#[ignore]` stubs; fill them in,
   never delete them. `crates/wasihost-proto/tests/roadmap_rows.rs` checks this.
6. **No section number or normative wording from memory.** RFCs through the `rfc_*` tools of `primarysource`; browser
   and W3C pages are read and recorded in `docs/sources.md` with the date. What was not read is marked unverified.
7. **No third-party dependency** (portfolio rule). Sibling first-party crates only, with the reason in the commit message.
8. **`unsafe` is forbidden** by the lint table. A wasm FFI module that truly needs it is an owner decision
   (`ROADMAP.md`, D5), not a lint edit.
9. Third-party implementations are not wrapped and not copied from; `microsoft/vscode-wasm` and others were read,
   documentation and source, only to understand them.

## Rules

- Never run `cargo fmt` or `cargo clippy --fix` outside this directory.
- Do not raise `rust-version` without updating `clippy.toml`, `docs/msrv.md` and CI together.
- Write scratch output outside the repository; never `git add -A`.
- A test that cannot fail is not a test: break the code once, watch it fail, revert.
- Commit messages carry no AI attribution trailer.
