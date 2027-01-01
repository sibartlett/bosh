# Bench results

Results of runs on real machines: the hand checks in
[specs/hand-checks.md](../specs/hand-checks.md), and measurements such as
iroh's.

A hand-check run is one file per machine and day, named
`<date>-<platform>.md` (`2026-12-01-synology.md`, `2026-12-01-windows-arm64.md`);
a second run that day, after a fix, adds `-2`. Copy the template below.
Record no addresses, host names, user names or keys.

```markdown
# Hand checks: <platform>, <date>

- **Commit**: `<sha>` (<branch or pull request>)
- **Installed as**: <Docker image, release archive, Synology package, local build>
- **Machine**: <kind and model>, <system and version>, <processor>, <memory>
- **Media**: <disk, USB disk or share, and its file system>
- **Clients**: <app and version, browser and version>, if any

| Check | Result | Notes |
|---|---|---|
| SYN-2 | Pass | 412 folders, 412 watches |
| SYN-3 | Fail | The `.part` file was listed: #<issue> |
| SYN-4 | Not run | Snapshots off on this volume |

## Notes

What else was seen: times, warnings in the log, what a client showed.
```

## First impression timings

[tools/first-impression](../tools/first-impression/README.md) writes
`<date>-first-impression-<label>.md` here, with a `.json` beside it holding
every sample and the conditions it was taken in. Commit both: `run.py
compare` reads two JSON files, so a later version is compared with an
earlier one. The script records no addresses, user names or folder paths.

## Local video scans

The [runner](../tools/scan-bench.mjs) times discovery and cataloging on a release server.
See the [first measurements](2026-12-31-local-scans.md).
Use the same quiet Mac or Linux machine, local temporary disk with 6 GiB free for media and databases,
pinned Rust toolchain, Bun, Node 22.23 or later, Python 3.9+ and FFmpeg with libx264, AAC and lavfi.
Build from a clean checkout with no built-in service keys and the default Cargo target directory.
From the repository root on each revision, using the same runner and versions throughout, run

```sh
(cd site && bun install --frozen-lockfile)
(cd web && bun install --frozen-lockfile && bun run build)
node site/node_modules/playwright-core/cli.js install chromium
cargo build --locked --release -p bosh -p transcoder --bins
node --test tools/scan-fixture.test.mjs
node tools/scan-bench.mjs --smoke
node tools/scan-bench.mjs > /tmp/before.json
# Repeat on the candidate with /tmp/after.json, then compare.
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

The smoke run checks the same steps once with 250 and 500 files. A full run takes five first scans
of 10,000 files, each with a fresh server, account and database. It fills a separate server with
50,000 files once and requests five full rescans without changing anything. Compare reports the
median of five for each repeated case and the single 50,000-file first scan separately. Only a
complete run prints JSON to stdout. Progress goes to stderr.

To time probing on its own, put FFprobe on the server’s PATH alongside FFmpeg and run

```sh
node tools/scan-bench.mjs --probe --smoke
node tools/scan-bench.mjs --probe > /tmp/probe.json
```

Use the 500-file smoke run for quick comparisons. The [first probe measurements](2026-12-31-probing.md)
took about 32 seconds for 500 files and 54 minutes for 50,000.

The runner imports 50,000 files once (500 for smoke). It waits for scans to finish and the
managed transcoder to connect. It pauses further scans and leaves matching and seek
previews paused. It times resuming the queued probe jobs until the last result reaches
the catalog. This includes scheduling, reading the files with FFprobe and saving results.
It reports the first result, halfway point and total, polling every 250 ms (50 ms for smoke).
The CPU and memory figures cover only the server, excluding the transcoder and FFprobe.
It samples resident memory at the start and end and every ten seconds in between.

The runner checks that every file started without a probe and that no scan overlapped.
After timing, it checks the inventory again and expects a successful probe, H.264 video
at 320×180, one stereo AAC track and about three seconds on each file and its copy.
The run fails after two minutes without progress or two hours in total. Compare two
probe runs with the same comparison command as above. Run memory tests separately.

For the memory follow-up run `node tools/scan-bench.mjs --memory`. It runs the larger first
scan and 15 unchanged scans. It samples the server’s resident memory after each inventory
check, then every ten seconds for one minute without further requests. Compare shows the first
and last of each of those two series. With `--memory --smoke` it uses 500 files and 100 ms
between idle samples.

The [fixture](../tools/scan-fixture.mjs) makes one set of files per size in the temporary directory.
Each MP4 has three seconds of 320×180 H.264 video and silent stereo AAC, a numbered free box for
a unique fingerprint and a modification time in the past. A fifth are movies in individual folders.
The rest are episodes in show and season folders, two seasons of 20 episodes per show.
The files can be in the OS cache even on the first run. There are no sidecars.
The temporary server listens on loopback. Matching stays paused throughout. Only the probe run resumes probing.

- The timer starts just before requesting movies, then shows as soon as the first request returns.
  On first scans it includes adding the libraries.
  The runner polls every 50 ms, recording the first API response with 50 movies and stopping when
  both locations have recorded a new completed scan. Both library times are from the same start
  and include time in the queue and the polling delay. The scans can overlap.
- Files per second uses the entire interval. CPU time and sampled peak resident memory cover only
  the server process. The runner reads them with `ps` at both ends and about every half second.
  Short peaks can be missed and Linux can round CPU time to whole seconds. Database size counts
  SQLite pages, including free space, excluding the separate log and shared memory files.
- After timing, the runner checks API totals for movies and shows, folder availability, every path,
  fingerprint uniqueness, root title and year, episode placement, reachable copies and foreign keys
  in the database. Setup, fixture generation, these checks and cleanup are outside the timer.

## Library regressions

Use the same quiet Linux or macOS computer, local disk, Rust toolchain pinned by the checkout and Python 3.9+
(standard library). Run from the repository root on each revision. Keep both JSON files outside the checkout.
The [runner](../tools/library-bench.py) builds the release test and creates temporary databases. It needs no server,
media, credentials or access to an existing database.

```sh
# On the baseline
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run > /tmp/before.json
# On the candidate
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run > /tmp/after.json
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

A complete run lists 12 cases on standard error and writes JSON on standard output only after all answers pass.
Compare prints both values and the percentage change for each metric. It rejects different workloads, systems,
architectures, cases, metrics or sample counts. Check revisions, rerun noisy cases in reverse build order and
record the conditions, samples and conclusions here. A smaller time or peak is better. Timing never gates CI.

The [fixture](../crates/catalog/tests/it/library_bench.rs) puts exactly 1,000, 10,000 or 50,000 shows in a
library, each with one season and two aired episodes. The two profiles have different histories. Each has
watched zero, one or both episodes in rotation. The unrestricted profile sees every show. The restricted one
can see just this library and titles rated up to age 13, excluding every fifth show. We gather the server's
sampled SQLite statistics, run with no saved show states, then populate both profiles with
`Catalog::keep_watch_states` and gather statistics again. Episode marks stay in place throughout.

Each case gets a fresh reader process. The first sequence starts cold for the catalog and SQLite reader.
The OS file cache can be warm from setup and later calls in that sequence can reuse earlier reads. The next
five sequences use the same process and connections. Compare reports the first sequence and the median of
the five warm ones separately. Each sequence measures these catalog calls in order.

- `pair` gets the first 60 shows matching Started and every jump count under the same filter.
  In `library-v2` this is one catalog call. In `library-v1` it was the sum of two timed calls
  (`grid` and `counts`) within each sequence. Compare those versions with
  `python3 tools/library-bench.py compare --combined /tmp/before.json /tmp/after.json`. This omits
  only the two standalone times, which have no separate measurements in v2.
- With no watch filter, `first` gets 60 shows by title, `next` follows the last key, `back` returns from the
  next page's first key and `jump` goes to M. Equal titles cross page boundaries.

Every sequence checks totals, positions, ordered IDs and cursor keys against the fixture numbers and checks
all 27 counts, including zeros. A small case runs in the regular catalog tests. CPU time includes the SQLite
and sorting threads. Wall time includes waiting. Both exclude answer checks. Peak resident memory (RSS) covers
the reader process including the test harness and expectations, once per case. The compiler, fixture writer
and watch upkeep run separately. The timings exclude HTTP, card details and rendering.

On Linux the reader reports `VmHWM` from `/proc/self/status` after the reads. Older Linux runs used
`ru_maxrss`, which could include the Python runner's memory before the reader started. Rerun both
revisions with the same measurement before comparing Linux peaks. macOS still uses `ru_maxrss`.

See the [first baseline](2026-12-26-library.md), [combined read](2026-12-26-library-reuse.md)
and [paging results](2026-12-26-library-pagination.md) for timings and raw samples. With the
last unfiltered order kept, only the first sequence's first unfiltered call builds that order.
Since PERF17 the Started calls can reuse a second order under the same memory limit.

### Filtered pages and overlapping requests

Use the [library setup](#library-regressions) above with `run --filtered` on both revisions.
For `filtered-v1` each size has two fresh databases and reader processes. Use the restricted profile
with both profiles' watch states populated. All page reads ask for Started, ascending titles,
60 at a time and all jump counts. Each answer is checked against the fixture numbers.

- **Serial** reads the first page, next page, previous page, jump to M and standalone letter counts
  six times. Then it repeats six times with writes. Read the first page after a scan batch, again
  after renaming an account and once more without a write.
- **Overlap** starts four first-page calls together and waits for all four. Repeat six times,
  then another six with a scan batch before each group. Wall time is for the group and CPU
  covers all threads. The calls share the catalog, a sorting pool with two threads and the database.
- **Scan** models a commit in a different library by inserting 75 movies and their library entries
  in one transaction. The first batch also creates that library. This measures the effect of the
  commit on later reads. There is no file discovery, probing or simultaneous writer.

Read times exclude writes. Peak RSS includes the entire reader process through the last read
after writes. The first measurement in each case starts cold. Only the first phase repeats
on unchanged data. For the writes phase compare the first and median of the remaining five
separately, even though the comparison command labels the latter "warm". See the
[filtered page results](2026-12-27-filtered.md) for commands and samples.

### Paging across commits

Use the [library setup](#library-regressions) with `run --writes` on both revisions.
In `writes-v1` a restricted profile reads all visible shows or just Started, in separate
processes with saved watch states. Each case repeats this sequence six times.

1. Read the first 60 titles, then the next page without a write (`control`).
2. Update a session's last use and commit. Repeat that same next page (`after_session`).
3. Commit a batch of 75 new movies in another library, as in the filtered workload.
   Go back one page from the next page's first key (`after_scan`).

Each page includes jump counts. Check every key, offset, total and count against the
fixture. The session and scan timers include the transaction and commit. Page timers
exclude writes and verification. See the [results](2026-12-27-library-writes.md).

### Watch reads and upkeep

Use the same setup with `run --refresh` on both revisions. This workload (`refresh-v2`) uses one
process per size after seeding. The first five stages each read the Started grid and jump counts six times for each
profile, checking the same answers as above against the expected changes. After those reads for each
profile, it times a single pass of `keep_watch_states` for missing or stale rows and checks the number
written. Read times exclude upkeep. Peak RSS includes both profiles, reads, writes and upkeep.

1. **Missing** starts empty. Every tenth show's second episode airs tomorrow. Each pass fills every show.
2. **Play** saves a resume point through `played_to` on the third show's first episode. Only the
   unrestricted profile starts it. The passes replace one and zero rows respectively.
3. **Scan** removes the second episode's library entry for one show in ten, a different set from
   those airing tomorrow. This models the catalog change at the end of a scan and runs its real
   database triggers. It excludes file discovery and probing. Each pass replaces one row in ten.
4. **Aired** advances the clock one day without a database write. Each pass replaces one row in ten.
5. **Fresh** repeats the reads and checks that upkeep writes nothing.
6. **Daily** checks every show again for each profile and expects no differences.
   This last pass is new in v2.

Compare the first read of each stage separately. The next five can reuse the filtered order.
The samples include the resume write and the scan's single transaction, each timed once per size.
See [incremental watch updates](2026-12-27-watch.md) for measurements and commands, and
[watch refresh](2026-12-26-watch-refresh.md) for v1.

### Comparing playback and concurrent work

Use the same comparison command with separate workload names for the measurements to come. Keep the JSON
fields `revision`, `system`, `arch`, `workload` and `cases`. Each case maps metric names with units to arrays
of numbers. Give a single measurement such as peak RSS one element. Otherwise put the first run first,
then repeated warm runs. Change the workload version if the fixture, sequence or measurement boundaries change.
Keep raw events alongside the summary so percentiles can be checked.

- **Playback (PERF10).** Fix the local clips, client, codec support, resume point and seek or channel target.
  Compare the same direct, remux, transcode, seek and channel cases. Time each action through the first displayed
  frame and record playback decisions, positions and failures. A different decision or wrong frame invalidates
  the comparison.
- **Concurrent work (PERF13).** Restore the same synthetic library and scan input before each trial. Fix the
  duration, request schedule, worker counts and playback mix. Run browse, playback and scan alone, then start
  them together. For each trial record process CPU and peak RSS over the same interval, browse p50/p95/p99,
  first-frame p95, stalls, errors and files scanned per second. Compare percentiles calculated within each
  trial. Check the same pages and counts, playback outcomes and final inventory, including unfinished work.
  Check scan progress alongside latency so a faster foreground cannot hide background starvation.

### Playback to first frame

Use a quiet Mac or Linux computer with the same tools on both revisions. From the repository root use
the pinned Rust toolchain, Bun, Node 22, FFmpeg and FFprobe (with libx264, MPEG-2 video, AAC and the
lavfi test sources). Install Chromium once as in [CI](../specs/practices.md#ci). Copy
[tools/playback](../tools/playback/) and [its server helper](../tools/benchmark-server.mjs) into the earlier checkout if it predates the benchmark. Run from a clean
production tree with the default Cargo target directory and no built-in service keys.

```sh
bun install --frozen-lockfile
(cd site && bun install --frozen-lockfile)
(cd web && bun install --frozen-lockfile && bun run build)
node site/node_modules/playwright-core/cli.js install chromium
CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -p bosh -p transcoder --bins
node tools/playback/run.mjs > /tmp/before.json
# Repeat on the candidate, writing /tmp/after.json instead.
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

The [fixture](../tools/playback/fixture.mjs) starts a fresh debug server and managed transcoder on loopback,
serves the production web build from disk and sets up a temporary account, library and one-connection M3U
provider. It uses generated 320×180 test patterns at 24 frames/s, silent stereo AAC and a corner mark.
It dates the files back so the scan sees them as settled. Keep the machine, browser and FFmpeg versions
the same. Compare checks the system and architecture, workload, metrics and sample counts.

The [runner](../tools/playback/run.mjs) repeats one [sequence](../tools/playback/trial.mjs) in headless Chromium at 1280×720 with service workers blocked.
The first sequence starts with an empty browser cache. Five more use the same browser context, server and
files. Each sequence opens a new tab and navigates afresh to each work and the guide. The client can
fetch ahead normally. Scanning and probing precede the tests, so files can already be in the OS cache.

1. Press Play on each 90 s movie, then click the seek bar halfway through (45 s). H.264 in MP4 plays
   directly, H.264 in Matroska remuxes and MPEG-2 in Matroska transcodes.
2. Save 72 s through a stop report on a separate 89 s Matroska copy. Check the saved place and press Resume.
3. Watch Red from the guide, press Channel up to Blue, then stop. Each feed sends H.264 in MPEG-TS in
   100 ms bursts. Wait for moving playback before switching or stopping.

For direct playback in each browser, use the same builds with the following commands. Run the
browsers one at a time. Copy the current runner and fixture to the baseline too.

```sh
node site/node_modules/playwright-core/cli.js install chromium firefox webkit
for browser in chromium firefox webkit; do
  node tools/playback/run.mjs "$browser" > "/tmp/before-$browser.json" || echo "Check failures for $browser"
done
```

Each `direct-v1` run repeats 30 times in a fresh context shared by its trials. Play the MP4 and seek
to 45 s as above. Save 68 s on a separate 88 s MP4, check the saved position and press Resume.
After the video advances at least 250 ms, stop through the player. Read the saved position back
and compare with the video clock at the click and the stop report where the browser exposes its body.

Require 54 actions for `playback-v2` or 90 for a direct run. Standard error shows samples and failures.
Only a complete run writes JSON to standard output. Check the exit status even when there's JSON.
On direct resume, a wrong frame or failed request fails the run but stays in `errors` if the trial can finish.
Check these before comparing times. An unexpected decision, page error, HTTP error or timeout
invalidates the run. Don't publish debug logs, URLs, stream keys, paths or account details.

The server's method, chosen copy or channel, start position and first visible frame must agree with
the case. The mark changes from red to green at 40 s and blue at 65 s. The two channels have different
marks throughout. Allow less than 250 ms from the target for frame timestamps and where the seek
landed, including container offsets and pointer rounding. Live TV must have its two seconds of data
when it starts moving on these feeds.

Times use the page's clock from click (pointer release for seeking). Each event records the play or
watch request and response where present, the video's load start or seeking event (`load_ms`), the
first visible frame callback's expected display time (`frame_ms`) and media timestamp (`media_ms`).
For direct resumes, keep earlier callbacks while the picture is hidden too. Check the mark when a
hidden picture is revealed at seek completion. A jump in the browser's presented count from the last
callback before release (`before`), or from zero on a fresh video, means the callback may have missed a
picture. A callback describes submission to the compositor. It can't tell what reached a physical
display. Live TV can show a still while filling its cushion. Its `playing_ms` records the playing event.
See the [first comparison](2026-12-26-first-frame.md) and [seeking and resume](2026-12-27-seeking-and-resume.md).

### Playback on a limited connection

Use [the same setup and builds](#playback-to-first-frame). Copy the entire candidate
`tools/playback/` to the baseline too. With a quiet machine, run from the root on each build.

```sh
node tools/playback/constrained.mjs > /tmp/before.json
# Use /tmp/after.json on the candidate.
```

The [runner](../tools/playback/constrained.mjs) uses 960×540 test patterns with a 2.4 Mbps
video target. Play the remux, transcode and direct file in turn. After 750 ms of playback
seek to 45 s, play another 750 ms, seek back to 22.5 s and play six seconds across a segment
boundary. Resume the other MP4 at 68 s and check the stop after half a second. Each play
has a fresh tab. The server, browser cache and context last for the run. Chromium reports
no native HLS in these tabs so that the production client uses hls.js. This changes only
the answer to that capability query. The browser still downloads, decodes and presents the video.

Repeat three times per connection. For the two away cases the page sends a forwarding header.
The temporary server treats this unnamed peer as away and ignores the address. Check
`/me` and the play request separately. No proxy is trusted. Half a second after the work's
button appears, Chromium limits downloads in that tab to 4 Mbps with 100 ms latency or
8 Mbps with 150 ms. The home control has neither header nor limit. Inspect `transfers` for
actual media delivery. Times there are milliseconds from the play request. Divide eight
times the data bytes by 1,000 times the difference between last and first data times in
milliseconds for approximate Mbps. Prefer large transfers. Canceled requests can be partial.

Require a successful exit, 36 plays and 90 actions. Check decisions, sizes, segment numbers
and resume positions before comparing medians by connection, movie and action. Alongside
the frame measures above, `was_buffered_ms` records how much was already available at the
seek target. `playing_ms` times the playing event and `moving_ms` the video clock reaching
250 ms past the target. `buffer_ms` and `ahead_ms` give buffered time at those two points.
Each entry in `stalls_ms` times a wait for data after playing until playback restarts.
Startup and seek waits count separately. Compare both stall counts and durations.

To check startup through the first segment boundary, also run from the root on each build.

```sh
node tools/playback/constrained.mjs --startup > /tmp/startup-before.json
# Use /tmp/startup-after.json on the candidate.
```

This uses the same away setup at 3 Mbps and 100 ms latency. Clear Chromium's HTTP cache
before each play so that loading hls.js counts every time. Play the remux and transcode
for six seconds each without seeking. Resume a separate remux at 73.5 s, inside a segment,
and check the saved place after another half second. Require nine plays in three rounds.
Compare the two playlist requests with the script and the first segment's last byte
with the first picture. Add `request_ms` to the transfer times to count from the click.
See [Remote playback startup](2026-12-27-remote-playback.md) for the comparison.

### Remux buffering

Use the [limited connection setup](#playback-on-a-limited-connection) on both builds, with the
same runner. Run from the root, one build at a time.

```sh
node tools/playback/constrained.mjs --buffering > /tmp/buffering-before.json
# Use /tmp/buffering-after.json on the candidate.
```

Each play starts with an empty HTTP cache. The runner first cancels a 3 Mbps remux
while segment 0 is arriving. Require a successful stop, an aborted transfer with some
bytes received, a 410 on the old playlist and no remaining video or playlist hint.
Then it repeats three cases three times each.

- At 3 Mbps play the remux for ten seconds.
- At 4 Mbps seek forward and back as above, then play ten seconds from 22.5 s.
- At 3 Mbps resume the other remux at 73.5 s and check its saved place.

Controls run once each. Seek in the remux at 8 Mbps and at home, play the adaptive transcode
at 3 Mbps, seek in the transcode and direct file at 4 Mbps and resume the other direct file
at 4 Mbps. Finally play the remux for ten seconds at 2.5 Mbps three times. Latency is 100 ms
at 2.5, 3 and 4 Mbps and 150 ms at 8 Mbps. Home has no limit.

Require a successful exit, one cancellation and 18 completed plays with 32 actions.
Compare `motion_frame_ms` (expected display time of the first frame observed at least 250 ms
past the target after playing) with the clock's `moving_ms`. Check `last_frame_ms` against
the target plus `watch_ms`. Compare `elapsed_ms` through that window, including any waits.
Sum media bytes across all requests per play, including partial transfers, and check
rendition prefixes and repeated segments. `task_ms` is Chromium's change in main thread task
duration from just before Play or Resume to the end of the last window. `heap_bytes` is
the JavaScript heap in use then. Neither measures the whole browser or server.

For a return to video that just played, run
`node tools/playback/constrained.mjs --revisit > /tmp/revisit-before.json` and repeat on
the candidate. Require three 4 Mbps remux plays with nine actions. The forward seek still
goes to 45 s. The backward seek goes to 0.5 s. Check whether the browser still has that
picture buffered (`was_buffered_ms`) and whether it downloads segment 0 again.
See [Remux buffering](2026-12-27-remux-buffering.md) for the results.

### Home and offline startup

Run on the same quiet Mac or Linux computer for both builds. Use Node 22, Bun, the pinned Rust
toolchain, Chromium and FFmpeg with lavfi, H.264 and JPEG encoding. Use the default Cargo target,
with no built-in service keys. For a revision without the benchmark copy
[the runner](../tools/home-startup.mjs) and [its server helper](../tools/benchmark-server.mjs)
into `tools/`. From the repository root run

```sh
bun install --frozen-lockfile
(cd site && bun install --frozen-lockfile)
(cd web && bun install --frozen-lockfile && bun run build)
node site/node_modules/playwright-core/cli.js install chromium
CARGO_BUILD_JOBS=8 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -p bosh
node tools/home-startup.mjs > /tmp/home-before.json
# Repeat on the candidate, writing /tmp/home-after.json.
```

The runner creates a temporary server and owner, eight generated clips with posters and backdrops,
and an HTTP proxy on loopback. The proxy waits 35 ms before forwarding each request, including
the worker's. Bandwidth is unrestricted. The server serves the production client from disk.
Only the signed-in cookie crosses from setup into each new 390 × 844 touch context.

Compare the nine samples for each build. Times are milliseconds from navigation start, except
`serverReads`, `earlyScripts` and `cached`, which are counts.

- **Cold** opens Home with empty browser storage and no controlling worker. **Warm** opens it
  in a new tab in the same context, after installation. Each checks the order of the eight links
  against the server. `home` is the first frame with the first card and menu button visible,
  `menu` the open menu after tapping it, and `art` the first loaded backdrop and first poster.
  `homeAnswer` and `librariesAnswer` mark the response ends, even when kept data showed earlier.
- `worker` is when the browser reports a ready registration. The runner checks the build
  cache for Downloads and the offline player and rejects any API entries. `downloads` is when
  the page asks for the Downloads module. `earlyScripts` counts scripts outside the HTML's
  budget requested by the page before the Home frame. The worker fills its own cache separately.
- **Offline** opens a third tab with networking disabled and checks the marked offline page
  reaches the empty Downloads screen. A separate fresh visit holds idle callbacks, cuts the
  connection when the menu opens and checks the original tab switches to Downloads in place.
  `interrupted` records the time of the cut and whether the worker was ready and the Downloads
  module had loaded in the page. This last check depends on the browser caching the scripts
  before disconnection. None of the measured times are pass criteria.

See [Home and the first grid](2026-12-27-startup.md) for the initial scripts, worker cache,
first visits to My List and a library, and how to repeat the interrupted script checks.

### Browsing and playback during a scan

Use the [playback setup](#playback-to-first-frame) above, including its web and server builds, Node 22.13+
(with `node:sqlite`) and Chromium. Use the same quiet machine, disk, available processors, tools and build
settings for both runs. The server must report the current commit. Allow about 1 GiB of temporary space
in addition to the builds. On a revision with an older or missing runner, copy [contention.mjs](../tools/contention.mjs),
[benchmark-server.mjs](../tools/benchmark-server.mjs) and [playback/trial.mjs](../tools/playback/trial.mjs) into the same places.
From the repository root run

```sh
node tools/contention.mjs > /tmp/before.json
# Rebuild at the candidate and repeat, writing /tmp/after.json instead.
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

To separate writer contention from other work, copy the [timing patch](../tools/contention-writers.patch)
too. Apply it in a clean checkout of each revision before building the debug server. From the root run

```sh
git apply tools/contention-writers.patch
CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -p bosh -p transcoder --bins
git apply -R tools/contention-writers.patch
node tools/contention.mjs --writers > /tmp/before.json
# Repeat on the candidate, then compare as above. Rebuild to remove the probes from the binary.
```

The patch times the scan's `regroup` and Play's `describe_device` on the same monotonic server clock.
It prints the group count (one for a device) and three times in microseconds after each commit.
Wait runs from asking for the writer until `Db::write` returns, including the pool and
`BEGIN IMMEDIATE`. Hold runs from there through the return from commit. These include task scheduling.
The runner checks for one device write per Play and one scanned group per file in this fixture.
`decision_p95_ms` covers the browser's whole Play request. Compare runs with the same probes and runner.

The runner repeats combined, browse alone, playback alone and scan alone three times in that order.
Each trial starts a new server with an empty data directory, a new account and a fresh browser context.
The server scans and probes one direct-play clip. The runner seeds 2,600 catalog entries in a second
library, including file and copy rows but no media on disk for those entries. It gathers SQLite statistics
and reads the first page once. The OS file cache can be warm. The processor count in the workload name
fixes the comparison to one server pool size. Keep the server's default worker settings.

- Two browsing clients each request a page every 120 ms for 14.4 seconds. One starts at A and one at N.
  Each steps through the alphabet, wrapping after Z. The runner times the HTTP request through reading the
  answer, then checks all 60 IDs and titles in order, the offset, total and all 27 jump counts.
- Four independent browser contexts open the clip's page before timing. They take turns pressing Play
  once in each of 24 slots of 525 ms. Version 2 varies the offset within a slot by up to 250 ms
  to sample different points in scan transactions. The schedule varies by round and repeats on
  the other build. Each returns to the page before its next turn. The clip is a three-second H.264
  MP4 with a red mark and silent AAC. The same checks
  as [playback](#playback-to-first-frame) verify direct play, the chosen copy and stream, start at zero,
  the visible mark and frame timestamp. Stalls count video `waiting` events in the interval from the frame
  callback through the 120 ms observation after the runner receives the sample. These short plays test startup.
- Adding the third library starts a first scan. Each of its 7,800 MP4s has a distinct filename and
  fingerprint. The runner samples committed files every 300 ms and checks the scan still has work at
  the end. In the combined trial it must make progress in both halves. After timing, the runner waits for
  the scan to finish and checks foreign keys and every path and title, with one reachable copy per title.
  Completion time and CPU include this drain through the next poll (200 ms apart). They can include
  other work in that interval. The runner does not wait for follow-up probes.

Only a complete run writes JSON. Each trial includes scheduled (`t`) and actual (`at`) start times in
milliseconds, so check delays and overlap before comparing. Percentiles use the nearest rank within
one trial. CPU is the difference in the server process's cumulative CPU time at the two ends. On Linux,
`ps` can round that time to whole seconds. Peak RSS
is the largest of 49 samples from `ps` in that same window. Short peaks can fall between samples.
Both exclude the managed transcoder, browser and runner. Throughput counts files committed by the last
sample divided by elapsed seconds. Read it with the number unfinished and the full completion time.
The comparison prints the first trial and the median of the next two, each with fresh server state.

See [the first comparison under load](2026-12-26-contention.md) for the version 1 workload and
[Play and the scan writer](2026-12-27-writer.md) for version 2.

### Sustained playback during a scan

For [PERF38](2026-12-27-multi-user.md), use the [same setup](#browsing-and-playback-during-a-scan)
with an unmodified server and about 2 GiB for temporary media. Use macOS with two available
video conversions, FFmpeg with read rate control and `ps` with hundredths of a CPU second.
Keep the hardware, tool versions, web build and default worker limits the same.
Copy [the runner](../tools/contention.mjs), [the server helper](../tools/benchmark-server.mjs),
[the long plays](../tools/sustained.mjs) and [the sampling tests](../tools/sustained.test.mjs)
to the earlier checkout if needed. From the repository root run

```sh
node --test tools/sustained.test.mjs
node tools/contention.mjs --sustained > /tmp/before.json
# Repeat on the other build, writing /tmp/after.json.
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

Require a successful exit and 12 trials. Each round runs combined, browse, playback
and scan, each on a new server. The two readers follow the same schedule as above for
24 seconds, 200 pages each. `offset` identifies the reader. The scan has 15,600 files.
After probing the two playback clips, the runner pauses the location probe job through
the admin API in every trial. This keeps thousands of follow-up probes out of the
measurement after the scan. File discovery, grouping and inventory checks stay the same.

Three household members join by separate invitations in separate Chromium contexts. Each opens
the work before timing, including in the controls. In the trials with playback,
two start the same MPEG-2 movie at 1.10 and 1.45 seconds. A third starts the H.264
MP4 at 1.80 seconds. Both movies run for 180 seconds at 960×540 and 24 frames/s,
long enough to outlast the [initial burst](../docs/TRANSCODER.md#throttling).
The first-frame checks above apply to each viewer. Check Original quality
(960×540 direct, 854×480 converted), at least 20 seconds of progress,
one Play each and a separate closed History row with the correct movie, method and position after Stop.

- `playing_ms` times the playing event from click and `moving_ms` the first video frame
  callback with a media time of at least 250 ms. `frames` samples the callbacks each
  second from playing. `max_gap_ms` covers the callback gaps, including the wait from
  playing to the first callback. A gap can include time the browser spends elsewhere.
  `stalls_ms` measures waiting events after playing until the next playing event.
- `samples` covers the timed window once a second, `drain` the rest of the scan and
  `tail` another ten seconds after closing the viewers and checking any scan.
  CPU times are cumulative milliseconds. Subtract the first reading for a phase
  from the last. Resident sizes are in KiB. Keep the server, its managed transcoder
  and the latter's FFmpeg children separate. Child CPU counts through the last
  sample of each process. `ffmpeg_steps_ms` gives the observed increments for live
  children in process listing order. From the fourth second through the last,
  both workers must add CPU time at every sample in trials with playback.
  A coarse CPU clock can invalidate a run. Short jobs and peaks between samples can be missed. Browser, runner and GPU costs are outside these numbers.

### Collection browsing

From the root, on a quiet machine with the pinned Rust toolchain, run the
[collection benchmark](../crates/api/tests/it/bench/collections.rs) on both revisions.
It uses the API test router and a new temporary database. It needs no media or accounts.
Use a new path for each copy. Leave out `BOSH_COLLECTIONS_KEEP` to skip the copy.

```sh
dir=$(mktemp -d)
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
BOSH_COLLECTIONS_KEEP="$dir/library.db" cargo test -p api --features test-util --release --test it \
  bench::collections::browsing -- --ignored --nocapture > "$dir/run.log" &&
  grep '^{' "$dir/run.log" > "$dir/results.jsonl"
python3 tools/collection-index.py "$dir/library.db" > "$dir/index.json"
```

Check for a passing test, 36 records and matching counts and hashes between builds.
Each record times six requests in microseconds. In order they open the collection,
read two pages of 120 works, read the third after an unrelated account change,
sort by title and request the missing poster. The hash covers the five successful
response bodies in order. The test checks the missing poster's status separately.
Compare run zero (a fresh API and reader pool for that case) and the median of runs
one through five. Times include reading the response body and exclude the account write.

The [index experiment](../tools/collection-index.py) needs Python 3 with SQLite 3.42 or newer
for `unhex`. It runs the resolution query from the checkout's SQLx data on a disposable
copy, checks matching IDs and prints query plans for the files table, timings and file growth.
See the [first comparison](2026-12-27-collections.md) for the workload and limitations.

### Movie and show details

Run the [details benchmark](../crates/api/tests/it/bench/details.rs) alone from the root
with the pinned toolchain. For the [first comparison](2026-12-27-details.md), use
`7afc6ea38` with the two benchmark files from this change, then this change on its own.
Use a new directory for each run. The database copy is optional.

```sh
dir=$(mktemp -d)
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
BOSH_DETAILS_KEEP="$dir/library.db" cargo test -p api --features test-util --release --test it \
  bench::details::pages -- --ignored --nocapture > "$dir/run.log" &&
  grep '^{' "$dir/run.log" > "$dir/results.jsonl"
```

Check for a pass and 18 records per run. Match `sha256` by page, profile and client count
across runs. Each digest covers the full JSON answer serialized from the parsed value,
preserving array order. Each test compares every answer to its warm-up. Compare the
medians of nine samples. The `us` values time all clients together, through reading
the response bodies. Each `formats_episodes_seasons_us` triple times those catalog
calls separately in that order. `no_probe_us` times formats again after clearing
the probe text, leaving picture columns in place.

With the copy from either run, Python 3, SQLite 3.51 or later and Git history through
`7afc6ea38`, run the [SQL experiment](../tools/show-formats.py) from the changed tree.

```sh
python3 tools/show-formats.py "$dir/library.db" > "$dir/formats.json"
```

It compares ordered rows on an in-memory copy, times each query with repeated and
unique track titles, and estimates the cost of storing each audio object separately.

### Home across many libraries

Run the [Home benchmark](../crates/api/tests/it/bench/home.rs) alone from the repository root with
the pinned Rust toolchain. For the [first comparison](2026-12-27-home-libraries.md), run
`ecb55d772` (the benchmark on `c64b05d38`) and the changed branch on the same computer.
You can also recreate the baseline in a clean checkout of `c64b05d38` by copying
`crates/api/tests/it/bench.rs` and `crates/api/tests/it/bench/home.rs` from this change.

```sh
dir=$(mktemp -d)
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cargo test --release -p api --test it bench::home::many_libraries -- --ignored --nocapture > "$dir/run.log" &&
  grep '^{' "$dir/run.log" > "$dir/results.jsonl"
```

Check for a pass and 24 records. Match by `libraries`, `layout`, `restricted` and `clients`.
Compare `sha256` (the complete response body), `rows`, `recent` (Recently Added rows) and
`items` (cards in rows). The test compares each body byte for byte with the warm-up.
Compare medians of the nine `us` values, each through the last body of the batch.
