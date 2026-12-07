# Research notes

2026-12-06. Sources and their labels are in [sources.md](sources.md); most web facts are **web-read summaries**.

## WebSocket

- Server handshake (RFC 6455 4.2): a `GET` with `Host`, `Upgrade`, `Connection`, `Sec-WebSocket-Key` and version 13; the
  reply carries `Sec-WebSocket-Accept` (base64 of SHA-1 of the key and a fixed string). A bad handshake gets an HTTP
  error; an unacceptable origin should get 403 (10.2).
- Client frames are masked (5.2, 5.3). Reserved bits and unknown opcodes fail the connection. Control frames are at most
  125 octets, unfragmented, and may arrive inside a fragmented message (5.4, 5.5). Frame and message sizes need limits
  (10.4).
- The protocol prescribes no client authentication (10.5).
- Subprotocol names can carry the version of what runs on top (1.9).
- WebSocket over HTTP/2 (RFC 8441) and HTTP/3 (RFC 9220) exist. A loopback HTTP/1.1 host needs neither.
- The browser API takes only a URL and subprotocols: a page **cannot set headers**, so a token travels in the URL, in
  the subprotocol list or in the first message. Cookies are sent along, so the host must not treat a cookie as proof.
  There is no push-back on `send` beyond polling `bufferedAmount`, so flow control belongs in the bridge protocol.

## A loopback host in a browser's world

- **Any page can try.** `Origin` is the browser's statement of who is asking; the host checks it against an allowlist.
  A non-browser client can send anything (RFC 6455 10.1), and a context may send `null` (RFC 6454 7.3), which must never
  be allowlisted. So `Origin` is not enough: require a per-run random token as well.
- **DNS rebinding**: a name the attacker controls is re-pointed at 127.0.0.1. The request still carries the attacker's
  name in `Host`, so the host accepts only its own literal authorities.
- **Mixed content**: loopback addresses are potentially trustworthy (Secure Contexts), and Chrome's guidance says
  `ws://` to a loopback literal or `localhost` from an `https` page is not blocked as mixed content. So Chrome needs no
  certificate for loopback. Other browsers: unverified.
- **Local Network Access**: Chrome gates requests from a less private address space to loopback behind a permission
  (`loopback-network`), available only to secure contexts; Chrome 147's release notes extend this to WebSockets. The
  older Private Network Access preflight design was put on hold. Consequences: an app served from a public `https` origin
  shows the user a prompt; one served over plain `http` from a public origin is refused; a page the host itself serves
  from loopback is not affected. The specification is a Community Group draft and still moving: **test in real browsers**
  (row `h.browser`).

## WebAssembly and WASI

- Core WebAssembly describes no I/O; the JS API gives a module what the embedder imports.
- WASI is a standard set of such imports. Per its roadmap, 0.2 dates from January 2024 and 0.3.0 shipped 2026-06-11; no
  1.0 date. `wasi:sockets` and `wasi:filesystem` are at phase 3; USB, I2C, GPIO and SPI proposals are earlier; the
  proposal list names no clipboard, printing, smart card or audio proposal.
- `wasi:sockets` is capability-based and deny-by-default, and leaves how access is granted to the runtime.
- The component model and WIT describe typed interfaces between components. The pages read do not say browsers run
  components; vscode-wasm ships its own canonical ABI implementation and a WIT-to-TypeScript generator.

## How vscode-wasm structures its host

- VS Code runs extensions in an **extension host** (local Node, web, or remote) apart from the UI, loading them lazily by
  declared activation events.
- `ms-vscode.wasm-wasi-core` is itself an extension that other extensions depend on to create WASI processes. The wasm
  runs in a worker; WASI calls are synchronous and VS Code's APIs are not, so the worker writes into a
  `SharedArrayBuffer` and blocks on `Atomics.wait` while the extension host performs the call and wakes it. In a browser
  that needs cross-origin isolation.
- Files map onto the VS Code workspace file system and stdio onto a terminal; the guest sees what the host mapped.
- The published extension implements WASI preview 1; the repository also has preview2 and component-model packages.

The rebinding technique itself is studied in [rebinding.md](rebinding.md).

What carries over: a versioned host API that apps depend on, and a guest that sees only what the host mapped. What does
not: that host is JavaScript inside the editor, with the editor's APIs; it does not give a page in an ordinary browser
anything the browser lacks. `wasihost`'s host is a separate native process. No code is copied.

## What already exists

| Thing | What it does | When to use it instead |
|---|---|---|
| websockify | WebSocket-to-TCP proxy, with TLS, authentication plugins and token plugins that select targets | you need only a TCP relay and may run Python: **it does the first capability today** |
| chisel | TCP and UDP tunnel over HTTP secured with SSH; no browser client mentioned | tunnelling between native programs |
| Direct Sockets | TCP and UDP from the page, in isolated contexts only; draft | the app can ship as an Isolated Web App on Chromium |
| Native messaging | a browser extension talks to a registered native program over stdio | you already ship an extension |
| WASI sockets and files | standard imports for a wasm runtime | the app can run outside the browser |
| `rdpkit` `rdpconnect --view` | native RDP client with the browser as screen | the page need not run the protocol |

## What is different here, honestly

Not much is new. The relay is what websockify does. The intended differences: several capabilities behind one connection
and one grant model; deny by default with an exact target allowlist; `Host`, `Origin` and token checks built in; a Rust
client the wasm app links in; and no third-party dependency, which is the portfolio's rule more than a user benefit.
**None of it is built.** If only TCP ever ships, this is a smaller, stricter websockify.
