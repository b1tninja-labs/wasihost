// The demo page: runs guest.wasm under the shim, then asks the host the forbidden things directly.
"use strict";

(async () => {
  const shim = globalThis.wasihostPreview1;
  const say = (id, text) => document.getElementById(id).append(text);
  const state = (text) => {
    document.getElementById("state").textContent = text;
  };
  try {
    if (!shim.jspi()) {
      state("Not started: this browser has no JavaScript Promise Integration (WebAssembly.Suspending).");
      return;
    }
    const module = await WebAssembly.compileStreaming(fetch("guest.wasm"));
    const url = new URL("ws", location.href);
    url.protocol = "ws:";
    const fs = await shim.connect(url);
    const code = await shim.run({
      module,
      fs,
      args: ["guest", "from-the-page"],
      stdout: (text) => say("out", text),
      stderr: (text) => say("out", text),
    });

    const names = { 4: "not granted", 5: "bad request", 8: "not found", 9: "unsupported" };
    const encode = (path) => new TextEncoder().encode(path);
    const read = (path) => {
      const p = new Uint8Array(12 + encode(path).length);
      new DataView(p.buffer).setUint32(8, 100, true);
      p.set(encode(path), 12);
      return p;
    };
    const asks = [
      ["read ../outside/secret.txt", shim.READ, read("../outside/secret.txt")],
      ["read out/secret.txt (a link)", shim.READ, read("out/secret.txt")],
      ["stat ../outside", shim.STAT, encode("../outside")],
      ["stat out (a link)", shim.STAT, encode("out")],
      ["method 4 (there is no write)", 4, encode("hello.txt")],
    ];
    for (const [what, method, payload] of asks) {
      const answer = await fs.request(method, payload);
      const said = answer.code === undefined ? "ALLOWED" : "refused: " + (names[answer.code] ?? answer.code);
      say("past", `${what}: ${said}\n`);
    }
    fs.close();
    state(`Exit code ${code}. ${navigator.userAgent}`);
  } catch (e) {
    state("Failed: " + (e && e.message ? e.message : e));
  }
})();
