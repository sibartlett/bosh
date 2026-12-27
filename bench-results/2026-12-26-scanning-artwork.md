# Scanning and preparing artwork while browsing

On December 26, 2026, a reader repeatedly requested the same 48 movies by
title while the scanner walked a local library. The reader calls
`Catalog::library_works` with full access. Times cover the server work in
that call, excluding HTTP and browser rendering. The machine was shared,
so the timings include other activity.

## How to repeat the run

The benchmark commit, `4ef5dc308` (the code at `2464bd4f7` with the test
added), isn't on `main`: pull request #1044 was squashed. Fetch it from
the pull request:

```sh
git fetch origin refs/pull/1044/head
```

From the repository root, run this on `4ef5dc308`, then on `f58a5f73e`,
the commit on `main` with the changes. Use the pinned Rust toolchain. The
runs here used macOS on ARM64, a local disk and three Cargo build jobs.

```sh
CARGO_BUILD_JOBS=3 CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  cargo test --locked --release -p scan --test it browsing_during_scans -- --ignored --nocapture
```

Each run starts with a fresh temporary database and 512 folders, each
with a different 4 KiB synthetic movie file. After the initial scan the
test times nine unchanged walks, adds a different 780 by 1170 JPEG poster
to each of 12 folders, times the walk that takes them and waits for the
24 card images, then times nine more unchanged walks. It uses two runtime
workers and a two-thread picture pool. The scan clock keeps files settled.
A separate clock measures elapsed time.

The test checks the scan counts, compares every page with the original
page including order and total, and compares each cached card with a
fresh resize of the same original, byte for byte. Only background work
can supply the cached images. The reader starts its timer just after
spawning the scan task. The time through the last card includes checking
the catalog and cache, polling misses every two milliseconds and
finishing the page in progress.

## Results

I ran the benchmark commit (A) and final change (B) in the order
A B B A A B B A A B, with a fresh fixture per run. Walk times are medians
of 45 walks per build for each unchanged library and five for the walk
adding posters. The time through the last card and the 95th percentile
of page time are medians of the five runs. All checks passed in both
builds.

| Work | Before (ms) | After (ms) |
| --- | ---: | ---: |
| Repeat walk without sidecars | 67.66 | 52.52 |
| Walk adding posters | 188.51 | 161.73 |
| Walk adding posters through the last card | 448.28 | 436.29 |
| Repeat walk with posters | 63.26 | 59.92 |
| Page p95 during walks without sidecars | 1.77 | 2.23 |
| Page p95 while adding posters and preparing cards | 2.18 | 1.50 |
| Page p95 during walks with posters | 1.81 | 1.79 |

Walks without sidecars took 22% less time and walks adding posters took
14% less. Page times varied in both directions. For example, page p95
during poster import ranged from 1.34 to 2.66 ms before and 1.34 to
3.30 ms after. These runs don't establish a consistent change in browse
latency or predict performance on network storage.

Two earlier comparisons used the same workload before the scanner
started borrowing folder names from the listing. Both showed faster
walks without sidecars and faster poster imports. Page p95 during
import rose from 11.32 to 15.58 ms during concurrent builds and tests,
then fell from 3.06 to 2.04 ms after this checkout's checks finished.
The final comparison above ran separately from this checkout's builds
and tests.

## Work avoided

For these 512 single-file folders, checking which files can share folder
sidecars used to call `parse_movie` twice per file, once for NFOs and once
for pictures. It now takes zero calls for that check. A folder with multiple files still needs
their titles and years compared until two differ.

The test reports 1,213,304 bytes of original JPEG data. With two new
widths per poster, the old preparation loop copied each original once
for the first width. Both widths now share the bytes, removing those
1,213,304 bytes of copying on successful resizes. These counts follow
from the fixture and code paths. Each width still decodes and resizes
the original independently and keeps its own turn in the pool.
