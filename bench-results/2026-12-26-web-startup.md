# Web startup, December 26, 2026

The JavaScript linked by the production HTML shrank by 101,666 bytes
(29%) with Brotli. The target in [the web spec](../specs/web.md#performance)
is 250,000 bytes.

| Build | Files | Bytes sent | Uncompressed bytes |
| --- | ---: | ---: | ---: |
| `2464bd4f7` | 6 | 350,274 | 1,337,552 |
| `optimization/web-startup` (PERF2) | 5 | 248,608 | 902,085 |

For each revision, run `bun install --frozen-lockfile` at the root and
in `web/`, then `bun run build` in `web/`. These builds used Bun 1.4.4,
Node.js 22.23.1 and Vite 8.3.5.

Count each JavaScript file in a script or module preload in
`web/dist/index.html` once, including `theme.js`. For bytes sent, use
the size of the matching `.br` file when present and the original file
otherwise. For uncompressed bytes, use the originals throughout.

This measures the files needed to start the client. It excludes CSS,
requests for data, code loaded on demand and the service worker's
offline cache fill. It doesn't measure time to interaction on a phone.

## Combined web changes

With the playback and saved-screen changes in `b50ad29bb`, the initial
JavaScript fell from 350,276 to 248,356 bytes with Node. Running Vite
under Bun produced 248,591 bytes after the change. Both are below the
250,000-byte build limit.

I ran the [startup check](../site/capture/startup.mjs) on the two Node
builds in the order before, after, after, before. Each run used the
[baseline setup](2026-12-26-web-startup-baseline.md) on the same Mac
with Chromium 159.0.8154.6 and 21 fresh contexts after warming up.
The times below are from navigation start, in milliseconds.

| Run | Home median | Home p95 | Menu open median | Menu open p95 |
| --- | ---: | ---: | ---: | ---: |
| Before | 122.3 | 122.7 | 143.5 | 144.2 |
| After | 109.2 | 110.6 | 126.7 | 127.0 |
| After | 108.8 | 110.9 | 126.8 | 127.1 |
| Before | 122.1 | 122.5 | 143.3 | 143.7 |

The browser opened the menu about 16 to 17 ms sooner in this fixture.
These runs used local, uncompressed responses and no service worker.
