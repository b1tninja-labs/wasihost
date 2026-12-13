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
// First, and without showing the output: a shim that leaked this process's environment would have put it there.
assert.ok(out.split("\n").includes("env: []"), "nothing was passed, but the guest has an environment");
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

// The environment is what the embedding page passed, `std` draws on `random_get`, and a nonzero exit stops the program
// and comes back as `run`'s result. No failure here prints the guest's environment.
const exiting = async (env) => {
  let text = "";
  const status = await shim.run({ module, args: ["guest", "exit=7"], env, stdout: (t) => (text += t) });
  assert.equal(status, 7);
  assert.ok(!text.includes("reads that must fail"), "the program ran on after it exited");
  return text.split("\n");
};
const passed = await exiting({ PAIR: "a=b é", GREETING: "from the page", EMPTY: "" });
assert.ok(
  passed.includes('env: [("EMPTY", ""), ("GREETING", "from the page"), ("PAIR", "a=b é")]'),
  "the guest's environment is not what was passed",
);
const random = (lines) => lines.find((l) => /^random: [0-9a-f]{16}$/.test(l));
assert.ok(random(passed) && random(out.split("\n")));
assert.notEqual(random(passed), random(out.split("\n")));

// `random_get` itself: the whole range and no more, past the 65536 octets one `getRandomValues` call may fill.
{
  const { object, bind } = shim.imports({ module });
  const memory = new WebAssembly.Memory({ initial: 4 });
  bind(memory);
  const { random_get } = object.wasi_snapshot_preview1;
  const all = new Uint8Array(memory.buffer);
  const start = 16, length = 3 * 65536 + 100;
  assert.equal(random_get(start, length), shim.E.success);
  for (let at = start; at < start + length; at += 65536) {
    assert.ok(all.subarray(at, Math.min(at + 65536, start + length)).some((b) => b !== 0), `no octets at ${at}`);
  }
  assert.ok(all.subarray(0, start).every((b) => b === 0));
  assert.ok(all.subarray(start + length).every((b) => b === 0));
  assert.equal(random_get(all.length - 6, 100), shim.E.fault);
}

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

// An engine without JavaScript Promise Integration is refused in words, by `run` and by the demo page. It is imitated
// by removing `WebAssembly.Suspending`, which the shim looks for on each call, so this stays last.
delete WebAssembly.Suspending;
assert.equal(shim.jspi(), false);
const refusal = "this browser has no JavaScript Promise Integration (WebAssembly.Suspending)";
await assert.rejects(shim.run({ module }), { message: refusal });
const shown = {};
globalThis.document = { getElementById: (id) => (shown[id] ??= { textContent: "", append() {} }) };
await import("./page.js");
assert.equal(shown.state?.textContent, `Not started: ${refusal}.`);
console.log("check passed");
