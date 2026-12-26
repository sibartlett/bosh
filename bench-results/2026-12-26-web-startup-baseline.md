# Web startup, December 26, 2026

Client at `2464bd4f7` on main, built with Bun 1.4.4 and Node 22.23.1.
Follow the [build and startup checks](../specs/practices.md#ci) from the repository root.

## Initial JavaScript

The production page names six files. The build sends 350,274 bytes to a browser
that accepts Brotli, 100,274 bytes over the [target](../specs/web.md#performance).

| File | Bytes |
|---|---:|
| Theme | 781 |
| Client entry | 207,383 |
| Runtime preload, uncompressed | 599 |
| Watch preload | 120,676 |
| Session preload | 18,995 |
| Data preload | 1,840 |

Both Docker builds (amd64 and arm64) of the same client in #1041
measured 350,465 bytes, 191 more than the Mac build with Node.
Running Vite under Bun on the Mac produced the same six files and
sizes as Docker. To repeat after the normal build, run
`bun --bun run vite build` and then `bun scripts/initial-js.mjs` in
`web/`. The temporary limit rounds up to 351,000 bytes to cover both
environments.

## Signed-in Home

Headless Chromium 159.0.8154.6 on macOS, with a 390 × 844 touch viewport.
One warm-up, then 21 new browser contexts. Each opens Home as a member with
20 movies in one row and no artwork. Playwright supplies the uncompressed
build and API answers locally. Service workers are blocked.

| From navigation start | Median | 95th percentile |
|---|---:|---:|
| First movie link and user menu button visible | 145.9 ms | 160.0 ms |
| User menu visible after a tap | 163.3 ms | 182.6 ms |

The second time includes sending the tap through Playwright. Both use the
browser clock and check visibility each frame. These measurements isolate
client startup from network and server time. The phone target remains unverified.

The HTML and all 57 client scripts matched byte for byte before and after
adding the guard. An earlier run on main, before the benchmark also checked
CSS visibility and opacity, measured Home at 136.2 ms (p95 143.8 ms) and the
open menu at 161.3 ms (p95 163.0 ms). During repository checks those medians
rose to 164.3 and 184.7 ms. Compare runs under similar load.
