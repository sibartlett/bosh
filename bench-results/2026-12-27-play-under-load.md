# Starting playback during a scan, 2026-12-27

For #1080, PERF32. During a first scan with two readers browsing,
the Play request's p95 fell 16% and the first correct frame's p95
fell 12%. All three paired trials had shorter p95 grouping transactions
and faster scan completion. Device wait p95 fell in two trials and rose
by 1.7 ms in the first.
See the [baseline](2026-12-27-play-under-load-before.json) and
[candidate](2026-12-27-play-under-load-after.json) samples.

## Results

Times in milliseconds. Each pair gives p50 / p95.

| Combined workload | Before | After |
|---|---:|---:|
| Scan holding the writer | 257.3 / 318.6 | 230.1 / 283.2 |
| Device waiting for the writer | 115.0 / 244.9 | 62.9 / 205.0 |
| Play decision | 122.4 / 250.1 | 68.0 / 209.5 |
| First correct frame | 161.6 / 287.2 | 108.6 / 252.0 |
| Browse page | 7.1 / 21.1 | 8.2 / 20.2 |

The median browse took 1.1 ms longer. Browse p99 rose from 24.9 to
25.6 ms. Peak sampled server memory rose 12.8 MiB and the server used
0.07 more CPU seconds during the window. By the end of that window it
had committed 600 more files. Through scan completion it used 2.21
fewer CPU seconds. These samples don't separate cache growth from other
memory use. I kept the batch size at 150. Even smaller batches
[in earlier trials](2026-12-27-writer.md#what-to-change) cost more
on the median page.

| Work | Build | CPU s | Peak MiB | Files at 7.2 / 14.4 s | Files/s | Finish s | Total CPU s |
|---|---|---:|---:|---:|---:|---:|---:|
| Combined | Before | 20.43 | 184.7 | 2,850 / 5,850 | 406 | 22.10 | 29.25 |
| Combined | After | 20.50 | 197.5 | 3,000 / 6,450 | 448 | 20.28 | 27.04 |
| Scan | Before | 16.56 | 161.1 | 3,300 / 6,900 | 479 | 19.86 | 22.80 |
| Scan | After | 16.65 | 164.6 | 3,750 / 7,650 | 531 | 18.04 | 20.65 |
| Playback | Before | 2.58 | 168.3 | – | – | – | – |
| Playback | After | 2.58 | 171.0 | – | – | – | – |
| Browse | Before | 2.31 | 145.5 | – | – | – | – |
| Browse | After | 2.17 | 146.8 | – | – | – | – |

With playback alone, Play took 7.7 / 9.4 ms before and 7.7 / 9.8 ms
after. The first frame took 48.6 / 82.3 ms before and 45.5 / 82.7 ms
after. Browsing alone took 13.8 / 18.0 ms before and 13.4 / 16.7 ms
after. A start can land anywhere in a transaction. In the combined
trials, first-frame p50 ranged from 92 to 165 ms before and 92 to 177 ms
after. These are local measurements, not timing requirements.

The [first candidate](2026-12-27-play-under-load-first.json) checked for
known files across the whole batch. Its combined p95 was 216 ms for the writer
wait, 221 ms for Play and 262 ms for the frame. Browse took 7.4 / 19.2 ms,
peak memory reached 196 MiB, and the scan finished in 20.08 seconds.
The final code checks each group so a known file in another group
doesn't force an extra query. Both versions skip the same statements
on this all-new fixture. The difference between them illustrates run
variation. It doesn't measure the benefit on a mixed batch.

## Correctness

Each build served 1,440 pages in order and 144 direct starts, with one
device write per start. The browser read the chosen stream and showed
the expected visible red mark at the requested position, then advanced.
There were no errors or stalls in the samples. Observation continued
for only 120 ms after each frame sample. The maximum delay starting
a scheduled play was 8.1 ms before and 12.1 ms after. All six scans per
build advanced in both halves of the window and finished with all
9,600 paths, titles and reachable copies and no foreign key violations.

The [API test](../crates/api/tests/it/play.rs) holds the writer,
cancels a waiting Play and checks the next start's name and request
time, the first report and a failed repeat. The [catalog test](../crates/catalog/tests/it/splits.rs)
checks that a new copy found by fingerprint gets the right edition
and change number. The [scan tests](../crates/scan/tests/it/scan.rs)
cover stopping and resuming between batches, stacks, ratings and
failure after partial progress. The [session tests](../crates/playback/tests/it/play.rs)
cover concurrent viewers, separate names for profiles sharing a device
ID, overlapping sessions, limits, History visibility and recovery after
shutdown.

## Why Play still writes the device

[Play](../crates/api/src/play.rs) reads the account's chosen name and
[describes the browser](../crates/api/src/history.rs) before starting a session.
Even a repeat with the same name refreshes `seen`, which [pruning](../crates/playback/src/history.rs)
uses. Even a well-formed request for a missing work updates the device.
When a device write fails, Play logs the failure and still tries to start.
Skipping unchanged names would lose timestamps. Writing after the answer
could race the first report, another play on that device or shutdown.
Folding it into the first report would miss requests that never play.
I ruled these out by tracing the writes, before benchmarking.

The wait is almost all inside scan grouping. Across 72 combined starts on
the baseline, 53 requested the writer during grouping. Of 7.34 seconds
waiting, 7.31 overlapped grouping. On the candidate 58 starts hit
grouping, with 6.47 of 6.51 seconds waiting in it. To measure the overlap,
intersect each device wait from request through acquisition with every
scan interval from acquisition through commit on the same server clock.

[Grouping](../crates/catalog/src/scanned.rs) can skip six statements for
each new movie here, 57,600 per scan.

- A new file already has the fingerprint and size just inserted. A known
  file still reads its stored fingerprint, even after a move.
- A new copy has its edition, edition key and change number from the
  insert, and no prior parts. Skip reading and rewriting its edition,
  updating its change number and reading its parts. A new file can join
  an existing copy, which still gets all four steps where applicable.
- A group without known files has no former titles to transfer labels
  or dates from. Still record every file for later moves.

The [150-file or 15-second trigger](../specs/scanning.md#a-files-way-in)
and transaction boundaries stay the same. A whole stack can exceed the
trigger. Each batch still commits its ratings with its copies.

## Repeating the comparison

Use the [playback setup](README.md#playback-to-first-frame) and
[writer measurements](README.md#browsing-and-playback-during-a-scan)
on a quiet machine. From the root of clean checkouts of `7efa7c66a`
and `b89722590` (also `366a2f8fc` for the first candidate), use identical
production web assets. Run the following in each checkout, saving
standard output separately. The only changes to
the runner are a larger library to keep the faster scan active throughout
the window, and its workload name.

```sh
git apply tools/contention-writers.patch
CARGO_BUILD_JOBS=3 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -p bosh -p transcoder --bins
git apply -R tools/contention-writers.patch
sed -e 's/const files = 7800;/const files = 9600;/' -e 's/contention-v2-/contention-v2-9600-/' tools/contention.mjs > tools/contention-large.mjs
node tools/contention-large.mjs --writers
rm tools/contention-large.mjs
```

The probes run in both debug builds. Rebuild without the patch to remove
them. Each run uses a fresh loopback server, temporary account and database
per trial. Four browser contexts share one sign-in. Each combined trial
schedules 24 direct starts of one synthetic clip and two readers of a
separate 2,600-title library during a first scan. The same schedules run
alone as controls. The 14.4-second window includes 240 page requests
when browsing. Sample server CPU and resident memory every 300 ms.
Completion includes polling at 200 ms intervals.

On each trial sort the 24 values and take the 12th and 23rd for p50
and p95. For the decision use `answer_ms - request_ms` per play.
For the first correct frame use `frame_ms` from click to expected display.
Writer intervals are in microseconds. Use the same nearest-rank rule
for each set of transactions and pages. Each table entry is the median
of the three trial values.

All three runs used local storage on macOS 27.2.1, ARM64, ten available
processors, Rust 1.99.1, Bun 1.4.4, Node 22.23.1, Chromium 159.0.8154.6
and FFmpeg 9.0.2. Runs were serialized away from builds. Trial order was
fixed and the OS file cache could be warm. This measures direct starts
during a first scan. It doesn't measure conversion, long playback, remote
storage, concurrent scans, release builds or unusually large stacks.
