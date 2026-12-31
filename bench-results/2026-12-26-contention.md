# Browsing and playback during a first scan, 2026-12-26

For #1046, PERF13. I ran the [baseline](2026-12-26-contention-before.json) at
`756b2076d` before changing the server, then the [candidate](2026-12-26-contention-after.json)
at `51649846a`. Both used the same Apple silicon Mac, ten available processors, local disk,
macOS 27.2.1, Rust 1.99.1, Bun 1.4.4, Node 22.23.1, Chromium 159.0.8154.6 and FFmpeg 9.0.2.
These are debug servers and production web builds. Follow [the setup and workload](README.md#browsing-and-playback-during-a-scan)
from the repository root. After building each revision, run

```sh
node tools/contention.mjs > /tmp/before.json
# Repeat on the candidate, writing /tmp/after.json.
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

The candidate, `51649846a`, isn't on `main`: pull request #1056 was squashed.
Fetch it from the pull request:

```sh
git fetch origin refs/pull/1056/head
```

## Where Play waited

The long wait was between the browser sending Play and receiving the decision.
The scan holds the single database writer while it groups a batch of files. For
each file it detaches the parts that belong to other scanned copies. With the
original query, SQLite's plan for the seeded database included `SCAN copies` to
list the eligible copies, even for a new file that had no parts to detach.
The [new query](../crates/catalog/src/scanned.rs) finds parts by file first
and checks their copies by primary key. The chosen copy and its followers
remain excluded, as do copies made outside scanning.

The scan still groups up to 200 new files at a time, subject to the same
[stack and time rules](../specs/scanning.md#a-files-way-in). No worker limits,
priorities, access checks or library cache rules changed. Each database commit
can still invalidate an unrelated library's saved order.

## What changed under load

These figures are medians across all three trials of each build, with each
percentile calculated within one trial. The comparison tool also prints the
first trial separately.

- **Play** to the first displayed frame at p95 fell from 685 to 336 ms.
  The 24 starts per trial put p95 at the second slowest start. How they
  line up with scan commits affects that number. Even the slowest candidate
  trial's p95 was below the fastest baseline trial's.
- **Browse** p99 fell from 36.0 to 27.9 ms. The median request went from
  6.3 to 6.6 ms. The p95 ranges overlap. The isolated page medians were
  slower than the combined medians on both builds. These runs don't explain
  that difference or establish a general improvement in browsing.
- **Scan** throughput rose from 236 to 389 files/s. In the same window the
  scanner committed 5,600 files instead of 3,400, leaving 2,200 instead of
  4,400. The full scan finished in 18.7 seconds instead of 34.6. These
  counts move in 200-file steps, about 14 files/s.
- **Cost** in the 14.4-second window went from 19.51 to 20.93 seconds of
  server CPU across threads, up 7% while processing 65% more files.
  Sampled peak RSS went from 194.5 to 195.6 MiB. Neither measurement
  covers the time after the window while the scan finished.

Without other work the scan also finished sooner, in 16.8 seconds instead
of 33.0. Its sampled peak rose from 153.2 to 160.3 MiB. Playback alone
went from 79.8 to 83.2 ms at p95. The remaining gap between playing alone
and playing during a scan is substantial. No evidence here covers remote
storage, conversion, long playback or the release build.

## Checks and trials

Each build checked 1,440 timed pages and 144 Play actions. All actions
finished within their windows. The runner began each browse request and
Play action within 16 ms of its schedule. Sampling with `ps` blocks the
runner briefly. It coincides with every fifth browse pair and can delay
those starts on both builds. In each combined trial the scan had committed
1,800 files before the change or 2,600–2,800 after it by halfway and kept
adding files through the second half. The p95 time from sending Play to
the answer went from 613–674 ms to 303–333 ms in those trials. Every scan
ended with all 7,800 expected titles and files. There were no stalls or
errors. Stalls here cover only the short observation after startup.

The table gives each trial's measurements. The first four rows for each
build are one sequence. Finish includes the time after the window. A dash
means that load was absent.

| Build | Trial | Work | CPU s | Peak MiB | Browse p50 / p95 / p99 ms | Frame p95 ms | Stalls | Errors | Files/s | Remaining | Finish s |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Before | 1 | combined | 19.51 | 194.5 | 6.4 / 23.5 / 36.0 | 685.3 | 0 | 0 | 236.1 | 4400 | 34.62 |
| Before | 1 | browse | 2.66 | 144.7 | 15.1 / 18.8 / 20.9 | – | – | 0 | – | – | – |
| Before | 1 | playback | 2.60 | 169.9 | – | 79.8 | 0 | 0 | – | – | – |
| Before | 1 | scan | 15.69 | 153.2 | – | – | – | 0 | 263.9 | 4000 | 32.79 |
| Before | 2 | combined | 19.50 | 194.9 | 6.2 / 22.3 / 36.1 | 711.3 | 0 | 0 | 236.1 | 4400 | 34.62 |
| Before | 2 | browse | 2.70 | 148.0 | 15.4 / 19.6 / 25.2 | – | – | 0 | – | – | – |
| Before | 2 | playback | 2.60 | 171.8 | – | 80.5 | 0 | 0 | – | – | – |
| Before | 2 | scan | 15.63 | 152.0 | – | – | – | 0 | 263.9 | 4000 | 32.99 |
| Before | 3 | combined | 19.53 | 193.4 | 6.3 / 22.1 / 34.3 | 658.2 | 0 | 0 | 236.1 | 4400 | 34.62 |
| Before | 3 | browse | 2.58 | 147.0 | 14.8 / 19.7 / 22.7 | – | – | 0 | – | – | – |
| Before | 3 | playback | 2.57 | 164.3 | – | 79.8 | 0 | 0 | – | – | – |
| Before | 3 | scan | 15.62 | 153.7 | – | – | – | 0 | 263.9 | 4000 | 32.99 |
| After | 1 | combined | 20.93 | 194.4 | 6.7 / 20.8 / 25.5 | 368.8 | 0 | 0 | 388.9 | 2200 | 18.67 |
| After | 1 | browse | 2.61 | 145.4 | 15.4 / 20.4 / 21.7 | – | – | 0 | – | – | – |
| After | 1 | playback | 2.61 | 167.9 | – | 83.2 | 0 | 0 | – | – | – |
| After | 1 | scan | 16.47 | 158.8 | – | – | – | 0 | 458.3 | 1200 | 16.83 |
| After | 2 | combined | 20.88 | 196.2 | 6.6 / 21.0 / 29.0 | 336.4 | 0 | 0 | 402.7 | 2000 | 18.66 |
| After | 2 | browse | 2.64 | 146.5 | 15.3 / 20.0 / 24.7 | – | – | 0 | – | – | – |
| After | 2 | playback | 2.60 | 169.4 | – | 83.7 | 0 | 0 | – | – | – |
| After | 2 | scan | 16.49 | 160.3 | – | – | – | 0 | 458.3 | 1200 | 16.83 |
| After | 3 | combined | 20.98 | 195.6 | 6.6 / 23.9 / 27.9 | 332.8 | 0 | 0 | 388.8 | 2200 | 18.87 |
| After | 3 | browse | 2.66 | 146.1 | 15.1 / 18.8 / 23.6 | – | – | 0 | – | – | – |
| After | 3 | playback | 2.62 | 168.6 | – | 83.2 | 0 | 0 | – | – | – |
| After | 3 | scan | 16.47 | 160.3 | – | – | – | 0 | 458.3 | 1200 | 16.83 |
