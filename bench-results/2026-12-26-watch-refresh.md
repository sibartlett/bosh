# Watch reads and upkeep after changes, 2026-12-26

For #1046, PERF8. The [baseline](2026-12-26-watch-refresh-before.json) at `ae80c700a` adds
the workload to `c2461f755` with no production changes. The
[candidate](2026-12-26-watch-refresh-after.json) at `6833cc17f` uses the same combined read
as the baseline. Both ran on the same Apple silicon Mac with local storage, Rust 1.99.1
and Python 3.15.2.

Follow [Watch reads and upkeep](README.md#watch-reads-and-upkeep) from the repository root.
Run the first command on the baseline and the others on the candidate.

```sh
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run --refresh > /tmp/before.json
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run --refresh > /tmp/after.json
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

Neither `ae80c700a` nor `6833cc17f` is on `main`: pull request #1050 was squashed.
Fetch them from the pull request:

```sh
git fetch origin refs/pull/1050/head
```

All 180 reads per revision matched the expected page of 60, order, total, position,
keys and 27 jump counts. Each row gives the median CPU and wall milliseconds for
a read over five warm calls, then CPU milliseconds for the single upkeep pass.
The samples include the first read and upkeep wall time too.

| Shows | Profile | Stage | CPU before | CPU after | Change | Wall before | Wall after | Upkeep before | Upkeep after |
|---:|---|---|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | Unrestricted | Missing | 7.7 | 7.4 | -4.0% | 7.5 | 7.3 | 11.6 | 11.0 |
| 1,000 | Unrestricted | Play | 2.4 | 2.0 | -17.0% | 2.3 | 1.9 | 1.2 | 1.1 |
| 1,000 | Unrestricted | Scan | 2.7 | 2.3 | -14.9% | 2.6 | 2.3 | 1.6 | 1.5 |
| 1,000 | Unrestricted | Aired | 3.0 | 2.6 | -14.6% | 2.9 | 2.5 | 1.9 | 1.8 |
| 1,000 | Unrestricted | Fresh | 2.4 | 2.0 | -16.7% | 2.3 | 1.9 | 0.4 | 0.4 |
| 1,000 | Restricted | Missing | 12.2 | 11.7 | -3.7% | 12.1 | 11.6 | 14.6 | 13.9 |
| 1,000 | Restricted | Play | 3.7 | 3.3 | -12.4% | 3.7 | 3.2 | 0.5 | 0.5 |
| 1,000 | Restricted | Scan | 4.6 | 4.1 | -11.1% | 4.6 | 4.1 | 2.2 | 2.1 |
| 1,000 | Restricted | Aired | 5.0 | 4.4 | -12.5% | 4.9 | 4.3 | 2.6 | 2.5 |
| 1,000 | Restricted | Fresh | 3.7 | 3.2 | -12.5% | 3.6 | 3.2 | 0.5 | 0.4 |
| 10,000 | Unrestricted | Missing | 81.5 | 81.2 | -0.3% | 80.4 | 80.0 | 195.7 | 111.5 |
| 10,000 | Unrestricted | Play | 24.5 | 20.7 | -15.6% | 23.4 | 19.6 | 5.0 | 5.0 |
| 10,000 | Unrestricted | Scan | 31.6 | 28.1 | -11.0% | 30.6 | 27.1 | 28.9 | 22.1 |
| 10,000 | Unrestricted | Aired | 34.2 | 31.5 | -7.7% | 33.0 | 30.5 | 31.8 | 25.8 |
| 10,000 | Unrestricted | Fresh | 24.6 | 20.6 | -16.1% | 23.4 | 19.5 | 4.3 | 4.3 |
| 10,000 | Restricted | Missing | 125.9 | 125.8 | -0.1% | 125.1 | 124.9 | 246.9 | 155.4 |
| 10,000 | Restricted | Play | 37.6 | 33.6 | -10.6% | 36.7 | 32.8 | 4.4 | 4.6 |
| 10,000 | Restricted | Scan | 51.3 | 47.3 | -7.7% | 50.6 | 46.7 | 39.7 | 32.5 |
| 10,000 | Restricted | Aired | 54.0 | 49.5 | -8.4% | 53.1 | 48.6 | 43.0 | 36.5 |
| 10,000 | Restricted | Fresh | 37.5 | 33.4 | -10.8% | 36.6 | 32.6 | 4.4 | 4.4 |
| 50,000 | Unrestricted | Missing | 421.7 | 420.2 | -0.3% | 416.3 | 414.8 | 3169.4 | 587.0 |
| 50,000 | Unrestricted | Play | 139.2 | 118.0 | -15.2% | 133.7 | 112.5 | 25.5 | 25.4 |
| 50,000 | Unrestricted | Scan | 170.1 | 150.0 | -11.8% | 165.3 | 145.1 | 450.8 | 137.1 |
| 50,000 | Unrestricted | Aired | 184.4 | 164.5 | -10.8% | 179.1 | 158.9 | 478.8 | 164.6 |
| 50,000 | Unrestricted | Fresh | 139.1 | 119.4 | -14.2% | 133.8 | 113.9 | 24.9 | 24.6 |
| 50,000 | Restricted | Missing | 644.4 | 647.9 | +0.5% | 640.3 | 643.8 | 3599.1 | 822.5 |
| 50,000 | Restricted | Play | 205.6 | 184.7 | -10.2% | 201.5 | 180.3 | 26.5 | 26.8 |
| 50,000 | Restricted | Scan | 265.5 | 244.3 | -8.0% | 261.9 | 240.6 | 522.5 | 192.0 |
| 50,000 | Restricted | Aired | 282.1 | 259.7 | -7.9% | 278.0 | 255.4 | 555.5 | 209.4 |
| 50,000 | Restricted | Fresh | 206.1 | 184.4 | -10.5% | 201.8 | 180.0 | 26.3 | 26.4 |

## Writes and memory

Both runs replaced the same number of states in each profile. In order, that was
all shows, one show for the viewer who played and none for the other, 10% for
each of Scan and Aired, then none. A missing row needs an insert. An expired
row needs a delete and an insert. The queries still issue the same deletes and
inserts in the same batches. Reads never save a result. The triggers, resume
write and scan transaction are unchanged.

The table gives process peak resident memory in MiB for the entire sequence,
then CPU milliseconds for the single resume write and removal transaction.
These single samples can show a large change, but small differences are noisy.

| Shows | Peak before | Peak after | Resume before | Resume after | Removal before | Removal after |
|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | 22.97 | 22.78 | 0.366 | 0.458 | 3.165 | 3.002 |
| 10,000 | 86.22 | 85.72 | 0.357 | 0.365 | 44.056 | 45.095 |
| 50,000 | 181.16 | 181.88 | 0.411 | 0.435 | 300.043 | 300.26 |

## What changed

At 50,000 shows, warm reads used 10–15% less CPU after playback and 8–12% less
after the scan. Each query looks up saved states once and uses a missing count
to pick the shows to calculate. This saves building and searching a second set
of IDs. With every state missing the two large cases were within 1% of baseline.
The query still has to count every visible episode in that case.

Upkeep starts by looking for shows by kind. After its first batch it seeks past
the last show in the existing root index. This avoids checking and sorting the
remaining shows for every batch. At 50,000 shows, filling the empty table used
77–81% less CPU and refilling after the scan used 63–70% less. The single play
and idle checks still examine the shows once. On a mixed library the index can
pass over unrelated works between shows on later batches. This fixture has
only shows, seasons and episodes.

The workload measures catalog calls on synthetic data. It fixes the number of
reads before upkeep, so faster upkeep cannot reduce it. In use, readers still
count missing or stale shows until upkeep reaches them. The five-minute schedule
is unchanged. These samples do not measure overlapping requests, scan throughput
or time to playback.
