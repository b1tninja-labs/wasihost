# RFC spine

Checked through the `primarysource` `rfc_*` tools on 2026-12-06.

| RFC | Title | Status | Read | Use here |
|---|---|---|---|---|
| 6455 | The WebSocket Protocol | Proposed Standard, current; updated by 7936, 8307, 8441 | outline; 1.6, 1.9, 4.2, 5.2 to 5.5, 7.1.1, 7.4 and 8.1 (2026-12-25), 10.1, 10.2, 10.4, 10.5, 10.7 | the transport |
| 6454 | The Web Origin Concept | Proposed Standard, current | 7.3 | the `Origin` field |
| 8441 | Bootstrapping WebSockets with HTTP/2 | Proposed Standard, current; updates 6455 | 5 | not used: loopback HTTP/1.1 |
| 9220 | Bootstrapping WebSockets with HTTP/3 | Proposed Standard, current | abstract and outline only (`rfc_info` and the section 3 read returned tool errors) | not used |
| 9110 | HTTP Semantics | Internet Standard, current | 15.5.1, 15.5.9 (2026-12-12) | 400 and 408 |
| 6585 | Additional HTTP Status Codes | Proposed Standard, current | 5 (2026-12-12) | 431 |
| 7692 | Compression Extensions for WebSocket | Proposed Standard, current | `rfc_info` only | not negotiated |

Read by the implementation's author, not at this scaffold (`sources.md`): RFC 6455 1.3, 5.1, 7.4.1; RFC 3174 4 to 6.1;
RFC 4648 4.

Not read: RFC 6455 4.1, 7 other than 7.1.1 and 7.4, and its three verified errata (`rfc_errata` failed with an import error);
RFC 7936 and 8307. RFC 6455 cites RFC 2616 for HTTP, which is obsolete;
`D:\code\httpkit\docs\rfc-map.md` records the successors, not re-checked here.
