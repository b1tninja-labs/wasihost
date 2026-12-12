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
