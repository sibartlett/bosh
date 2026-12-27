# Collection browsing, 2026-12-27

PERF23, #1071 and #483. Follow the [run instructions](README.md#collection-browsing)
on the same Apple silicon Mac or another local machine. These runs used
macOS 27.2.1, ten processors, local disk, Rust 1.99.1, release builds with
link-time optimization off and 16 code generation units, and Python 3.15.2.
The [baseline](2026-12-27-collections-before.jsonl) uses the server from
`5587d73dd` with the benchmark added in `776bd23b2`. To reproduce after
squashing, use that base with the benchmark files from this change. The
copy option was named `BOSH_BENCH_KEEP` in the benchmark commit. It now has
its own name to keep the two benchmarks from writing to the same path.

One temporary library has 20,000 movies, each with one 90-minute copy and
one file with about 2 KiB of synthetic probe text. Half belong to a manual
collection in a permuted order. A year rule includes releases from 2000
through 2024. A resolution rule includes the third of files in 4K. Both sort
by release, newest first. Each runs for a member who sees everything and
a second profile limited to age 12. Ages repeat every 12 movies, so the age
limit keeps different fractions of the three lists.

## Collection requests

[After](2026-12-27-collections-after.jsonl) uses `611d4d9ed`. All 36 counts and
response hashes match, including the pages' order, cards and cursors. Each
cell below gives before / after in milliseconds. Open sums detail and the
first page for each run because the client waits for detail. Cold is the
first run with a new router, reader pool and catalog, including the library's
cover selection. The operating system file cache can be warm. Other times
are medians of the next five runs. The router uses test authentication and
real profile limits. These local times exclude network and rendering.

| Collection | Age limit | Titles | Cold open | Warm open | Detail | First page | Second page |
|---|---|---:|---:|---:|---:|---:|---:|
| Manual | All | 10000 | 251.7 / 232.6 | 105.6 / 74.3 | 70.2 / 72.5 | 34.7 / 1.8 | 34.8 / 1.8 |
| Manual | 12 | 5001 | 243.3 / 200.2 | 100.9 / 53.8 | 50.4 / 51.6 | 50.5 / 2.2 | 47.5 / 2.0 |
| Year | All | 11101 | 369.3 / 269.8 | 222.4 / 122.3 | 120.0 / 120.7 | 99.5 / 1.6 | 104.1 / 1.6 |
| Year | 12 | 6438 | 354.7 / 251.0 | 200.2 / 99.1 | 94.4 / 96.5 | 105.7 / 2.2 | 106.5 / 2.0 |
| Resolution | All | 6666 | 441.9 / 275.1 | 290.1 / 132.9 | 124.1 / 130.7 | 165.9 / 1.9 | 168.3 / 1.7 |
| Resolution | 12 | 5000 | 485.4 / 293.9 | 341.1 / 145.3 | 134.8 / 143.0 | 206.2 / 2.5 | 209.3 / 2.2 |

The first two pages can reuse the beginning of the order already read for
the running time. Only one collection is kept per catalog, up to 1,024
positions and 512 KiB of sort text plus the collection and access values.
A second viewer opening a collection can displace it. The following requests
measure paths that still evaluate membership. Page three follows a committed
account rename, and the next request changes the sort. Poster selects artwork
but has no picture to serve and returns 404.

| Collection | Age limit | After write | By title | Poster |
|---|---|---:|---:|---:|
| Manual | All | 36.3 / 19.7 | 33.0 / 15.6 | 32.6 / 16.2 |
| Manual | 12 | 51.0 / 26.9 | 46.4 / 25.1 | 46.0 / 24.7 |
| Year | All | 104.9 / 55.3 | 97.1 / 50.5 | 95.4 / 49.0 |
| Year | 12 | 109.4 / 58.3 | 105.2 / 52.9 | 102.8 / 52.1 |
| Resolution | All | 169.2 / 89.7 | 166.0 / 89.0 | 164.1 / 85.5 |
| Resolution | 12 | 209.4 / 114.1 | 204.6 / 109.4 | 202.5 / 106.7 |

These requests use the listing's total for visibility. They still check
whether an empty list is shown to this viewer. On a busy server, unrelated
writes may make this the usual cost. The tests cover changing membership
and permissions, date and watch changes, stale cursors, chosen and composed
covers and pages that cross the end of the retained order. No physical
client, network drive or NAS was tested.

For a repeat in reverse order, run the same binaries again, first
[after](2026-12-27-collections-repeat-after.jsonl) and then
[before](2026-12-27-collections-repeat-before.jsonl), without the database
copy. All hashes matched again. Warm opens fell from 102–360 ms to 53–140 ms
and second pages from 34–219 ms to 1.6–2.0 ms. Detail alone has extra work
to keep positions. It took 0.7–8.2 ms longer in the first comparison and
between 4.3 ms less and 2.7 ms more in the repeat. The single cold samples
and small differences in detail time are sensitive to machine load.

The [final run](2026-12-27-collections-final.jsonl) uses `a46d9d62f` after
moving sort keys into the retained order and skipping a version check for
pages past it. All 36 counts and hashes still match the baseline. Warm
opens took 53–138 ms, down from 101–341 ms. Second pages took 1.5–2.0 ms,
down from 35–209 ms. After the unrelated write, page three took 20–105 ms,
down from 36–209 ms.

## Resolution index

[Raw plans, samples and costs](2026-12-27-collections-index.json) from
Python's SQLite 3.54.1 on a compacted copy. The index covers file ID,
location ID, width, height and dynamic range. The rule reads the same
6,666 or 5,000 IDs in every case. Medians of five warm runs in ms follow.

| File lookup | All | Age 12 |
|---|---:|---:|
| Original | 56.4 | 78.2 |
| New index, before statistics | 59.1 | 97.7 |
| After analyzing the index | 37.8 | 59.0 |
| Naming it in the query | 40.3 | 60.9 |

SQLite still chose the primary key before gathering statistics for the new
index. Afterward it chose the covering index on its own. Building the index
took 19.8 ms and added 1,044,480 bytes. Updating the width of 1,000 files in
one transaction went from 10.0 to 10.8 ms. This measures one kind of write,
not a complete scan. The cases run in order and the file cache can be warm.
These are isolated SQL timings, separate from the Rust application timings.

The change leaves the index out. It would charge every library for storage
and probe updates to improve one part of a rule that early pages can now
skip entirely. The experiment covers one file size distribution on one
machine. It does not establish the tradeoff for a scan or for other queries
that might switch indexes.
