# Three viewers during a first scan, 2026-12-27

For #1080, PERF38. On merged main both conversions and the direct play
kept up with 24 frames/s while two readers browsed and a scan added
437 files/s. Starting took longer and the scan finished 2.82 seconds
later than on its own. No viewer stalled. The server retained memory
after scanning, much as it did with a scan alone. The higher peak from
PERF32 didn't repeat in the short-start comparison below.

Keep the runtime unchanged. The measurements show a cost at startup
but no loss of progress, continued growth after the work or new cause
that would justify changing the writer or the playback policy.

## Playback and browsing

[Raw samples](2026-12-27-multi-user.json) from the
[24-second workload](README.md#sustained-playback-during-a-scan).
For each viewer, pool its three starts in each mode. Times in milliseconds
are nearest-rank p50 / p95, so p95 here is the slowest start. Play is
`answer_ms - request_ms`. First frame and motion are from the click to
the first correct picture and to a frame callback at least 250 ms into
the movie. The last column is the range of positions before Stop.

| Viewer | Work | Play | First frame | Motion | Position s |
|---|---|---:|---:|---:|---:|
| First conversion | Playback | 12.6 / 12.9 | 1203 / 1221 | 1493 / 1509 | 21.63–21.65 |
| First conversion | Combined | 229.4 / 245.7 | 1406 / 1459 | 1693 / 1746 | 21.41–21.67 |
| Second conversion | Playback | 9.9 / 10.0 | 1368 / 1406 | 1662 / 1729 | 21.10–21.21 |
| Second conversion | Combined | 233.0 / 243.5 | 1561 / 1622 | 1878 / 1929 | 20.89–21.07 |
| Direct | Playback | 8.2 / 9.1 | 83 / 84 | 395 / 395 | 22.04 |
| Direct | Combined | 12.5 / 278.5 | 84 / 475 | 395 / 778 | 21.64–22.05 |

Start order is fixed. The second conversion starts later and takes longer
even in the control. The slowest combined Play in each round took 279,
246 and 11 ms. A start can hit a scan write or miss it entirely. Don't
use these small samples to estimate how often a user will wait.

All 18 plays showed the right copy and mark at the requested position.
The MP4 stayed at 960×540 and both conversions delivered 854×480.
The server reported H.264 at a target of 1,808 kbps and copied stereo
AAC for every conversion. The longest conversion callback gap in each
play was before the first picture (719–777 ms from the playing event).
No later waiting event, wrong frame at startup, failed request or
replacement Play occurred. Across viewers, presented frame count
increased by 23.89–23.96 per second between first and last sampled
callbacks. History closed each profile's own play within 71 ms of the
video clock sampled just before Stop.

Each reader completed 200 correct pages per trial (8.33/s), including
every ID, title, count and offset. Each row pools 600 requests.
The longest scheduling delay was 49.3 ms alone and 20.1 ms combined.

| Reader | Work | p50 ms | p95 ms | p99 ms |
|---|---|---:|---:|---:|
| A | Browse | 15.9 | 18.9 | 20.0 |
| A | Combined | 6.6 | 19.1 | 24.3 |
| N | Browse | 15.7 | 18.8 | 20.3 |
| N | Combined | 6.6 | 19.0 | 24.1 |

The median page was faster under load while the slowest pages took
longer. The measurements don't establish why. All six scans advanced
in each quarter, finished with exactly 15,600 paths and titles, one
reachable copy each and no foreign key violations. Alone, the scan
committed 500 files/s, left 3,600 unfinished at 24 s and finished in
31.01 s. Together, 437 files/s, 5,100 unfinished and 33.83 s.

## Process costs

Values here and for scan progress are medians of three trial values.
Times are CPU seconds and peaks are sampled resident memory (RSS)
in MiB over the first 24 seconds. FFmpeg is the sum of the two workers,
sampled together. The transcoder column excludes them.

| Work | Server CPU / peak | Transcoder CPU / peak | FFmpeg CPU / peak |
|---|---:|---:|---:|
| Browse | 4.18 / 163.7 | 0.01 / 21.0 | 0 / 0 |
| Playback | 0.22 / 159.7 | 0.06 / 24.6 | 11.85 / 129.6 |
| Scan | 28.28 / 189.1 | 0.00 / 21.1 | 0 / 0 |
| Combined | 30.62 / 194.9 | 0.06 / 22.5 | 11.24 / 131.0 |

Combined, from the first sample. Subtract the initial CPU counters
before taking medians. Both FFmpeg children used CPU in every one-second
interval ending at seconds 4 through 24 in all six trials with playback.
Their CPU use fell after the initial burst. Each was gone by the first
sample after stopping and checking the inventory.

| Elapsed s | Files | Server CPU / MiB | Transcoder CPU / MiB | FFmpeg CPU / MiB |
|---|---:|---:|---:|---:|
| 0 | 0 | 0 / 156.8 | 0 / 21.0 | 0 / 0 |
| 6 | 2,400 | 7.74 / 173.8 | 0.03 / 22.5 | 3.02 / 129.7 |
| 12 | 5,100 | 15.29 / 180.9 | 0.04 / 22.5 | 7.19 / 130.7 |
| 18 | 7,800 | 22.87 / 188.1 | 0.05 / 22.5 | 10.26 / 121.0 |
| 24 | 10,500 | 30.62 / 194.9 | 0.06 / 22.5 | 11.24 / 121.1 |
| 33.89 | 15,600 | 42.34 / 211.5 | 0.07 / 22.6 | 11.24 / 0 |
| 44.08 | 15,600 | 42.40 / 210.8 | 0.07 / 22.6 | 11.24 / 0 |

The peak in the table of costs stops at 24 seconds. RSS continued
rising as the scan finished. Scan alone took 36.70 server CPU seconds
through completion and left 203.7 MiB resident after inventory checks,
203.3 ten seconds later. Playback alone left 162.1 MiB after ten seconds.
In each combined trial, server RSS fell 0.5–0.6 MiB over those ten
seconds. This rules out neither slow growth nor growth across repeated
scans. Follow-up probing was paused and the server still held the
larger catalog.

## Does PERF32's higher peak persist?

The 12.8 MiB difference from [PERF32](2026-12-27-play-under-load.md)
didn't repeat on merged main. The original difference was already present
at equal file counts. The extra files at the end of the window don't by
themselves explain it. Resident memory includes allocator and database
caches. These runs don't separate them or establish what changed.

| Short direct starts during a scan | Start MiB | 3,000 files | 5,400 files | Peak MiB | Files at 14.4 s | First frame p95 ms |
|---|---:|---:|---:|---:|---:|---:|
| [PERF32 before](2026-12-27-play-under-load-before.json) | 152.3 | 178.2 | 184.7 | 184.7 | 5,850 | 287.2 |
| [PERF32 after](2026-12-27-play-under-load-after.json) | 154.9 | 189.6 | 197.2 | 197.5 | 6,450 | 252.0 |
| [Merged, writer times collected](2026-12-27-multi-user-writers.json) | 154.7 | 178.6 | 185.7 | 185.8 | 6,300 | 259.6 |
| [Merged, writer times ignored](2026-12-27-multi-user-short.json) | 153.9 | 180.1 | 186.6 | 186.7 | 6,150 | 253.4 |

Each value is the median of three combined trials. Read RSS at the first
sample with the indicated number of committed files. Each trial has 24
short starts, 240 page reads and a 9,600-file scan. All six new scans
finished with the right inventory and no failed plays, stalls or incorrect
pages. The merged run collecting writer times still sees Play wait for
the writer (214 ms p95). Of 72 starts, 51 request the writer during
grouping. Intersecting device waits with grouping holds on the same
clock gives 6.55 of 6.58 seconds waiting inside grouping. The sustained
run has no such probes, so we can't attribute each of its delays.
The short-start scan finishes in 20.89 seconds, between
the earlier 22.10 and 20.28 seconds. Smaller transactions in the
[previous experiment](2026-12-27-writer.md#what-to-change) cost more
on typical page reads. These numbers give no new reason to change the
150-file batch. [Deferring the device write](2026-12-27-play-under-load.md#why-play-still-writes-the-device)
would also risk losing or reordering History updates.

## Conditions and limits

The web client and both debug binaries come from the merged build
`96016b1530758c162c7902f403a56a7f6956e6eb`. Local storage on macOS
27.2.1, ARM64, ten available processors, Rust 1.99.1, Bun 1.4.4,
Node 22.23.1, Chromium 159.0.8154.6 and FFmpeg 9.0.2. Runs took
turns, away from builds. The OS file cache can be warm.

All media and accounts are synthetic. Each viewer joins as a household
member. In a setup trial, invitations without household membership led to
the [expected refusal](../specs/casting.md#who-may-cast) of the player's
device lookup. Another setup trial assumed conversion kept the source's
dimensions. The [server's choice](../specs/playback.md#quality) for this
file is 480p. The runner checks both sizes and still rejects any HTTP error.

Each trial starts fresh. This measures a first scan on local disk,
two readers under one administrator and three viewers on loopback.
It doesn't predict hours of use, many scans in the same process,
other encoders, remote disks, large source frames or a release build.
Frame callbacks measure submission for display. GPU work and what a
physical screen shows aren't measured.

## Repeating the short starts

Use an otherwise clean checkout of `96016b153` with the [web build and tools](README.md#playback-to-first-frame).
From the repository root, repeat just the combined case from
[PERF32](2026-12-27-play-under-load.md#repeating-the-comparison).
The only schedule change is to leave out the intervening controls.

```sh
git apply tools/contention-writers.patch
CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -p bosh -p transcoder --bins
git apply -R tools/contention-writers.patch
sed -e 's/const files = 7800;/const files = 9600;/' -e 's/contention-v2-/contention-v2-9600-/' \
  -e 's/"combined", "browse", "playback", "scan"/"combined"/' tools/contention.mjs > tools/contention-large.mjs
node tools/contention-large.mjs > /tmp/short.json
node tools/contention-large.mjs --writers > /tmp/writers.json
rm tools/contention-large.mjs
CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -p bosh -p transcoder --bins
```

Both use the instrumented server. Only the second collects its timings. Require three
successful combined trials per command. For the sustained run use the rebuilt server
without probes and copy this change's `tools/benchmark-server.mjs`, `tools/contention.mjs`,
`tools/sustained.mjs`
and `tools/sustained.test.mjs` onto that same revision. Follow
[the sustained workload](README.md#sustained-playback-during-a-scan).
