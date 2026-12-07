# Rebinding the system interface: what vscode-wasm does and what we could do

2026-12-06. Source code was read as raw files at the commits listed under [Sources](#sources), to understand it; none is
copied. Statements marked **unverified** were not checked. The research and the recommendation were written before any
of it existed; later the same day the smallest proof was built ([What was built](#what-was-built)). Whether it is kept
and widened is still open (`ROADMAP.md`, D9).

## The idea

A WebAssembly module has no system calls. It has **imports**: named functions it expects its embedder to supply. At
instantiation the JavaScript API reads each declared import from the import object the caller passes
(`imports[module][name]`) and rejects a missing or non-callable one with a link error. Nothing checks what is behind the
name.

A toolchain that targets an operating interface therefore leaves a clean seam. A Rust program built for `wasm32-wasip1`
uses ordinary `std`, and the library turns file, clock and random operations into imports from the module
`wasi_snapshot_preview1`. Whoever fills that object **is** the operating system as far as the program can tell. The
program is not patched, relinked or aware.

One property of the seam decides the whole design: **an import call is synchronous**. The JavaScript function's return
value is converted to the wasm result at once; returning a `Promise` does not make the module wait. Everything a browser
can use to reach the outside (a `WebSocket` to our host, most storage APIs) is asynchronous. So the problem is not the
hooking, which is one object literal, but making a synchronous call wait for an asynchronous answer.

## How vscode-wasm does it

All paths are under `wasm-wasi-core/src/`.

**The binding** (`web/mainWorker.ts`). The program runs in a dedicated worker. The worker builds one object with a
method per preview1 function, passes it as both `wasi_snapshot_preview1` and `wasi` (the second name carries
`thread-spawn`), adds `env.memory` when the module imports its memory, instantiates, and calls `_start`. Because the
object is plain JavaScript, tracing is a `Proxy` around it: interposition composes.

**The guest-side stub** (`common/host.ts`, `HostConnection`). Each method does the same thing:

1. Allocate a `SharedArrayBuffer` holding a lock word, the function's index, a slot for the errno, and the arguments.
2. If the module's memory is not shared (the single-threaded case), allocate a second shared buffer and **copy** into it
   the guest regions the call reads. A table of per-function "transfers" (`common/wasiMeta.ts`) says which pointer
   arguments cover which bytes. Pointer arguments are rewritten to offsets in the copy. If the memory is shared, the
   memory itself is handed over and nothing is copied.
3. Clear the lock word, `postMessage` the two buffers, and `Atomics.wait` on the lock word, optionally with a timeout
   that becomes the `timedout` errno.
4. On wake, read the errno and copy the results back into guest memory.

**The service side** (`common/service.ts`, `ServiceConnection`). On the extension host's thread, which is not blocked,
the message is decoded, the function is looked up by index and **awaited** (it is `async`, so it can use any VS Code
API), the errno is written, and the lock word is set and notified with `Atomics.store` and `Atomics.notify`.

So one blocking system call becomes: marshal, post a message, sleep the guest's thread, run an async function elsewhere,
write the answer into shared memory, wake. The guest observes an ordinary blocking call.

**What it puts behind the calls.**

- A file descriptor table with preview1 *rights* checked on each operation; read-only mounts have the write rights
  removed from what they hand out.
- *Preopens*: `fd_prestat_get` and `fd_prestat_dir_name` enumerate the mount points the extension configured. The guest
  can only name paths under a descriptor it was given.
- Drivers behind the mounts: the VS Code workspace file system, an in-memory file system, terminals, pipes.
- `poll_oneoff` sleeps with a timer on the service side. Even `random_get` and the clocks make the round trip.
- Sockets are essentially absent: the guest stubs for `sock_recv` and `sock_send` return `nosys`, and so does
  `sock_accept` on the service side.
- Threads: `thread-spawn` starts another worker on the same shared memory.

The VS Code blog says the shared-memory design was chosen because JavaScript Promise Integration was not yet available,
and that `SharedArrayBuffer` needs cross-origin isolation, which it describes as awkward to set up (on vscode.dev it was
opt-in). The later component-model post notes that each synchronous hand-off adds measurable overhead; it gives no
figures, and we have none.

Not read: the `sync-api-*` packages (an earlier, general form of the same rendezvous) and `wasm-component-model`.

## Making a synchronous call wait

### A. Worker, `SharedArrayBuffer`, `Atomics.wait`

- `Atomics.wait` throws on a page's main thread, so the guest **must** run in a worker, and something else must stay
  free to do the I/O.
- `SharedArrayBuffer` can be posted only in a **cross-origin isolated** secure context: the document is served with
  `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp` (or `credentialless`).
  Every cross-origin subresource must then opt in. Our host serving the page can send these headers; an app hosted
  elsewhere has to.
- While blocked, the guest's worker handles no messages. A guest that waits on a socket cannot also be told about a key
  press except through the same system call.
- A hung or runaway guest can be killed with `worker.terminate()`.

### B. JavaScript Promise Integration (JSPI)

- `new WebAssembly.Suspending(asyncFunction)` as the import, `WebAssembly.promising(instance.exports._start)` as the
  call. The engine suspends the wasm stack until the promise settles. No worker, no shared memory, no isolation headers.
- Only wasm frames may sit between the two, and suspending from an export that was not wrapped traps.
- It adds no instruction and no type; the module is unchanged.
- Support, per the WebAssembly project's feature table: phase 5; Chrome 137, Firefox 153, Safari 27, Deno 2.3.2,
  Node 26.0. Node 25.9.0 on this machine exposes both functions without a flag, so the table is conservative there.
  Behaviour in the three browsers is **unverified** by us.
- Without a worker, CPU-bound guest code freezes the page and cannot be killed. JSPI inside a worker (**unverified**)
  would give both.

### C. Rewriting the module (Asyncify)

Emscripten documents Asyncify as a transform that makes compiled code pausable, at a cost in code size. It needs a
third-party tool in the build, and it is not an unmodified module any more. Not considered further.

### A throwaway check

On 2026-12-06, outside any repository, a hand-written `no_std` module built for `wasm32-unknown-unknown` that imports
`path_open`, `fd_read`, `fd_write` and `proc_exit` from `wasi_snapshot_preview1` was run under Node 25.9.0 with a
JavaScript stand-in for the host that answers after 5 ms. With both A and B the module printed the granted file's bytes,
and its second `path_open` of `../secret` returned `notcapable`. This shows that the mechanics work in V8 under Node. It
does **not** show that an unmodified `std` program works (`wasm32-wasip1` is not installed here), anything about a
browser, or anything about a real host. The probe is not kept.

## What preview1 offers, and where it stops

The `witx` file on the WASI repository's `wasi-0.1` branch defines 46 functions: arguments and environment, clocks,
`fd_*`, `path_*`, `poll_oneoff`, `proc_exit`, `proc_raise`, `sched_yield`, `random_get` and four `sock_*`. A command
module exports `_start` and `memory`; descriptors 0 to 2 are the standard streams, and further *preopened* descriptors
are found with `fd_prestat_get`.

The Rust target documentation calls `wasm32-wasip1` tier 2 and says preview1 is no longer maintained and the target is
for historical compatibility. It is stable in the sense that it does not move.

**Sockets.** Preview1 has `sock_accept`, `sock_recv`, `sock_send` and `sock_shutdown`, and **no way to create or connect
a socket and no name resolution**. Rust's `std` on this target matches: `TcpStream::connect`, `TcpListener::bind` and
`UdpSocket::bind` return "unsupported", while reading, writing and shutting down an existing descriptor work. An
unmodified program therefore **cannot open an outbound connection**, which is the one thing `rdpkit` needs. The choices:

| Choice | The program | Cost |
|---|---|---|
| a preopened, already connected descriptor | takes the descriptor by number (`from_raw_fd`, which is `unsafe`) | small source change; discovery is our convention |
| a granted target appears as a file, say `/net/<grant>` | opens it with `std::fs` and reads and writes | no new API; our convention; no half-close or timeouts |
| WASIX (Wasmer's extension, with `connect` and DNS) | is built with Wasmer's toolchain | not a standard; third-party toolchain |
| `wasm32-wasip2` | uses `std::net` normally | see below |

In every choice a single-threaded program blocked in `read` cannot write, and `std` has no `poll`. An interactive
protocol client wants an event loop, not this.

## Preview2, WASI 0.3, the component model

Rust's `std` uses real sockets on `wasm32-wasip2` and `p3`. But those targets produce **components**, with typed
interfaces described in WIT (`wasi:filesystem`'s `preopens` returns descriptor and path pairs; `wasi:sockets` has a TCP
socket resource whose `connect` is `async` in 0.3). The feature table lists the component model at phase 1, and we know
of no browser that loads a component (**unverified**). Running one means transpiling it to core modules plus JavaScript,
which is what `jco` does; its preview2 shim offers browser TCP only through an adapter the application supplies.
Under the no-third-party rule we would be writing a component transpiler and the canonical ABI. **Out of reach for now.**
Keeping capability names mappable to the WIT interfaces costs nothing and stays.

## Prior art

| Project | What it rebinds | How it waits | Reaches the real network or files? |
|---|---|---|---|
| vscode-wasm | preview1 | worker + `Atomics.wait` | files through VS Code; no sockets |
| browser_wasi_shim | a subset of preview1 | it does not: everything is in memory and synchronous | no; `sock_*` throw; `poll_oneoff` handles one clock subscription |
| jco preview2-shim | WASI 0.2 for transpiled components | not read | clocks, random, `fetch`; files and sockets only via adapters |
| Wasmer SDK / WASIX | preview1 plus Wasmer's syscalls | not read | its README mentions browser networking over WISP |
| Emscripten | its own syscall layer, not WASI | proxies calls to another thread and blocks; or Asyncify; or JSPI | TCP emulated over WebSocket, which needs a server such as websockify |

None of these gives a page a local, deny-by-default native host behind the imports. The closest in shape is vscode-wasm,
whose "host" is the editor.

## What this means for us

Today's design is a **protocol client**: an app written for it, built for `wasm32-unknown-unknown`, links
`wasihost-client` and drives channels from the page's event loop. Rebinding is the opposite contract: the app is written
for `std` and knows nothing about us.

| | Protocol client (current) | preview1 rebinding |
|---|---|---|
| App changes | written for the client API | none for files, clocks, random, stdio |
| Execution | event-driven; the page keeps running | one command, runs `_start` to the end |
| TCP | yes, any granted target | not through `std` |
| UI | the app drives canvas and input | standard streams only |
| Browser needs | WebSocket | JSPI, or a worker with isolation headers |
| Code we write | client state machine, small glue | all of that **plus** the import shim |

They are not alternatives, because they sit at different layers. The wire protocol and the native host's grants are the
boundary; the shim is one more **client** of them. Two consequences:

- **The shim is not a security boundary.** It runs in the page, which the host treats as untrusted. Whatever it checks,
  the host checks again (`fs.confine`). Preview1 rights are an ABI courtesy to the guest, not our protection.
- **Grants are per host run, not per guest.** Any program the page runs under the shim gets everything the page was
  granted (decision D7).

## Recommendation (proposal)

1. **Keep the protocol design as it is** for `rdpkit` and any interactive app. Rebinding does not fit them: no `connect`,
   no event loop. Nothing about M1 to M7 changes.
2. **Add a second front end after them (M8): a hand-written preview1 import shim** over the same capabilities, for
   command-style programs: files in granted directories (read-only), standard streams, arguments, clocks, random, exit.
   No sockets in the first step.
3. **Wait with JSPI first.** It removes the worker, the shared-memory rendezvous and COOP/COEP, which is most of the
   machinery vscode-wasm needed. Build `Atomics.wait` only if a browser without JSPI matters or the guest has to be
   killable and JSPI in a worker does not work (D10). The shim's call into the kernel should be one function, so that
   the waiting mechanism can be swapped.
4. **Split the shim by what can be tested.** Descriptor table, preopens, path rules and errno mapping in Rust (a
   `preview1` module of `wasihost-client`, sans-I/O, `cargo test`), compiled to `wasm32-unknown-unknown` and running
   beside the guest as a small "kernel" that also speaks the protocol, so there is one codec, not a second one in
   JavaScript. JavaScript only decodes guest pointers, moves bytes and waits. The kernel never sees a guest address.
5. **Answer locally** what needs no privilege: arguments, environment (only what the embedding page passes), clocks
   (`performance.now`, `Date.now`), `random_get` (`crypto.getRandomValues`, in chunks), standard streams. Only file
   operations cross to the host.

### The smallest proof

An unmodified program, built with `cargo build --target wasm32-wasip1`:

    fn main() -> std::io::Result<()> {
        print!("{}", std::fs::read_to_string("/share/hello.txt")?);
        Ok(())
    }

Done means: a page served by the host prints the file from the directory the person granted as `share`; a file outside
it, a `..` path and a write each fail inside the guest with an error; and a request sent past the shim to the host for
the same paths is refused by the host. The imports it needs are whatever `WebAssembly.Module.imports` reports for the
build (**not yet known**); likely the preopen pair, `path_open`, `fd_filestat_get`, `fd_read`, `fd_close`, `fd_write`,
the environment pair and `proc_exit`. Any other preview1 import gets a stub returning an error.

### What it costs

- **No third-party code**, so the import shim is ours: the ABI layouts from the `witx` files, a fixed errno table, and
  bounds checks on every guest pointer. Only the imported functions must be supplied, but "ordinary `std` code" soon
  reaches `fd_readdir`, `fd_seek` and `path_filestat_get`.
- **One protocol addition:** a stat request on `fs.read` (kind and size of one path). The implementation observed in the
  `rdpkit` worktree has list and read only.
- **Round trips:** each file call is at least one WebSocket exchange, and a read returns at most one message's worth, so
  large files need read-ahead. Unmeasured.
- **With JSPI:** a browser floor of the versions above, and a guest that can freeze its page.
- **With `Atomics` instead:** a worker, a second message path, COOP and COEP on the page (and
  `Cross-Origin-Resource-Policy` or CORS on anything cross-origin), and a Content Security Policy that permits the
  worker.
- **Toolchain for the proof:** `rustup target add wasm32-wasip1`, which was not done, and a JavaScript runtime for an
  automated test (Node, present here), which would be the project's first non-Rust test requirement (D12).

## What was built

2026-12-06. `crates/wasihost-p1-guest` is an ordinary `std` program with no dependencies.
`crates/wasihost/js/preview1.js` supplies its imports; `crates/wasihost/examples/p1_demo` is the host and page.

It differs from point 4 of the recommendation: **the descriptor table and errno mapping are JavaScript, not a Rust
kernel**, because exporting functions from a Rust module needs `#[unsafe(no_mangle)]`, which the lint table forbids
(`ROADMAP.md`, D5). So there is a second, small codec, and no `cargo test` for the shim.

The release build declares these 18 imports of `wasi_snapshot_preview1` (and no other import):

| Import | Here |
|---|---|
| `args_sizes_get`, `args_get`, `environ_sizes_get`, `environ_get`, `clock_time_get`, `proc_exit` | implemented in the page |
| `fd_write` | implemented: standard output and error only; anything else `badf` |
| `fd_prestat_get`, `fd_prestat_dir_name`, `fd_fdstat_get`, `fd_filestat_get`, `fd_close` | implemented over the descriptor table |
| `path_open`, `path_filestat_get`, `fd_read` | implemented: they wait for `fs.read` (stat and read) |
| `path_create_directory`, `path_rename`, `path_unlink_file` | stubbed: `rofs` |

None is missing. `random_get` is also implemented though this program does not ask for it. Every other preview1 function
a program declares is stubbed: `rofs` for those that would change the directory, `nosys` for the rest, so seeking,
listing a directory (`fd_readdir`) and sleeping (`poll_oneoff`) do not work yet.

What the program sees: a missing file `NotFound`; `..` `InvalidInput`; a link or junction `PermissionDenied`; every
write `ReadOnlyFilesystem`; a path under no preopened directory fails in its own libc without reaching the shim. File
times are reported as 0.

One finding: the guest's libc passes `path_open` only the rights the directory says it passes on. With `fd_write` left
out, `OpenOptions::new().write(true)` succeeded as a read-only open. The shim therefore names it, and refuses.

Run on Windows in a Chromium-based pane (Chrome 156) and under Node 25.9.0, both with JSPI. Firefox and Safari were not
tried.

## Sources

Read 2026-12-06. "raw" means the file text was read directly; "web-read" is a summary produced by a fetch tool, to be
re-read before anything depends on the wording.

| Source | Label | Commit or version |
|---|---|---|
| <https://github.com/microsoft/vscode-wasm>: `wasm-wasi-core/src/common/{host,connection,service}.ts`, `web/{mainWorker,threadWorker,process}.ts` (parts of `service.ts`; searches of the two file system drivers) | raw | `16c3f273c45ebb62e105e848d8029aad826bff86` |
| <https://github.com/WebAssembly/WASI/tree/wasi-0.1>: `preview1/witx/wasi_snapshot_preview1.witx` (function list, `path_open`, `sock_*`), `application-abi.md` | raw | `fae981bae14809d91f9bc2d63852d461f331d161` |
| <https://github.com/WebAssembly/WASI>: `proposals/filesystem/wit/preopens.wit`, `proposals/sockets/wit/types.wit` (search) | raw | `325dbd9ac062720b1862e5c33677c8ac05f1898d` |
| <https://github.com/rust-lang/rust>: `src/doc/rustc/src/platform-support/wasm32-wasip1.md`, `library/std/src/sys/{net/connection,random}` | raw | `d25cb07212941b71917f49611ea55e2472ac2f40` |
| <https://github.com/WebAssembly/website>: `features.json` | raw | `67f129003445791c4e55907a054c8c14cfe4fad5` |
| <https://github.com/WebAssembly/component-model>: `design/mvp/Explainer.md` (introduction) | raw | `68b630b3e55fd7875c4a3f65d30c657122f66272` |
| <https://github.com/WebAssembly/js-promise-integration>: `proposals/js-promise-integration/Overview.md` | web-read | `5b247b1026d2f438eefe51914a79f4218cbda9f9` |
| <https://github.com/bjorn3/browser_wasi_shim>: README, parts of `src/wasi.ts` | raw | `b068ec2c22d68581c48f2592f8cca1681bf71a98` |
| <https://github.com/bytecodealliance/jco>: `packages/preview2-shim/README.md` | raw | `f90bac8c88371a026c968802ebf9eafbb44d4e94` |
| <https://github.com/wasmerio/wasmer-js>: README | raw | `ddbd6cda7ae1ddc7f744ae42225137c859e9b981` |
| <https://wasix.org/docs> | web-read | |
| <https://github.com/emscripten-core/emscripten>: `site/source/docs/porting/{asyncify,pthreads,networking}.rst`, `docs/api_reference/proxying.h.rst` | raw | `359d4472619080c19b8c1f96c6985ae5e089c39e` |
| <https://webassembly.github.io/spec/js-api/> (first half) | web-read | |
| <https://html.spec.whatwg.org/multipage/browsers.html> | web-read | |
| <https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/SharedArrayBuffer>, `.../Atomics/wait` | web-read | |
| <https://code.visualstudio.com/blogs/2023/06/05/vscode-wasm-wasi>, <https://code.visualstudio.com/blogs/2024/05/08/wasm>, <https://code.visualstudio.com/blogs/2024/06/07/wasm-part2> | web-read | |
