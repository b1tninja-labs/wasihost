// A manual check of the preview1 shim under Node, against a running p1_demo host. Not part of `cargo test`.
//
//   node crates/wasihost/examples/p1_demo/check.mjs http://127.0.0.1:PORT/TOKEN/
//
// Needs a Node with WebSocket and JavaScript Promise Integration (tried with 25.9.0). The directory the host was given
// must be the one the README describes: hello.txt, a link `out` to a sibling `outside` that holds secret.txt.
import assert from "node:assert/strict";

await import("../../js/preview1.js");
const shim = globalThis.wasihostPreview1;
const base = new URL(process.argv[2]);
assert.ok(shim.jspi(), "no JavaScript Promise Integration");

const module = await WebAssembly.compile(await (await fetch(new URL("guest.wasm", base))).arrayBuffer());
const ws = new URL("ws", base);
ws.protocol = "ws:";
const fs = await shim.connect(ws, { headers: { origin: base.origin } });
assert.equal(fs.grant, "share");

console.log("imports:", WebAssembly.Module.imports(module).map((i) => i.name).join(" "));
let out = "";
const code = await shim.run({ module, fs, args: ["guest", "from-node"], stdout: (t) => (out += t) });
process.stdout.write(out);
assert.equal(code, 0);
assert.match(out, /args: \["guest", "from-node"\]/);
assert.doesNotMatch(out, /ALLOWED|not yours/);
for (const [what, kind] of [
  ["/share/missing.txt", "NotFound"],
  ["/share/../outside/secret.txt", "InvalidInput"],
  ["/share/out/secret.txt", "PermissionDenied"],
  ["stat /share/out", "PermissionDenied"],
  ["overwrite", "ReadOnlyFilesystem"],
  ["create", "ReadOnlyFilesystem"],
  ["open to write", "ReadOnlyFilesystem"],
  ["open to append", "ReadOnlyFilesystem"],
  ["mkdir", "ReadOnlyFilesystem"],
  ["remove", "ReadOnlyFilesystem"],
  ["rename", "ReadOnlyFilesystem"],
]) {
  assert.ok(out.includes(`refused  ${what}: ${kind}`), `${what} should be ${kind}`);
}
fs.close();

// A bad guest pointer is `fault`, and an import that is not served says so.
const { object, bind } = shim.imports({ module, args: ["x"] });
bind(new WebAssembly.Memory({ initial: 1 }));
const calls = object.wasi_snapshot_preview1;
assert.equal(calls.args_get(0xffffffff, 0), shim.E.fault);
assert.equal(calls.args_sizes_get(65533, 0), shim.E.fault);
assert.equal(calls.fd_write(1, 65528, 2, 0), shim.E.fault);
assert.equal(calls.fd_write(1, 0, 0x7fffffff, 0), shim.E.inval);
assert.equal(calls.fd_write(9, 0, 0, 0), shim.E.badf);
assert.equal(calls.path_unlink_file(3, 0, 0), shim.E.rofs);

// A module that wants anything but preview1 is not instantiated: (import "env" "f" (func)).
const foreign = new WebAssembly.Module(new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 2, 9, 1, 3, 101, 110, 118, 1, 102, 0, 0,
]));
assert.throws(() => shim.imports({ module: foreign }), /env\.f/);
console.log("check passed");
