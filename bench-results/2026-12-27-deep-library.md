# Browsing a library with 10,300 titles loaded, 2026-12-27

PERF28, part of #1071. The [earlier scroll test](2026-12-27-grid.md)
reached two pages. This run loads 103 pages of the same synthetic
50,000-title library in a production build of the web client.

The grid now walks the pages once to produce the distinct titles and
their positions. It keeps the first copy in page order. Focus, the row
held during a prepend and Back use the same positions. Other lists
still search by key.

The index costs one map entry and one array reference per distinct
title while the pages are reachable, including while the query is
inactive. A weak key lets the index go with those pages. A render with
the same pages, including Back to a cached grid, needs no new pass.
Appending a page still takes a pass over all loaded titles. Updating a
shared index in place could change a previous render's positions or
keep a stale title when a page changes. The client rebuilds on any
change of pages, including a prepend, a scan's first page and a refresh.
It leaves query keys, cursors, stored screens and the scan's merge
rules alone.

## Results

Median script time for the 99 forward loads fell 10% on the phone and
5% on TV. Moving focus near the end took 44% less script time on the
phone and 34% less on TV. Each of these trials used less script time
than any baseline trial in the same layout. The three prepends took
about the same time. Their renderer task medians rose by 9 and 25 ms,
with overlapping ranges.

Times are milliseconds, medians of three trials per layout. Script and
renderer tasks are changes in Chromium's ScriptDuration and TaskDuration
counters and overlap. Elapsed time includes automation, server responses
and waits.

| Work | Phone before | Phone after | TV before | TV after |
|---|---:|---:|---:|---:|
| Forward, script | 2,951 | 2,669 | 7,838 | 7,440 |
| Forward, renderer tasks | 5,279 | 4,949 | 15,694 | 15,219 |
| Forward, elapsed | 5,568 | 5,140 | 15,904 | 15,574 |
| Backward, script | 353 | 348 | 337 | 324 |
| Backward, renderer tasks | 845 | 854 | 885 | 910 |
| Backward, elapsed | 1,864 | 1,876 | 1,894 | 1,895 |
| Focus, script | 146 | 82 | 218 | 144 |
| Focus, renderer tasks | 390 | 322 | 366 | 277 |
| Focus, elapsed | 610 | 540 | 517 | 420 |

Initial JavaScript went from 248,848 to 248,781 compressed bytes in
both Node and Bun builds, within the 250,000-byte limit.

## Repeated visits

One session per layout and build. Open and Back show median and
nearest-rank p95 in milliseconds. Heap readings are MiB of V8 memory
after forced garbage collection. They exclude native allocations,
decoded images and GPU memory.

| Measure | Phone before | Phone after | TV before | TV after |
|---|---:|---:|---:|---:|
| Open | 66 / 85 | 68 / 91 | 51 / 70 | 51 / 67 |
| Back | 80.5 / 86 | 73 / 83 | 112 / 127 | 107 / 119 |
| Heap at 100 titles after jump | 6.40 | 6.40 | 6.73 | 6.73 |
| Heap at 10,300 titles | 11.58 | 11.52 | 12.16 | 12.17 |
| Heap after 16 visits | 12.01 | 11.93 | 12.78 | 12.59 |
| Heap after 64 visits | 12.32 | 12.23 | 13.01 | 12.94 |

All returns restored the title and position. Median Back fell by
7.5 ms on the phone and 5 ms on TV. Phone opening p95 rose by 6 ms.
Both builds kept 20 cells on the phone and 54 on TV at each visit
checkpoint. From 16 to 64 visits heap grew by about 0.3 MiB on the
phone in both builds and by 0.23 and 0.35 MiB on TV. These sessions
repeat a few titles. They can't establish a change in growth rate,
rule out a slow leak or predict memory across many different grids.

## Repeat

Use an idle machine. Run these commands from the repository root on
`676e45b65` with [the runner](../web/bench/constrained-client.mjs) from
this change, then on this change with a different output file.

```sh
bun install --frozen-lockfile
(cd web && bun install --frozen-lockfile && bun run build && bun run check:size && bun run check:size:bun)
(cd site && bun install --frozen-lockfile)
node site/node_modules/playwright-core/cli.js install chromium
cargo build --locked -p bosh
node web/bench/constrained-client.mjs --deep > /tmp/deep-before.json
```

The debug server serves the production build on loopback. Each run makes
a temporary library with 300 scanned files and posters followed by
49,700 catalog entries without files or art. Three trials per layout
alternate TV and phone, each in a fresh administrator context with the
service worker blocked. Chromium slows the CPU by 4×. The phone uses
390 × 844 at double density with touch enabled. The TV uses 1920 × 1080
at single density with Bosh's TV layout. These are simulations on an
Apple silicon Mac with macOS 27.2.1, Chromium 159.0.8154.6, Node 22.23.1,
Bun 1.4.4, FFmpeg 9.0.2 and Rust 1.99.1. They retain the Mac's memory,
graphics and network. They don't measure a physical phone, TV or controller.

The [before](2026-12-27-deep-library-before.json) and
[after](2026-12-27-deep-library-after.json) samples cover these steps.

- Jump to Z, check focus on the first matching title and collect the
  first heap sample. Scroll to the end 99 times, waiting each time for
  the accessible set size to grow by 100. This loads 10,000 titles.
- Return to the top and press Show earlier titles with Enter three
  times, returning to the top before each press. Check focus on the
  last title of each new page. This includes three 350 ms pauses.
- Move focus between two neighbors 80 times, starting at position
  10,271 on the phone and 10,243 on TV. Use programmatic focus on the
  phone and Right and Left on TV. Check the title after each move.
- On the first trial per layout, open and return from a title 64 times.
  Tap visible titles on the phone and alternate Right and Left then
  Enter on TV. Wait for the matching heading, then use browser Back.
  Each return must restore focus on the same link and place its cell
  within six pixels of its earlier position.
- Check the mounted titles against their positions and the loaded count
  after forward paging, each prepend, the focus moves and each group of
  16 returns. Require fewer than 100 mounted cells. No timing determines
  whether the run passes.
