# Library pages across commits, 2026-12-27

PERF26, part of #1071. Both builds use local synthetic data on the same
Apple silicon Mac, macOS 27.2.1, Rust 1.99.1 and Python 3.15.2. The
baseline at `43d51f819` adds the benchmark to `25caa7f1c`. The candidate
at `ae3db85cf` changes the library freshness check. After a squash, use
`25caa7f1c` with just the benchmark fixture and Python runner from
the pull request, then its squash on main.

At 50,000 shows the next page after recording session activity went
from 127 to 0.082 ms for all visible shows and from 173 to 0.065 ms for
Started. An account rename gave a similar result. A scan in another
library still forced a full read. The cold page cost up to 1.84 ms more
and peak memory rose by at most 0.30 MiB in the paging workload.

## Repeat the measurements

From the repository root on each revision, set `build=before` for the
baseline and `build=after` for the candidate. Use a local disk. The
operating system's file cache can be warm. The tables use the saved
release binaries run again on fresh databases after the build and
repository checks finished. The first trial overlapped compilation.

```sh
for mode in writes filtered refresh; do
  CARGO_BUILD_JOBS=6 python3 tools/library-bench.py run --"$mode" > "/tmp/$mode-$build.json"
done
# After both builds
for mode in writes filtered refresh; do
  python3 tools/library-bench.py compare "/tmp/$mode-before.json" "/tmp/$mode-after.json"
done
```

## Paging

[Paging across commits](README.md#paging-across-commits) uses a restricted
profile, ascending title order, saved watch states and 60 titles per page.
Every read checks the keys in order, offset, total and all 27 counts.
Each cell gives before / after in milliseconds, except for peak resident
memory in MiB. The cold page includes opening the observer and, on the
candidate, installing temporary triggers. Other page and commit times
are the median of the next five sequences. CPU includes all threads.

Raw samples [before](2026-12-27-library-writes-before.json) and [after](2026-12-27-library-writes-after.json).

| Shows | Cold wall | Control wall | After session wall | After session CPU | After scan wall | Peak MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 1000, all | 6.677 / 6.872 | 0.022 / 0.017 | 2.617 / 0.069 | 2.93 / 0.074 | 2.626 / 2.577 | 13.55 / 13.84 |
| 1000, Started | 7.145 / 7.563 | 0.022 / 0.018 | 3.347 / 0.067 | 3.473 / 0.07 | 3.356 / 3.263 | 13.98 / 14.23 |
| 10000, all | 29.766 / 30.213 | 0.02 / 0.02 | 25.074 / 0.069 | 27.931 / 0.072 | 25.079 / 25.19 | 21.23 / 21.45 |
| 10000, Started | 37.889 / 38.615 | 0.018 / 0.015 | 33.233 / 0.078 | 34.197 / 0.081 | 33.227 / 33.29 | 24.08 / 24.28 |
| 50000, all | 132.434 / 134.266 | 0.019 / 0.021 | 127.115 / 0.082 | 141.504 / 0.088 | 127.343 / 129.484 | 33.64 / 33.8 |
| 50000, Started | 177.694 / 178.475 | 0.015 / 0.02 | 173.101 / 0.065 | 177.891 / 0.065 | 173.14 / 173.522 | 31.02 / 31.31 |

### Write costs

The session update writes one row. The scan adds 75 movies and their
library entries. Across these cases the largest increase in median wall
time was 0.008 ms for a session commit and 0.059 ms for a scan commit.
Some measurements fell. These small differences include scheduling and
disk variation.

| Shows | Session wall | Session CPU | Scan wall | Scan CPU |
|---:|---:|---:|---:|---:|
| 1000, all | 0.062 / 0.044 | 0.064 / 0.046 | 1.347 / 1.318 | 1.352 / 1.318 |
| 1000, Started | 0.05 / 0.038 | 0.053 / 0.039 | 1.364 / 1.295 | 1.37 / 1.295 |
| 10000, all | 0.07 / 0.071 | 0.071 / 0.073 | 1.376 / 1.382 | 1.377 / 1.384 |
| 10000, Started | 0.07 / 0.074 | 0.071 / 0.075 | 1.365 / 1.424 | 1.366 / 1.425 |
| 50000, all | 0.088 / 0.096 | 0.089 / 0.097 | 1.491 / 1.491 | 1.495 / 1.492 |
| 50000, Started | 0.087 / 0.086 | 0.087 / 0.087 | 1.502 / 1.454 | 1.506 / 1.455 |

## A second unrelated write and overlapping reads

[Filtered pages](README.md#filtered-pages-and-overlapping-requests)
[before](2026-12-27-library-writes-filtered-before.json) and [after](2026-12-27-library-writes-filtered-after.json).
The serial case reads Started after a scan,
after an account rename and again with no change. The overlap case times
four simultaneous reads together. Times are wall milliseconds unless labeled CPU.

| Shows | After scan | After rename | Again |
|---:|---:|---:|---:|
| 1000 | 3.258 / 3.257 | 3.259 / 0.064 | 0.014 / 0.027 |
| 10000 | 33.251 / 33.211 | 33.234 / 0.072 | 0.02 / 0.028 |
| 50000 | 173.517 / 174.996 | 174.322 / 0.086 | 0.03 / 0.024 |

| Shows | Four warm | Four after scan | Four after scan CPU |
|---:|---:|---:|---:|
| 1000 | 0.068 / 0.065 | 3.252 / 3.292 | 3.381 / 3.405 |
| 10000 | 0.069 / 0.065 | 33.473 / 33.362 | 34.517 / 34.391 |
| 50000 | 0.062 / 0.06 | 173.883 / 174.388 | 178.839 / 179.345 |

## Bulk writes

[Watch reads and upkeep](README.md#watch-reads-and-upkeep)
[before](2026-12-27-library-writes-refresh-before.json) and [after](2026-12-27-library-writes-refresh-after.json).
Each change and upkeep pass runs once per size. Times are wall
milliseconds. The initial pass fills the restricted profile's watch
states. The scan removes one episode from every tenth show. The last pass below
repairs that profile's states after the scan.

| Shows | Initial pass | Resume | Remove | Repair |
|---:|---:|---:|---:|---:|
| 1000 | 13.998 / 13.052 | 0.441 / 0.453 | 4.301 / 3.047 | 2.236 / 2.061 |
| 10000 | 158.576 / 148.708 | 0.39 / 0.386 | 52.711 / 48.717 | 36.777 / 32.765 |
| 50000 | 991.931 / 788.084 | 0.511 / 0.44 | 436.299 / 334.361 | 221.857 / 192.293 |

The large baseline varied considerably. I repeated the refresh run in
reverse order, [candidate](2026-12-27-library-writes-repeat-after.json)
then [baseline](2026-12-27-library-writes-repeat-before.json). At
50,000 shows the initial pass took 807 / 799 ms, removal 343 / 345 ms
and repair 195 / 192 ms, still listed as before / after. The daily
restricted check took 949 / 964 ms. The two runs do not establish a
speedup for bulk writes.

## What changes

The catalog keeps its two slots and their shared 8 MiB limit, including
requested counts. The limit excludes in-flight work, SQLite and allocator
overhead. A page still checks the database-wide version before reading
keys. If it changed, the catalog tries to use the idle writer. On that
connection SQLite's data version changes for other writers. A temporary
marker row survives only if no local transaction touched any table
behind the listing. Rolling back restores the row. No migration or
persistent index is needed.

Checking whole tables costs a rebuild even for the scan here. A file
in another library can change whether a show is available, and episodes
in a shared file can hide one another. A watch update also invalidates
the unfiltered order. Any outside commit, schema change, busy writer
after a commit or failed check costs a fresh read. Collections still
use the database-wide version alone.

SQLx returns the connection on a separate task. In an initial trial,
asking for the next page immediately after commit usually found the
writer busy. The server now gives that task one turn to start before
checking the observer. It never waits for a transaction to finish.
These measurements don't predict hit rates under competing writers.
They exclude HTTP, card details, rendering, file discovery and probing.

## Final check after the busy writer fix

A page can read the database version while the writer is busy. If the
writer then commits between the next version check and the installation
of the temporary marker, the marker alone misses that change. At
`128694222` the server checks the version again when it starts tracking.
A regression test places a commit in that gap.

The [final run](2026-12-27-library-writes-final.json) repeated `--writes`
against the same baseline. After a session update, the median time for
the next page at 50,000 shows fell from 127.115 to 0.072 ms for all shows
and from 173.101 to 0.086 ms for Started. The unfiltered cold page took
136.403 ms, up from 132.434 ms. After a scan the same listing still needed
a full read, taking 130.525 ms, up from 127.343 ms. Across all six cases
peak memory grew by at most 0.22 MiB. The measurements use an idle writer
and do not predict how often a busy server can reuse an order.
