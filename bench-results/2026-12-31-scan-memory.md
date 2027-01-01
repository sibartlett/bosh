# Memory during repeated local scans, 2026-12-31

After 15 unchanged scans of 50,000 files, the server used 267 MiB of
resident memory, down from 572 MiB. The old build grew by about 31 MiB per
scan for the first ten rescans. The new one stayed between 262 and 269 MiB
from rescan 8 through 50. It used 17 MiB more after a minute idle.

The scanner now holds the walk in chunks of 128 entries until it knows all
the mounts and ignore markers. It then sizes the video list from the walk
and classifies each entry once. A catalog count would miss subtitles,
pictures and other files beside the videos. For catalog reads, an indexed
count gives the initial capacity. The scanner takes each row directly into
the file list as it arrives. Both changes were measured together.

## Results

[Before](2026-12-31-scan-memory-before.json) is `47dfa15f8`.
[After](2026-12-31-scan-memory-after.json) is `b987d341f`.
Each build ran five fresh smaller imports, then one larger import followed
by 50 unchanged scans in the same process. All 112 inventory checks passed,
including paths, unique fingerprints, library totals, episode placement,
reachability and foreign keys.

| Server RSS (MiB) | Before | After |
|---|---:|---:|
| First 50,000-file import, after checking the inventory | 265 | 224 |
| After rescan 1 | 290 | 249 |
| After rescan 10 | 571 | 267 |
| After rescan 15 | 572 | 267 |
| After rescan 50 | 453 | 262 |
| Median after the 50 rescans | 508 | 265 |
| Highest sample during the 50 rescans | 583 | 269 |
| After 60 seconds idle | 236 | 253 |

| Elapsed time (seconds) | Before | After |
|---|---:|---:|
| First scan of 10,000 files, median of five | 19.687 | 21.333 |
| First page of 50 movies in the 50,000-file import | 1.944 | 1.900 |
| First scan of 50,000 files, one run | 126.090 | 115.625 |
| Unchanged scan of 50,000 files, median of 50 | 0.849 | 0.741 |

The machine was shared and load varied. The larger import ran once per
build. Unchanged scans took 0.796–1.817 seconds before and 0.735–0.851
seconds after. The median server CPU time for them fell from 1.655 to
1.370 seconds. Treat the timing differences as observations on this
machine.

## Checking the smaller imports again

The five smaller imports ran slower after the change, so I repeated them
in a different order, with a new fixture and server each time. The median
went from 19.70 to 19.34 seconds. All eight inventories passed. The
slowdown did not repeat, so these runs show no clear change in first-scan
speed.

| Run | Build | Elapsed (ms) | Server CPU (ms) | Sampled peak (MiB) |
|---:|---|---:|---:|---:|
| 1 | Before | 20272 | 25270 | 140 |
| 2 | After | 19281 | 24250 | 140 |
| 3 | After | 21449 | 26700 | 148 |
| 4 | Before | 20855 | 26030 | 139 |
| 5 | After | 19404 | 24270 | 140 |
| 6 | Before | 19131 | 24020 | 147 |
| 7 | Before | 18916 | 23740 | 148 |
| 8 | After | 19073 | 23930 | 149 |

## How to repeat it

Use a clean checkout of each server revision. Fetch the runner from
[#1199](https://github.com/sibartlett/bosh/pull/1199) and use the same
version in both. The commands below combine the five smaller first scans
with the memory run, extend it from 15 rescans to 50 and give the combined
workload its own name. Run from each checkout's root and give the JSON
files different names.

```sh
git fetch origin refs/pull/1199/head
runner=ca0794cef90fe2bd757356bde36a0bdb29949f40
for file in benchmark-server.mjs scan-fixture.mjs scan-bench.mjs scan-fixture.test.mjs library-bench.py
do
  git show "$runner:tools/$file" > "tools/$file"
done
(cd site && bun install --frozen-lockfile)
(cd web && bun install --frozen-lockfile && bun run build)
node site/node_modules/playwright-core/cli.js install chromium
cargo build --locked --release -p bosh -p transcoder --bins
node --test tools/scan-fixture.test.mjs
sed -e 's/if (!memory) workloads.push/workloads.push/' \
    -e 's/if (memory) {/if (memory \&\& rescans) {/' \
    -e 's/rescans: memory ? 15/rescans: memory ? 50/' \
    -e 's/-v1-/-v1-50-/' tools/scan-bench.mjs > tools/scan-50.mjs
node tools/scan-50.mjs --memory > /tmp/"$(git rev-parse --short HEAD)".json
```

Use `python3 tools/library-bench.py compare BEFORE.json AFTER.json`
for timings. For memory, `cases.memory.after_MiB[0]` follows the first
50,000-file inventory. Index 1 follows the first rescan and so on.
The six idle samples are ten seconds apart.

For each run in the smaller follow-up, use the checkout in the table.
Start with the original runner, set `const runs = 1`, remove the
`workloads.push` line for 50,000 files and run without `--memory`.

## Conditions

The runs used macOS 27.2.1 on ARM64 with ten available processors,
Rust 1.99.1, Bun 1.4.4, Node 22.23.1 and FFmpeg 9.0.2. Each synthetic MP4
was 88,739 bytes. One fifth were movies and the rest were episodes.
There were no sidecars. Each first scan used a fresh server and database.
The files could be in the OS cache. Matching and probing were paused.

The timer includes requesting both libraries and polling for completion
every 50 ms. Folder watches can queue extra walks during a long import.
The first memory sample can overlap one. The runner waits for the scan
queue to clear before requesting another walk. RSS covers the server
process and includes memory the allocator keeps for reuse. The benchmark
samples it after checking the inventory and also during scans, so it can
miss a brief peak. These are local catalog measurements. The
[reference NAS test](../specs/scanning.md#speed) uses different storage,
media and provider responses.
