# Portfolio position

Written by hand in the shape `projecthub shells generate` gives generated projects. `D:\code\PORTFOLIO.md` is the
authority on sequencing; `../ROADMAP.md` governs the work itself.

**Tier: not assigned. Wave: not assigned.** Registered 2026-12-06.

## Depends on

- Nothing in the workspace today. Candidates for the implementation, each a decision (`../ROADMAP.md`, D6): `httpkit` for
  the HTTP request head of the upgrade, `tlskit` for SHA-1 (RFC 6455 section 4.2.2 needs it) and for TLS if `wss` is
  ever wanted.

## Consumed by

- `rdpkit`'s WebAssembly RDP client (first consumer). No dependency arrow in `projecthub`: `rdpkit` delivers its codec
  without this.

## Sequencing rules

- Check `PORTFOLIO.md` before starting: at most two projects carry real effort at once.
- Move the existing implementation in before writing new code here.
- No second capability before admission (M2) and the grant model (M3) are `[ok]`.
