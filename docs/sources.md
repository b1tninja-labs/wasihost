# Sources

Read 2026-12-06. No specification text is held in this repository. Labels:

- **primarysource**: read as document text through the `rfc_*` tools.
- **web-read**: fetched with a tool that converts the page and answers a question about it with a small model. It is
  **a summary, not the raw text**: re-read the page before a row depends on exact wording.
- **unverified**: not read.

## Protocols

RFCs: [rfc-map.md](rfc-map.md) (primarysource).

The implementation was written in `rdpkit` on 2026-12-06 from these, read there through `rfc_read` and recorded in that
repository's `docs/sources.md`; **not re-read when it was moved here**: RFC 6455 1.3, 4.2 (the `Sec-WebSocket-Accept`
example is a test vector), 5.1 to 5.5 and 7.4.1; RFC 3174 4, 5 and 6.1 (SHA-1) and RFC 4648 4 (base64), both only for
that header. The RFC errata tool failed that day, so the one verified erratum `rfc_read` reports on RFC 6455 1.3 was not
read.

For the close frame and the closing of the connection, read with `rfc_read` on 2026-12-25: RFC 6455 5.5.1, 7.1.1, 7.4.1,
7.4.2 and 8.1. The IANA WebSocket close code registry is not imported there and was not read: 1012 to 1014 are accepted
as part of the 1000 to 2999 range that 7.4.2 reserves for the protocol and its extensions.

| Source | Label | Used for |
|---|---|---|
| <https://websockets.spec.whatwg.org/> | web-read | what a page can set in the handshake; credentials mode; `bufferedAmount` |

RFC 6455 10.7 (invalid data) was read with `rfc_read` on 2026-12-12 for the `h.hostile` row.

For the error replies to a request head, read with `rfc_read` on 2026-12-12: RFC 6455 4.2.1 and 10.4, RFC 9110 15.5.1
(400) and 15.5.9 (408), and RFC 6585 5 (431).

## Browser security

| Source | Label | Used for |
|---|---|---|
| <https://wicg.github.io/local-network-access/> (Draft Community Group Report, dated 2026-08-07) | web-read | address spaces, permissions, WebSockets |
| <https://developer.chrome.com/blog/local-network-access> | web-read | the first rollout (Chrome 138, 142); Private Network Access put on hold |
| <https://developer.chrome.com/release-notes/147> | web-read | the restrictions extended to WebSockets |
| <https://groups.google.com/a/chromium.org/g/Blink-dev/c/O6GMKt44Ups> | web-read | the intent to ship, enterprise policies |
| <https://developer.chrome.com/docs/modern-web-guidance/guides/security/local-network-access> | web-read | mixed-content exemption for loopback `ws://`; loopback pages |
| <https://www.w3.org/TR/secure-contexts/> | web-read | loopback is potentially trustworthy |
| <https://www.w3.org/TR/mixed-content/> | web-read | what is blockable |
| <https://blog.github.com/security/application-security/dns-rebinding-attacks-explained-the-lookup-is-coming-from-inside-the-house/> | web-read, secondary | DNS rebinding and `Host` validation |

Unverified: Firefox and Safari behaviour for loopback WebSockets and Local Network Access; Content Security Policy
`connect-src` interplay.

## WebAssembly and WASI

| Source | Label | Used for |
|---|---|---|
| <https://webassembly.github.io/spec/js-api/> (Editor's Draft 2026-12-03; first 100,000 of 202,120 characters) | web-read | imports are the way out |
| <https://webassembly.github.io/spec/web-api/> | web-read | streaming compile needs `application/wasm` |
| <https://wasi.dev/roadmap> | web-read | WASI 0.2 and 0.3 |
| <https://github.com/WebAssembly/WASI/blob/main/docs/Proposals.md> | web-read | proposal phases |
| <https://raw.githubusercontent.com/WebAssembly/WASI/main/proposals/sockets/README.md> | web-read | `wasi:sockets` and its permission model |
| <https://component-model.bytecodealliance.org/design/why-component-model.html> | web-read | component model, WIT |

Unverified: the WIT definitions of any interface; whether any browser runs components natively.

## Prior art (the first pass: documentation only)

| Source | Label |
|---|---|
| <https://github.com/microsoft/vscode-wasm> (top-level listing; READMEs of `wasm-wasi-core`, `sync-api-common`, `wasm-component-model`) | web-read |
| <https://code.visualstudio.com/blogs/2023/06/05/vscode-wasm-wasi> | web-read |
| <https://code.visualstudio.com/blogs/2024/05/08/wasm> | web-read |
| <https://code.visualstudio.com/api/advanced-topics/extension-host> | web-read |
| <https://github.com/novnc/websockify> (README) | web-read |
| <https://github.com/jpillora/chisel> (README) | web-read |
| <https://wicg.github.io/direct-sockets/> | web-read |
| <https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging> | web-read |
| first-party: `rdpkit` `tools/rdpconnect/src/view/http.rs` (loopback viewer with a run token and `Host` and `Origin` checks) | search of its doc comments only |

## Rebinding

[rebinding.md](rebinding.md) lists its own sources with commits; several third-party source files were read there as raw
text, to understand them, and nothing was copied.

## The preview1 shim

`crates/wasihost/js/preview1.js` was written from these, read 2026-12-06 as raw text from
<https://github.com/WebAssembly/WASI> at commit `fae981bae14809d91f9bc2d63852d461f331d161` (branch `wasi-0.1`):

| File | Used for |
|---|---|
| `preview1/witx/wasi_snapshot_preview1.witx` | the functions and their parameters and results |
| `preview1/witx/typenames.witx` (comment lines skipped) | `errno`, `rights`, `oflags`, `filetype`, `clockid`, `preopentype` values, by position |
| `preview1/docs.md` (the size and offset lines of `fdstat`, `filestat`, `prestat`, `prestat_dir`, `iovec`, `errno`) | memory layouts |
| `tools/witx/src/abi.rs` (`Abi::validate` and the start of `wasm_signature`) | how a signature becomes core wasm values |

Not read there: the rest of the lowering (that a string or list is a pointer and a length, and that results after the
errno are written through trailing pointers, was checked only by running the program). The JavaScript Promise
Integration API names are from the pages listed in [rebinding.md](rebinding.md), and were run, not re-read.

## Names

crates.io API on 2026-12-06: `wasihost`, `wasihost-proto` and `wasihost-client` answered 404. PyPI and npm answered 404
for `wasihost`. Trademarks, including any in "WASI", not checked.
