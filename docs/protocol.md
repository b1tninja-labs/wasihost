# Wire format, protocol version 1

The project's own protocol, not a standard. The code is `crates/wasihost-client/src/proto`; where this page and that module differ,
the crate is what runs.

## Reaching it

`Host::start` listens on `127.0.0.1`. The page is `http://127.0.0.1:PORT/TOKEN/`, its WebSocket `ws://.../TOKEN/ws`,
`TOKEN` being 32 hexadecimal digits that the embedding program chooses per run. No subprotocol and no extension is
negotiated, and there is no magic number: the first message is `Hello`.

## Messages

One message per WebSocket binary message. Every message is a type octet, a channel identifier (`u32`; 0 means the
connection) and a body. Integers are little-endian. `str8` and `str16` are a length of one or two octets and that many
octets of UTF-8; "rest" is everything that is left.

| Type | Name | From | Body |
| --- | --- | --- | --- |
| 1 | `Hello` | client | `u16` protocol version |
| 2 | `Welcome` | host | `u16` version, `u8` count, per capability `str8` name, `u16` version, `u8` count, `str16` grants |
| 3 | `Open` | client | `str8` capability, `u16` version, rest: parameters |
| 4 | `Opened` | host | `u32` octets of `Data` the client may send |
| 5 | `Data` | both | rest |
| 6 | `Credit` | both | `u32` further octets of `Data` the other side may send |
| 7 | `Request` | client | `u32` request id, `u16` method, rest |
| 8 | `Response` | host | `u32` request id, rest |
| 9 | `Error` | host | `u32` request id (0: the channel or connection), `u16` code, `str8` text |
| 10 | `Cancel` | client | `u32` request id |
| 11 | `Close` | both | empty |
| 12 | `End` | both | empty |

Decoding is strict: an unknown type, a short body, a trailing octet, a channel where none belongs or a `Request` with
id 0 is an error. A "rest" body carries no length of its own.

Error codes: 1 protocol, 2 version, 3 unknown capability, 4 not granted, 5 bad request, 6 limit, 7 io, 8 not found,
9 unsupported.

## Rules

- **Hello and welcome.** The client sends its protocol version. The host answers with the version and the capabilities
  it was started with: name, version, grants. A host whose offers do not fit in one `Welcome` does not start. A version the host does not speak ends the connection with a typed error.
- **Channels.** The client opens a channel per use of a capability, naming it and its version. Identifiers are chosen
  by the client and only grow, so a late message for a closed channel is recognised and dropped without a handshake.
  A message for a channel never opened ends the connection.
- **Streams and flow control.** `Data` goes both ways. Each direction of a channel starts with a window of 256 KiB;
  `Credit` returns it as the receiver deals with the octets. The host stops reading its source (for TCP, the socket)
  when it has no credit, so back-pressure reaches the far end. A client that sends without credit is disconnected.
  The host sends `Opened` once for a channel and no `Credit` before it; the client library refuses either, as it does
  a second `End` on a channel it still holds.
- **Empty `Data`.** A client has no reason to send one, and the client library never does. The host ignores it rather
  than refusing it: it costs no credit, so it is never passed to the capability, where it could wait without bound.
  The rules of `End` hold for it as for any other `Data`. (A capability for datagrams would have to change this.)
- **End.** `End` says the sender has no more `Data` for the channel; the other direction stays open. Each side sends it
  at most once, the client only after `Opened`. `Data` after it, a second one, or one before `Opened` ends the
  connection. A capability that has no streams fails the channel. `Close` still ends both directions at once.
- **Requests.** `Request` carries an identifier and a method number; `Response` or `Error` answers with the same
  identifier. The identifier is never 0, which in an `Error` means the channel or the connection; a `Request` with id 0
  ends the connection. `Cancel` gives one up.
- **Close and cancel.** `Close` ends a channel from either side. A `Close` before `Opened` cancels the open.
- **Errors.** A code and fixed text that says nothing about the host.

Bounds: 32 KiB per payload, 64 KiB per message, 16 channels per connection, 32 admitted connections (503 beyond that) and
32 that have not yet shown the token (a newer one ends the oldest).

## Capabilities

**`tcp.connect` version 1.** The parameters are the target, octet for octet one of the grants. `Opened` follows the TCP
connect; `Data` goes both ways. The target's end of stream is sent as `End`; the client's `End` shuts the socket's write
side once what it sent is written; the host closes the channel when both have happened. A connection that breaks fails
the channel (code io). When the client closes the channel, what it had sent is written to the socket first. No write
starts more than about 10 seconds after that, or 20 when one was already waiting, and the last may itself wait 10, so
the rest is given up within about 30 seconds. When all is written, the socket's write side is shut and what the target
still sends is read and discarded until it ends too, for at most about 2 seconds, so that closing does not reset the
connection and lose what was written; a target still sending after that is reset. At most 64 connection
attempts are in progress at once, at most 64 connections of one session and 512 of all sessions are held at once, closed
channels still finishing included; a further `Open` is refused (code limit).

The client library closes a channel on the host's `End` unless the application asked to keep it half open
(`keep_half_open`, or `end`), so an application that never heard of `End` sees the channel close as before.

**`fs.read` version 1.** No parameters. The one grant is a display name, never the host's path. Paths are relative and
`/`-separated; links are neither listed nor followed. A directory of more than 10000 entries, of any kind, is not
listed: list answers with code limit rather than with a part of it.

| Method | Payload | Answer |
| --- | --- | --- |
| 1, list | `u32` first entry, path | `u32` next first entry (0: done), then per entry `u8` kind (0 file, 1 directory), `u64` size, `str16` name |
| 2, read | `u64` offset, `u32` length, path | at most 32 KiB; fewer at the end of the file |
| 3, stat | path (empty: the directory itself) | `u8` kind (0 file, 1 directory), `u64` size |

## The module and the page

`crates/wasihost/js/wasihost.js`, served as `wasihost.js`, defines `window.wasihost.start`. The module it loads imports
nothing and exports `memory` and the `wh_*` functions listed at the top of that file. The consuming app writes those
exports; `wasihost-client` is the state machine behind them.

`start` returns `call`, which runs a function against the module's exports, and `close`, which drops the connection:
the module gets `wh_closed` and the bridge stops. The `wh_*` functions give the module itself no way to ask for that,
so a page has to learn from its module that it should. The bridge stops at a message from the host that is not binary or
is over 64 KiB.

`crates/wasihost/js/preview1.js` is a second, separate client: it speaks the part of this protocol that `fs.read`
needs, in JavaScript, for a `wasm32-wasip1` program ([rebinding.md](rebinding.md), "What was built").
