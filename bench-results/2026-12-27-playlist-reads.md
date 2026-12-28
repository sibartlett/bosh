# Playlist reads, 2026-12-27

For PERF35 in #1080, listing 300 playlists took 27% less time at the median
for a member with no limits and 48% less for a restricted profile.
All ten response hashes matched, including the order, counts, running times,
rules and cover addresses. These are local synthetic measurements on a
10-core Apple silicon Mac with macOS 27.2.1, Rust 1.99.1 and Python 3.15.2.
No NAS or external service was involved. Measurements ran one at a time,
apart from other Bosh builds and checks.

Each pair gives [before](2026-12-27-playlist-reads-repeat.jsonl) and
[after](2026-12-27-playlist-reads-final.jsonl). The baseline uses the
server at `611e95a46` and benchmark from `2d1725038`. The final build
uses `79912b21a` and ran first in this pair. Entries count every
occurrence the profile sees.

| Lists | Profile | Entries | Median ms | p95 ms | CPU ms/request | Peak MiB | Reader queries |
|---|---|---:|---:|---:|---:|---:|---:|
| 1 manual | All | 8 | 0.83 / 0.40 | 0.90 / 0.47 | 1.24 / 0.79 | 66.66 / 66.38 | 18 / 9 |
| 1 manual | Limited | 3 | 0.93 / 0.45 | 1.03 / 0.49 | 1.38 / 0.83 | 68.53 / 66.22 | 20 / 10 |
| 1 smart | All | 50 | 15.70 / 15.36 | 16.22 / 15.50 | 17.40 / 17.05 | 73.77 / 73.52 | 19 / 10 |
| 1 smart | Limited | 50 | 15.22 / 14.84 | 15.37 / 15.09 | 16.96 / 16.61 | 73.48 / 74.02 | 21 / 11 |
| 270 manual | All | 53,970 | 210.66 / 91.09 | 212.86 / 91.90 | 262.58 / 97.78 | 99.16 / 92.42 | 3,334 / 9 |
| 270 manual | Limited | 19,416 | 317.71 / 53.50 | 322.00 / 54.61 | 357.60 / 59.93 | 98.59 / 80.66 | 3,652 / 10 |
| 30 smart | All | 15,060 | 310.63 / 294.68 | 327.54 / 312.98 | 360.66 / 342.49 | 79.00 / 76.84 | 379 / 68 |
| 30 smart | Limited | 6,232 | 274.50 / 261.37 | 276.39 / 265.30 | 307.90 / 293.89 | 82.12 / 77.59 | 410 / 69 |
| 300 mixed | All | 69,030 | 519.77 / 379.81 | 549.68 / 386.52 | 617.78 / 429.74 | 106.94 / 97.70 | 3,709 / 69 |
| 300 mixed | Limited | 25,648 | 596.60 / 312.90 | 636.10 / 325.98 | 679.58 / 353.04 | 104.00 / 85.45 | 4,057 / 70 |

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
of the remaining time. Thirty smart lists improved by about 5% at
the median. For one restricted smart list, peak RSS rose by 0.54 MiB.

The first pair ran the [baseline](2026-12-27-playlist-reads-before.jsonl)
first, followed by [the initial change](2026-12-27-playlist-reads-after.jsonl)
at `97361f1df`, before removing an intermediate list of smart entries and
skipping artwork reads when no covers remain visible. Mixed medians fell
from 521 to 380 ms and 594 to 312 ms. For one restricted smart list, p95
rose by 1.59 ms and CPU by 0.25 ms. Neither increase repeated. Treat
small differences cautiously. Reader counts are observed SQLx query
events, including any reader setup during the request. The two baseline
counts for 270 manual lists without limits differed by one. Response
hashes matched across all four runs.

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
