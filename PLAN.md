# wasihost plan

Written 2026-12-06. The name is the owner's (`ROADMAP.md`, D1). The owner asked for a generic bolt-on WASM bridge,
treated as an "extension host" (similar to vscode-wasm), and perhaps its own project so that other apps benefit.

## The problem

A WebAssembly module has no I/O of its own: it reaches the outside through functions its embedder imports, and in a
browser that embedder is the page. An ordinary page cannot open a raw TCP connection (`docs/research.md` names the
exceptions). So an app such as a wasm RDP client needs a native helper, and each app tends to grow its own.

## Shape

    page (an origin the user allowed)
      app.wasm + wasihost-client + a little JavaScript
            |  one WebSocket, loopback
      wasihost (native)
        admission: Host, Origin, run token
        grants: what the person starting the host allowed
        capabilities: tcp.connect (allowlist), fs.read (one directory), later more

- **Capability**: a name and a version, with its own messages. The client says what it wants; the host answers with what
  is granted. Anything not granted does not exist as far as the page can tell.
- **Grant**: set by the person who starts the host (arguments or a file). Never by the page.
- **Streams**: several logical streams share the one WebSocket, each with its own flow control, so one cannot starve the
  others or make the host buffer without bound.
- **Extension**, in the vscode sense, is here only the unit "one capability, one module, one declared grant". Loading
  third-party code into the host at run time is **not** planned.

## Not in scope

- A WASI runtime or a component-model host. Capability names should stay mappable to WASI interfaces where one exists,
  but nothing here claims WASI conformance. The name does not change that. **Proposed** exception, not accepted
  (`ROADMAP.md`, D9): the preview1 front end below, which would still claim no conformance.
- Remote access: the host is not a gateway or a VPN, and never listens beyond loopback.
- TLS to the target. The relayed bytes are opaque; the app does its own TLS end to end where its protocol has it.
- Anything about a consumer's protocol.

## Proposal: a preview1 front end (not accepted)

[docs/rebinding.md](docs/rebinding.md) holds the research and the argument. A `wasm32-wasip1` program reaches its
"operating system" only through imports, so the page can supply them and send the file operations to the host. An
unmodified `std` program would then read a granted directory.

    command.wasm (unmodified, wasm32-wasip1)
        |  imports of wasi_snapshot_preview1
    import shim: JavaScript moves bytes and waits (JSPI); a Rust kernel holds descriptors, preopens, errno
        |  the same protocol, the same WebSocket
    wasihost: the same grants, checked again

It is a second client of the capability protocol, not a replacement: preview1 cannot open a connection, and a blocking
command has no event loop, so `rdpkit` stays on the protocol client. The shim protects nothing; the host does.

## Threats

Answered by design: a hostile web page in the same browser; DNS rebinding; another local process that lacks the token;
an allowed app page that has been compromised (it must not reach anything outside the grant); resource exhaustion.
Not answered: an attacker with the user's own privileges, who can read the token from the process or simply open the
sockets.

## Where the implementation is

It is not here. On 2026-12-06 it existed, uncommitted, in the `rdpkit` worktree `agent-a5716f15a25dc9d5a`, as the
untracked tool directory beside `tools/rdpweb/`, under an earlier working name: one `no_std` crate with a `host` feature,
a JavaScript glue file and a `DESIGN.md`. Parts of it were skimmed, none of it built or tested. Seen there: a token as
the first path segment of the URL, the host serving the page, `tcp.connect` and `fs.read` (list and read, no stat),
credit-based streams, and a wasm module that imports nothing. When it lands: move the code into the crates and rename it,
write `docs/protocol.md` for its wire format, re-point `ROADMAP.md` rows at its tests, and mark `[ok]` only the rows
whose test was broken once and failed. Where that code disagrees with this plan, decide explicitly and record it.

## Ladder

| Rung | Ends with |
|---|---|
| M0 | scaffold, sources, matrix |
| M1 | WebSocket server side |
| M2 | admission |
| M3 | capability and grant model, streams, flow control |
| M4 | `tcp.connect` |
| M5 | the client side, and `rdpkit` connecting through it |
| M6 | read-only directory (owner decision D4) |
| M7 | hostile-input hardening and a browser run |
| M8 | **proposal** (D9): the preview1 front end; an unmodified `std` program reads a granted file in a browser |

## Later capabilities (not rows yet)

UDP, writable files, clipboard, printer, smart card, audio. Each gets rows, sources and a threat note before code. For
several a browser API may already do the job; check that first.
