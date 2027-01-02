// The page side of wasihost. It moves messages between the host's WebSocket and a wasm module and gives the module
// randomness and time. It interprets nothing.
//
// The module imports nothing and exports `memory` and:
//   wh_stage(len) -> pointer   room for `len` octets that the next call reads
//   wh_out() -> pointer        where the last wh_next (or an export of the application) left its octets
//   wh_start()                 the WebSocket is open
//   wh_receive(len)            one WebSocket message is staged
//   wh_next() -> len           moves the next message to send to wh_out; 0 when there is none
//   wh_random_wanted() -> len  how many random octets the module's pool is short
//   wh_random(len)             random octets are staged
//   wh_tick(now_ms, unix_ms)   a monotonic clock and the time of day
//   wh_closed()                the WebSocket is gone
//
// start() returns { call, close }. close() drops the connection: the module gets wh_closed() and the bridge stops.
// The module has no export or import of its own to ask for that. A message from the host that is not a binary one of
// at most 65536 octets stops the bridge before it reaches the module.
"use strict";

window.wasihost = {
  // `update(why)` runs after every call; `why` is set once, when the bridge stops.
  async start({ wasm, socket = "ws", tick = 10, update = () => {} }) {
    const { instance } = await WebAssembly.instantiateStreaming(fetch(wasm), {});
    const x = instance.exports;
    const url = new URL(socket, location.href);
    url.protocol = "ws:";
    const ws = new WebSocket(url);
    ws.binaryType = "arraybuffer";
    let dead = false;
    let timer = 0;

    const stage = (bytes) => {
      const at = x.wh_stage(bytes.length);
      new Uint8Array(x.memory.buffer, at, bytes.length).set(bytes);
      return bytes.length;
    };
    const out = (length) => new Uint8Array(x.memory.buffer, x.wh_out(), length).slice();

    const random = () => {
      const want = Math.min(x.wh_random_wanted(), 65536);
      if (want > 0) {
        const bytes = crypto.getRandomValues(new Uint8Array(want));
        x.wh_random(stage(bytes));
        bytes.fill(0);
      }
    };

    const stop = (why) => {
      if (dead) return;
      dead = true;
      clearInterval(timer);
      ws.close();
      update(why);
    };

    // Runs one call into the module, then sends what it queued. A trap ends everything.
    const call = (f) => {
      if (dead) return undefined;
      try {
        random();
        x.wh_tick(performance.now(), Date.now());
        const result = f(x, stage, out);
        for (let n = x.wh_next(); n > 0; n = x.wh_next()) {
          const message = out(n);
          if (ws.readyState === WebSocket.OPEN) ws.send(message);
        }
        update();
        return result;
      } catch (e) {
        stop("the module stopped: " + (e && e.message ? e.message : "trap"));
        return undefined;
      }
    };

    // Tells the module once that the WebSocket is gone, then stops.
    let gone = false;
    const drop = (why) => {
      if (gone) return;
      gone = true;
      call(() => x.wh_closed());
      stop(why);
    };

    ws.onopen = () => {
      call(() => x.wh_start());
      if (!dead) timer = setInterval(() => call(() => {}), tick);
    };
    ws.onmessage = (e) => {
      // The protocol's bound on a message (MAX_MESSAGE in wasihost_client::proto), checked before anything is staged.
      if (!(e.data instanceof ArrayBuffer) || e.data.byteLength > 65536) {
        stop("the host sent a message that is not allowed");
        return;
      }
      call(() => x.wh_receive(stage(new Uint8Array(e.data))));
    };
    ws.onclose = () => drop("the host connection closed");

    return { call, close: () => drop("the page closed the connection") };
  },
};
