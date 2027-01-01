# Local video scans, 2026-12-31

Bosh cataloged 10,000 files in 21.04 seconds. The first page of 50 movies
came back in 1.22 seconds. An unchanged scan of 50,000 files took 0.74 seconds.
These are medians of five runs on local storage with matching and probing paused.

## Results

[Raw samples](2026-12-31-local-scans.json) from the [local video benchmark](README.md#local-video-scans).
Each row gives the median or the single measurement for the larger first scan.
CPU time and sampled peak resident memory (RSS) cover the server process.

| Scan | Files | Runs | Elapsed (s) | Range (s) | Files/s | CPU (s) | Peak MiB | Database MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| First | 10,000 | 5 | 21.043 | 20.897–21.511 | 475 | 26.29 | 138 | 23.1 |
| First | 50,000 | 1 | 117.427 | — | 426 | 145.53 | 217 | 110.1 |
| Unchanged | 50,000 | 5 | 0.740 | 0.737–0.848 | 67,534 | 1.38 | 381 | 110.1 |

On the smaller first scans the first page took 1.189–1.276 seconds.
The movie scan finished at 8.502 seconds and the show scan at 21.043 seconds
(medians from the same start). On the larger first scan the first page took
1.930 seconds, movies finished at 56.055 seconds and shows at 117.427 seconds.
The libraries can scan concurrently. Subtracting their completion times
would miss work they did together.

The larger import included other work. Two extra read-only progress checks
during that run showed that both libraries started within 40 ms of creation.
When the folder watches began, the movie folder got a second walk and the
show folder had another queued. The timer takes the first completion for
each folder. The runner waits for the scan queue to clear before requesting
each unchanged scan. All eleven inventories passed.

## Memory after repeated scans

In the five unchanged scans the sampled peak rose from 319 to 443 MiB,
about 31 MiB per scan. To see whether that continued, I repeated the
larger import on a fresh server and requested 15 unchanged scans, then
left the server alone for a minute. This [second run](2026-12-31-scan-memory.json)
used the same workload with extra memory samples, now available with
`--memory`. All 16 inventories passed.

| When sampled | Server RSS (MiB) |
|---|---:|
| After the first inventory check | 225 |
| After rescan 1 | 316 |
| After rescan 5 | 440 |
| After rescan 9 | 564 |
| After each of rescans 10–15 | 565 |
| After 50 seconds without requests | 568 |
| After 60 seconds without requests | 477 |

The first sample can overlap the extra walk queued by the watcher.
The increase leveled off during this run. RSS includes caches and
allocator pages. These samples can't tell us which allocations remain live.
The follow-up import took 136.24 seconds and its unchanged scans took
0.791–0.899 seconds. Keep the two runs separate when comparing changes.

## Conditions

Both full runs predate a further check for unreadable or held folders.
They checked every file against the manifest. A folder that became
unreadable on a rescan could have kept its old entries.

The server and managed transcoder are release builds of `97edb618f` with
the production web client. To repeat on this revision, copy the runner,
fixture, fixture test, server helper and comparison script from this change
into that checkout. Follow [the commands](README.md#local-video-scans).

The runs used macOS 27.2.1 on Apple silicon with ten available processors,
local storage, Rust 1.99.1, Bun 1.4.4, Node 22.23.1 and FFmpeg 9.0.2.
Each generated file was 88,739 bytes. The machine was shared and other
tasks ran during the measurements. The OS cache could hold these files.
A 50 ms polling interval is a substantial part of the unchanged scan time.
Repeat small differences before attributing them to a change.

These results cover creating and checking the catalog. The [first scan
targets](../specs/scanning.md#speed) still need the reference Synology,
realistic disk reads and controlled provider responses. No time here
predicts when all files have stream details, matches or artwork.
