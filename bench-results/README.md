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

See the [first baseline](2026-12-26-library.md), [combined read](2026-12-26-library-reuse.md)
and [paging results](2026-12-26-library-pagination.md) for timings and raw samples. With the
last unfiltered order kept, only the first sequence's first unfiltered call builds that order.
The Started calls still read their own keys on every request.

### Watch reads and upkeep

Use the same setup with `run --refresh` on both revisions. This workload (`refresh-v1`) uses one
process per size after seeding. Each stage reads the Started grid and jump counts six times for each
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

The samples include the resume write and the scan's single transaction, each timed once per size.
See [watch refresh results](2026-12-26-watch-refresh.md) for measurements and commands.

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
