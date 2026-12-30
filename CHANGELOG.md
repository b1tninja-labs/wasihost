# Changelog

## Unreleased (0.1.0, not published)

- Scaffold only: three skeleton crates, plan, obligation matrix, research notes. No behaviour.
- Renamed to `wasihost` (host crate `wasihost`, with `wasihost-proto` and `wasihost-client`).
- First implementation, moved in from `rdpkit` and renamed: HTTP and WebSocket host, the `Capability` trait,
  `tcp.connect`, read-only `fs.read`, the protocol, the client state machine, the page glue. `docs/protocol.md`.
- Research on rebinding system imports (`docs/rebinding.md`) and a proposed preview1 front end (M8, not accepted).
- `fs.read` answers a stat request (method 3).
- Proof of the preview1 front end: `js/preview1.js`, the example `p1_demo` and the guest `wasihost-p1-guest`.
- Half-close on `tcp.connect`: the `End` message, `Client::end`, `Client::keep_half_open`, `Event::Ended`,
  `Channel::end` and `Sink::finish`. A broken connection is now an error on its channel instead of a plain close.
- At most 64 connection attempts in progress at once.
- Hostile-input test over handshake, frames, protocol and floods.
- Fixed: dropping `Running` could wait forever when its wake-up connection failed.
- Fixed: a request head that is too long, too slow, cut short or not UTF-8 is answered (431, 408, 400) instead of closed
  without a reply. The bound of 8 KiB on the head is now exact, and the time spent taking unread input after any reply
  is bounded as a whole (200 ms), not for each read.
- Fixed: a closed `tcp.connect` channel kept a thread and the connection to the target until the target sent or closed,
  on Windows even after the WebSocket was closed. The reader now looks every 100 ms whether the channel is closed, and
  what was sent before a close is given up when the target does not take it in time. A session holds at most 64
  connections, closed ones that are still finishing included, and all sessions together 512; `TcpConnect::connections`
  counts them.
- Fixed: empty `Data`, which costs no credit, could queue without bound; the host now ignores it. What waits to be
  written to a target is joined, so that small messages cost no more than their octets.
- Fixed: the `Debug` output of `wasihost_client::Event`, `ws::Incoming`, `ws::Decoder` and `proto::Reader` showed
  payload octets; it shows lengths.
- Fixed: a static file that grows while it is served can no longer pass the 64 MiB bound.
- Fixed (Windows): a healthy `tcp.connect` channel could fail with "the connection failed" when data arrived as the
  100 ms look timed out (os error 997).
- Fixed: a channel the host closed kept its writer thread and its place until the client's next message about it.
- Fixed: a local process without the token could hold all 32 connection places with silent connections, so that the
  person's own request was cut off. Only a connection that showed the token takes one of those places (`MAX_CONNECTIONS`,
  503 when all are taken) and gets a thread. The others are read by the accepting thread, at most `MAX_PENDING` (32) of
  them, and a newer one ends the oldest. `PLAN.md` "Threats" says what a fast reconnecting process can still do.
- Fixed (Windows): ending the client's direction of a `tcp.connect` channel could fail with "the connection failed":
  `shutdown` on a duplicate of a freshly connected socket now and then says it is not connected.
- Fixed: dropping `Running` with a connection still pending no longer stalls for about 2 seconds on Windows.
- Fixed: a failed connection drains unread input before closing, so the client gets the Close frame and its status.
- Fixed: the body of a client Close frame is checked: one octet or a status that may not be sent fails with 1002, a
  reason that is not UTF-8 with 1007. Added `ws::INVALID_DATA`.
- Fixed: a `Request` with id 0 ends the connection, no frame follows the host's Close frame, and `Host::start` fails
  when the grants do not fit in a `Welcome`.
- Fixed: closing a `tcp.connect` channel with the target's data unread no longer resets the connection and loses what the
  client had sent. The target's input is discarded until it ends or about 2 seconds pass.
- Fixed: `fs.read` fails a listing of more than 10000 entries (code limit) instead of cutting it short.
- Fixed: `wasihost-client` refuses `Credit` before `Opened`, a second `Opened` and a second `End`; `Sink::grant` does
  nothing before the channel is opened.
- Fixed: `wasihost.js` takes only messages of at most 65536 octets, leaves no timer running when `wh_start` stops it,
  and `start()` also returns `close()`.
- `wasihost-proto` is now the module `wasihost_client::proto`. `wasihost::proto` and `wasihost_client::proto` are
  unchanged; `wasihost` depends on `wasihost-client`.
