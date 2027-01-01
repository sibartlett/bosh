# Library grid and jump counts in one read, 2026-12-26

For #1046, PERF7. The [baseline samples](2026-12-26-library-reuse-before.json) at `b85ca7f8b`
and [combined samples](2026-12-26-library-reuse-after.json) at `686cb0034` used the same
Apple silicon Mac, local disk, Rust 1.99.1 and Python 3.15.2. The [original PERF14
baseline](2026-12-26-library.md) remains available.

Follow [Library regressions](README.md#library-regressions) from the repository root.
Run the first command at the baseline and the next two with the combined read.

```sh
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run > /tmp/before.json
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run > /tmp/after.json
python3 tools/library-bench.py compare --combined /tmp/before.json /tmp/after.json
```

The combined read, `686cb0034`, isn't on `main`: pull request #1049 was squashed.
Fetch it from the pull request:

```sh
git fetch origin refs/pull/1049/head
```

Each revision checked all 72 sequences against the same expected pages, cursor keys,
positions, totals and 27 jump counts. The table shows median CPU and wall milliseconds
for a Started page of 60 shows and its counts over five warm runs. Peak resident memory
in MiB covers the entire reader process, including unfiltered paging. The samples also
include the first sequence with fresh readers and each unfiltered call.

| Shows | Profile | States | CPU before | CPU after | Change | Wall before | Wall after | Peak before | Peak after |
|---:|---|---|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | Unrestricted | Missing | 14.7 | 7.5 | -48.8% | 14.5 | 7.4 | 15.8 | 13.1 |
| 1,000 | Restricted | Missing | 23.3 | 11.9 | -49.1% | 23.1 | 11.8 | 16.2 | 13.3 |
| 1,000 | Unrestricted | Populated | 4.6 | 2.3 | -49.2% | 4.4 | 2.2 | 13.5 | 11.5 |
| 1,000 | Restricted | Populated | 7.2 | 3.7 | -47.8% | 7.1 | 3.6 | 14.0 | 14.2 |
| 10,000 | Unrestricted | Missing | 162.7 | 84.4 | -48.1% | 160.4 | 83.3 | 29.3 | 29.9 |
| 10,000 | Restricted | Missing | 249.3 | 130.1 | -47.8% | 247.4 | 129.3 | 27.6 | 27.8 |
| 10,000 | Unrestricted | Populated | 48.3 | 24.7 | -48.9% | 45.9 | 23.6 | 21.3 | 22.1 |
| 10,000 | Restricted | Populated | 74.5 | 38.9 | -47.8% | 72.6 | 37.8 | 23.3 | 23.7 |
| 50,000 | Unrestricted | Missing | 875.2 | 433.1 | -50.5% | 864.9 | 427.9 | 71.1 | 71.1 |
| 50,000 | Restricted | Missing | 1,333.1 | 668.2 | -49.9% | 1,326.2 | 664.2 | 62.5 | 60.6 |
| 50,000 | Unrestricted | Populated | 287.4 | 142.3 | -50.5% | 275.3 | 136.8 | 39.7 | 40.6 |
| 50,000 | Restricted | Populated | 427.0 | 215.6 | -49.5% | 419.4 | 211.1 | 37.6 | 36.6 |

The combined call used 47.8% to 50.5% less median CPU. The baseline sums two sequential
catalog reads within each sample. The client used to send the requests in parallel, so
the wall times here do not predict the change in time to see the grid. The client asks
for 100 titles. The benchmark keeps the baseline's 60 and excludes card details, HTTP
and rendering.

Peak memory moved in both directions. The largest increase was under 1 MiB.
Unfiltered paging still reads and sorts the whole set. At 50,000 shows the median CPU
changes for those four calls ranged from −3.2% to +3.3%. The reader can start them with
different SQLite caches after one filtered read instead of two.
