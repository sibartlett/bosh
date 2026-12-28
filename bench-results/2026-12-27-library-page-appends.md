# Appending pages to a library, 2026-12-27

PERF37, part of #1080.

The [virtual list](../web/src/ui/VirtualList.tsx) can skip drawing a
mounted poster when the work, position and function that draws it
stay the same. [PosterGrid](../web/src/PosterGrid.tsx) used to pass
a new function every time the library rendered, including when a
page started loading and when it arrived. The grid now keeps that
function across renders until the cached viewer changes. The card
reads the viewer from the query cache for requests and match badges.
That read alone doesn't subscribe it to changes.

A refreshed work with the same ID gets its new details. A moved work
gets its new position. The list still updates the accessible size
for every mounted cell. A card's own subscriptions still update it.
My List and collection grids use the same component. The measurements
below cover the library.

[The index](../web/src/library.tsx) still takes a pass over all loaded
titles when pages change. Extending a shared map in place would change
what an earlier render can see. Cloning it would still copy every
entry. Reusing the mounted cards avoids both a new cache and changes
to how duplicate titles, scan updates and prepends are handled.

## Results

Across 99 appends, median script time fell 12% on the phone and 39%
on TV. Elapsed time fell 5% and 19% respectively. All three trials in
each layout used less script and elapsed time than any baseline trial
in that layout. TV keeps more cards mounted.

Times are milliseconds, medians of three trials per layout. See the
[before](2026-12-27-library-page-appends-before.json) and
[after](2026-12-27-library-page-appends-after.json) samples.
Chromium's ScriptDuration and TaskDuration measure script and renderer
task time on the main thread. They overlap and exclude work in the
server and on other threads. Elapsed time includes server responses,
automation and waits. The three prepends include three 350 ms pauses.

| Work | Phone before | Phone after | TV before | TV after |
|---|---:|---:|---:|---:|
| Appends, script | 2,716 | 2,403 | 7,461 | 4,551 |
| Appends, renderer tasks | 5,006 | 4,689 | 15,353 | 12,442 |
| Appends, elapsed | 5,329 | 5,064 | 15,601 | 12,621 |
| Prepends, script | 394 | 373 | 358 | 352 |
| Prepends, renderer tasks | 924 | 859 | 940 | 915 |
| Prepends, elapsed | 1,962 | 1,897 | 1,920 | 1,908 |
| Focus, script | 78 | 76 | 153 | 144 |
| Focus, renderer tasks | 318 | 314 | 276 | 260 |
| Focus, elapsed | 534 | 534 | 410 | 399 |

### Individual appends

Median / nearest-rank p95 in milliseconds, pooling the three trials per
layout. The first nine appends reach 200 through 1,000 titles (27 samples).
The last 20 reach 8,100 through 10,000 (60 samples). All 99 per trial
give 297 samples. The runner rounds each interval and the overall
time separately. The early group includes startup effects and has few
tail samples. These are different depths in the same catalog.

| Append | Phone before | Phone after | TV before | TV after |
|---|---:|---:|---:|---:|
| First nine, script | 31 / 46 | 27 / 38 | 77 / 126 | 49 / 64 |
| First nine, elapsed | 62 / 91 | 56 / 83 | 160 / 233 | 140 / 170 |
| Last 20, script | 28 / 32 | 25 / 27 | 72 / 99 | 44 / 49 |
| Last 20, elapsed | 52 / 68 | 51 / 54 | 152 / 210 | 128 / 146 |
| All, script | 27 / 34 | 24 / 28 | 73 / 102 | 45 / 55 |
| All, elapsed | 51 / 70 | 51 / 62 | 153 / 210 | 127 / 156 |

Median elapsed time for a single append on the phone held at 51 ms.
The script savings show up more clearly in the slower appends.
Initial JavaScript went from 233,541 to 233,521 compressed bytes
in both Node and Bun builds, within the 250,000-byte budget.

### Memory and Back

V8 heap in MiB after forced garbage collection. The first two rows are
medians of three trials. The rest cover one session per layout and
build, with 64 visits to a few titles. Open and Back show median /
nearest-rank p95 in milliseconds.

| Measure | Phone before | Phone after | TV before | TV after |
|---|---:|---:|---:|---:|
| Heap after jump, 100 titles | 6.39 | 6.38 | 6.72 | 6.70 |
| Heap after appends, 10,000 titles | 10.62 | 10.44 | 11.32 | 10.94 |
| Heap before visits, 10,300 titles | 11.49 | 11.45 | 12.12 | 12.06 |
| Heap after 16 visits | 11.91 | 11.88 | 12.64 | 12.62 |
| Heap after 64 visits | 12.19 | 12.19 | 12.90 | 12.89 |
| Open | 67 / 85 | 67 / 77 | 50 / 61 | 52 / 64 |
| Back | 66 / 86 | 67 / 82 | 106 / 124 | 106 / 118 |

All returns restored focus and scroll position. Both builds held 20
cells on the phone and 54 on TV at each visit checkpoint. Median Back
rose 1 ms on the phone. TV open rose 2 ms at the median and 3 ms at
p95. One session can't distinguish small timing changes from variation.
Heap grew about 0.3 MiB from 16 to 64 visits across both layouts and
builds. The readings exclude native and graphics memory and can't rule
out a slow leak or show how memory changes across different grids.

## Repeat

Run from the repository root on an idle machine. Use the
[runner](../web/bench/constrained-client.mjs) from this change in both
builds. For the baseline, check out `7efa7c66a` and bring just that
runner over. Set `OUTPUT` to a file outside the checkout. Repeat on this
change with a different output file.

```sh
bun install --frozen-lockfile
(cd web && bun install --frozen-lockfile && bun run build && bun run check:size && bun run check:size:bun)
(cd site && bun install --frozen-lockfile)
node site/node_modules/playwright-core/cli.js install chromium
CARGO_BUILD_JOBS=3 cargo build --locked -p bosh
node web/bench/constrained-client.mjs --deep > "$OUTPUT"
```

The local debug server serves the production client over loopback.
The runner creates a fresh library with 300 scanned movies with posters
and 49,700 more titles without files or artwork. It uses a synthetic
administrator, blocks service workers and alternates TV and phone for
three trials each, starting on TV. Each trial has a new browser context.
Chromium throttles the CPU by 4×. TV uses Bosh's TV layout at 1920 × 1080.
The phone uses 390 × 844 at double density with touch enabled.

The [earlier deep run](2026-12-27-deep-library.md) describes the journey.
Jump to Z and start with 100 titles without artwork. Scroll to the end
99 times, waiting each time for the accessible list size to grow by 100.
Record counters after each append and collect the heap again at 10,000.
Then load three earlier pages with Enter, checking the last new title
has focus each time. Move focus 80 times near the end, with the arrow
keys on TV and programmatically on the phone. On the first trial of
each layout, open a title and go Back 64 times. Each return must restore
the same focused title within six pixels of its previous position.
The runner checks the mounted titles against their positions and set
size and requires fewer than 100 cells at each window check.

The machine ran macOS 27.2.1 on Apple silicon with Chromium 159.0.8154.6,
Node 22.23.1, Bun 1.4.4, FFmpeg 9.0.2 and Rust 1.99.1. Emulation keeps
the Mac's memory, graphics and network. This run doesn't measure physical
devices, controller input or the cost of loading art on every page.
