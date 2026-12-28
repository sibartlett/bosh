# Playlist reads, 2026-12-27

For PERF35 in #1080, listing 300 playlists took 27% less time at the median
for a member with no limits and 48% less for a restricted profile.
All ten response hashes matched, including the order, counts, running times,
rules and cover addresses. These are local synthetic measurements on a
10-core Apple silicon Mac with macOS 27.2.1, Rust 1.99.1 and Python 3.15.2.
No NAS or external service was involved. Measurements ran one at a time,
apart from other Bosh builds and checks.

Each pair gives [before](2026-12-27-playlist-reads-before.jsonl) and
[after](2026-12-27-playlist-reads-after.jsonl). The baseline uses the
server at `611e95a46` and benchmark from `2d1725038`. The candidate uses
`97361f1df`. Entries count every occurrence the profile sees.

| Lists | Profile | Entries | Median ms | p95 ms | CPU ms/request | Peak MiB | Reader queries |
|---|---|---:|---:|---:|---:|---:|---:|
| 1 manual | All | 8 | 0.84 / 0.40 | 1.07 / 0.46 | 1.30 / 0.78 | 67.62 / 65.09 | 18 / 9 |
| 1 manual | Limited | 3 | 0.92 / 0.45 | 0.99 / 0.50 | 1.34 / 0.83 | 66.84 / 65.16 | 20 / 10 |
| 1 smart | All | 50 | 15.71 / 15.36 | 16.15 / 15.61 | 17.61 / 17.08 | 78.17 / 73.72 | 19 / 10 |
| 1 smart | Limited | 50 | 15.25 / 15.03 | 15.39 / 16.98 | 16.98 / 17.23 | 73.36 / 69.72 | 21 / 11 |
| 270 manual | All | 53,970 | 213.22 / 91.64 | 238.74 / 93.91 | 269.89 / 98.51 | 98.73 / 92.38 | 3,335 / 9 |
| 270 manual | Limited | 19,416 | 316.73 / 53.82 | 318.79 / 54.23 | 355.23 / 60.16 | 98.69 / 71.09 | 3,652 / 10 |
| 30 smart | All | 15,060 | 307.85 / 295.27 | 311.30 / 295.76 | 353.43 / 340.03 | 82.12 / 70.06 | 379 / 68 |
| 30 smart | Limited | 6,232 | 275.44 / 261.11 | 280.31 / 262.08 | 309.11 / 293.44 | 82.28 / 77.44 | 410 / 69 |
| 300 mixed | All | 69,030 | 520.61 / 380.12 | 559.66 / 400.92 | 624.06 / 433.21 | 107.41 / 98.91 | 3,709 / 69 |
| 300 mixed | Limited | 25,648 | 594.02 / 311.82 | 598.73 / 316.54 | 665.57 / 350.66 | 104.30 / 76.28 | 4,057 / 70 |

The manual query looks up the lists' work IDs twice. The first pass checks
library membership and profile rules once per distinct work. The second
keeps each occurrence of a visible work, in order. Sending one JSON array
of IDs per playlist costs encoding and decoding time but avoids sending
each entry as a separate row. SQLite holds the set of visible IDs during
the query. This fixture has substantial overlap across lists. A profile
with mostly distinct titles would share fewer access checks.

Cover reads skip the other data on a work card. The API checks visibility
again for the cover works and shares their posters across lists in the
request. Each smart rule still runs separately, which accounts for most
of the remaining time. Thirty smart lists improved by 4–5% at the median.
For one restricted smart list, the median changed little and p95 and CPU
rose by 1.59 ms and 0.25 ms. There is no clear speedup for that case.

## Reproduce

Use a clean checkout on macOS or Linux with the repository's Rust toolchain
and Python 3. Run from the root with other builds and benchmarks stopped.
Use the [benchmark](../crates/api/tests/it/bench/playlist_reads.rs) and
[driver](../tools/playlist-reads.py) from this change for both runs.
For the baseline, start at `611e95a46` and copy in those two files and
[the module registration](../crates/api/tests/it/bench.rs) from this change.
For the second run use this change in full.

```sh
export CARGO_BUILD_JOBS=3 CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
binary=$(cargo test --locked --release -p api --test it --no-run --message-format=json-render-diagnostics |
  python3 -c 'import json,sys
print(next(e["executable"] for e in map(json.loads,sys.stdin) if e.get("executable") and e["target"]["name"]=="it"))')
python3 tools/playlist-reads.py "$binary"
```

Expect ten JSON lines per run. Match the `sha256` of each complete response
by `case` and `restricted` across the two runs. Each process checks every
response against its warm-up. A separate process counts SQLx reader queries
on a second request with tracing enabled and checks the same response hash.

The driver seeds a temporary database with 600 films in two libraries and
2,400 episodes of 50 shows in a third. Most films and shows have a chosen
poster. It uses the main page benchmark's 300 playlists, including 50 empty
manual lists, manual lists of up to 1,000 entries, and 30 year rules for
films or episodes. Twenty rules stop at 50 titles. The database gathers
statistics before measurement. The driver gives the selected lists to one
profile at a time and the rest to another profile. The restricted profile
has an age limit of 12 and sees only the first film library and TV.

Each case starts a fresh API test process, with test authentication and
real profile limits. Latency covers a GET through the router and reading
the whole body, with no network or rendering. After one warm-up, single
lists have 100 samples and groups have 25. The p95 is the nearest rank.
CPU is user plus system time from `wait4` divided by the number of requests,
including warm-up and amortizing process startup, response checks and
shutdown. Peak RSS is for that process, including the router and database
connections. On Linux, the peak from `wait4` can also include the parent’s
memory before the test binary starts. The macOS results here exclude
fixture creation. Small differences can come from scheduling and memory
allocation.
