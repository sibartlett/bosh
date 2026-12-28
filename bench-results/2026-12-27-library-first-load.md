# First pages of large libraries, 2026-12-27

PERF31, part of #1080. I used the same Apple silicon Mac, local disk,
macOS 27.2.1, Rust 1.99.1 and Python 3.15.2 for both builds. All data
is synthetic. Builds, checks and other benchmarks stopped during
measurements. The operating system's file cache can be warm.

At 50,000 shows, an unfiltered first request with counts and saved
watch states fell from 68.9 to 63.2 ms for the full profile and 137.8
to 133.1 ms for the restricted profile.

Title order now returns a null secondary key in the first SQL branch,
compares folded titles once per pair and compares IDs only on a tie.
It counts titles in 27 slots before allocating the jump labels.
The server still reads every matching key. Title folding, filters, the
8 MiB limit and the checks for changed data stay the same.

Raw samples [before](2026-12-27-library-first-load-before.json) and
[after](2026-12-27-library-first-load-after.json). Each file holds the
catalog runner's output with `api` and `order` added from the other two
tests below.

## Reproduce

Start at `66b9b9aee` (the benchmark on `b5944e744`), then repeat on
`7a9e4775d`. After a squash use `b5944e744` with the benchmark commit
applied for the baseline and the squash for the candidate. Run from the repository root,
making a results folder once and setting `build=after` on the second run.

```sh
export CARGO_BUILD_JOBS=3 SQLX_OFFLINE=true
build=before
results=$(mktemp -d)  # once for both builds
python3 tools/library-bench.py run --first-load > "$results/first-$build.json"
cargo test --locked --release -p catalog --lib title_order_costs -- --ignored --nocapture
cargo rustc --locked --release -p api --test it --message-format=json-render-diagnostics -- -Ccodegen-units=16 > "$results/build.jsonl"
api=$(python3 -c 'import json,sys; print(next(e["executable"] for e in map(json.loads,sys.stdin) if e.get("executable")))' < "$results/build.jsonl")
/usr/bin/time -l "$api" --ignored --exact bench::home::library_first_load --nocapture
# After both builds
python3 tools/library-bench.py compare "$results/first-before.json" "$results/first-after.json"
```

The extra code generation units apply to the API test harness only.
The timed runs used the built binaries, with compilation outside the
timers. Keep the output files outside the checkout. Use `/usr/bin/time -v` on Linux. Each table cell gives before /
after in milliseconds unless labeled otherwise. The 95th percentile
uses the nearest rank. With 20 samples that's the second slowest.
Small changes in tail latency are uncertain.

## Catalog

The [library workload](README.md#library-regressions) runs in 20 new
reader processes per case. Each database has one season and two aired
episodes per show. Profiles have different histories. Full sees every
show. Restricted sees just this library and misses every fifth show
by age. Missing means no saved show summaries, with the same episode
history as saved. Each reader gets Started with all 27 counts, then
the unfiltered first page without counts, then next, back and a jump
to M. The first Started read includes opening the change observer. The
unfiltered order starts empty with the reader already open. Each
sequence repeats five more times. Checks compare every key, position,
total and requested count to the fixture, including ties across pages.
CPU includes all threads. Peak RSS covers the whole reader process,
including expectations, both orders and SQLite. It excludes seeding.

All times are medians except the two wall p95 columns. Peak is the
median of the 20 process peaks.

| Shows, profile, states | Started | p95 | Started CPU | All | p95 | All CPU | Peak MiB |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1000, full, missing | 11.1 / 11.0 | 11.2 / 11.1 | 11.3 / 11.3 | 1.04 / 0.974 | 1.07 / 0.989 | 1.41 / 1.35 | 13.9 / 14.0 |
| 1000, restricted, missing | 15.6 / 15.6 | 15.7 / 16.0 | 15.8 / 15.8 | 2.40 / 2.34 | 2.42 / 2.40 | 2.68 / 2.64 | 14.3 / 14.4 |
| 1000, full, saved | 6.15 / 6.10 | 6.20 / 6.14 | 6.37 / 6.33 | 1.06 / 0.977 | 1.08 / 1.01 | 1.45 / 1.36 | 12.7 / 12.9 |
| 1000, restricted, saved | 7.61 / 7.55 | 7.66 / 7.61 | 7.81 / 7.75 | 2.39 / 2.34 | 2.41 / 2.36 | 2.70 / 2.65 | 13.2 / 13.2 |
| 10000, full, missing | 76.6 / 76.3 | 77.0 / 77.8 | 77.9 / 77.6 | 10.4 / 9.63 | 10.5 / 10.8 | 14.0 / 13.2 | 27.0 / 27.2 |
| 10000, restricted, missing | 121.9 / 122.1 | 131.3 / 128.3 | 122.9 / 123.1 | 23.7 / 23.1 | 25.4 / 23.6 | 26.6 / 26.0 | 26.2 / 26.3 |
| 10000, full, saved | 24.0 / 23.6 | 25.0 / 23.7 | 25.3 / 24.8 | 10.3 / 9.52 | 10.5 / 9.65 | 13.9 / 13.1 | 21.9 / 22.1 |
| 10000, restricted, saved | 38.4 / 38.0 | 38.5 / 38.3 | 39.4 / 39.0 | 23.6 / 23.0 | 23.7 / 23.1 | 26.4 / 25.9 | 23.7 / 23.8 |
| 50000, full, missing | 375.5 / 373.2 | 383.1 / 375.3 | 381.6 / 379.2 | 58.5 / 54.3 | 59.1 / 54.6 | 76.3 / 72.2 | 53.9 / 54.2 |
| 50000, restricted, missing | 606.0 / 603.8 | 611.7 / 607.3 | 610.8 / 608.7 | 126.1 / 123.0 | 127.6 / 126.9 | 140.3 / 137.3 | 49.1 / 49.2 |
| 50000, full, saved | 108.1 / 105.8 | 112.9 / 107.5 | 114.1 / 111.9 | 58.4 / 54.3 | 60.7 / 55.1 | 76.3 / 72.4 | 36.9 / 37.0 |
| 50000, restricted, saved | 179.0 / 177.1 | 180.2 / 185.7 | 183.7 / 181.9 | 126.0 / 122.9 | 126.4 / 124.8 | 140.2 / 137.2 | 35.4 / 35.5 |

Unfiltered reads improved at every size. At 50,000 shows the full
profile saved 7% wall time and 5% CPU. The restricted profile saved
2–3% of each. With Started and missing summaries, reading the episodes
still dominates. The restricted median at 10,000 shows rose 0.2 ms.
With saved states at 50,000, the restricted Started p95 rose 5.5 ms
even as the median fell 1.9 ms. Median peak memory rose by at most
0.22 MiB.

Warm medians across both builds were 0.012–0.017 ms, including next,
back and jump. No case moved more than 0.002 ms. These are 100 repeats
for each first page and 120 reads for each other operation, which can
reuse the unfiltered order from the first sequence onward.

## Through the API

The router benchmark times GET on `/api/v1/libraries/{id}/works` with
`limit=60&include_stops=true`, optionally with `watch=started`. It
uses the same shows and histories at 50,000, with the API benchmark's
synthetic sign-in. Each of 20 pairs opens new database connections
and a new router before the timer, then sends the first request and
an immediate repeat. Timers include access checks, card details and
collecting the JSON body, excluding setup, verification, network and
rendering. The test checks status, totals, page and bar lengths, and
the response hash within each case.

| States | Profile | Filter | First median | First p95 | Warm median | Warm p95 |
|---|---|---|---:|---:|---:|---:|
| missing | full | all | 68.9 / 63.3 | 69.2 / 63.6 | 1.50 / 1.49 | 1.53 / 1.51 |
| missing | full | Started | 378.3 / 377.3 | 379.4 / 379.1 | 1.60 / 1.60 | 1.62 / 1.63 |
| missing | restricted | all | 138.4 / 133.0 | 139.2 / 133.4 | 3.90 / 3.90 | 3.94 / 3.95 |
| missing | restricted | Started | 611.5 / 609.9 | 626.5 / 619.1 | 4.21 / 4.19 | 4.76 / 4.36 |
| saved | full | all | 68.9 / 63.2 | 69.8 / 64.8 | 1.18 / 1.17 | 1.22 / 1.23 |
| saved | full | Started | 109.1 / 107.4 | 115.0 / 108.0 | 1.25 / 1.24 | 1.32 / 1.29 |
| saved | restricted | all | 137.8 / 133.1 | 138.6 / 133.6 | 3.38 / 3.37 | 3.46 / 3.44 |
| saved | restricted | Started | 184.1 / 182.2 | 186.4 / 191.9 | 3.71 / 3.69 | 3.84 / 3.83 |

All eight response hashes matched across builds. This includes the
cards, order, next cursor, total and counts. First requests without
a watch filter saved 4.7–5.7 ms. With Started, median savings were
1.0–1.9 ms. The restricted Started p95 with saved states rose from
186.4 to 191.9 ms. The slowest median remains the same request without
saved states, at 610 ms. Computing episode visibility and watch state
still takes most of that time.

For the entire API test, CPU went from 44.79 to 44.25 seconds and
peak RSS from 182.4 to 183.4 MiB. Each is one process measurement
including seeding, upkeep and checks. The catalog table isolates
reader memory and read CPU.

## Work after reading the keys

The ignored `title_order_costs` test uses 50,000 keys in fixture number
order, without database reads. It times the same folding, comparison
and counting functions as the grid. Input allocation is outside the
timers. These short ASCII titles need no Unicode decomposition.

| Stage | Median | p95 |
|---|---:|---:|
| Fold | 0.164 / 0.164 | 0.219 / 0.198 |
| Sort | 5.410 / 4.422 | 8.251 / 5.832 |
| Count | 2.000 / 0.102 | 2.923 / 0.135 |

## What SQLite did

On the baseline `EXPLAIN QUERY PLAN` showed a top-level
`USE TEMP B-TREE FOR ORDER BY` even when the sort parameter was
`name` and both expressions in the order were NULL for every row.
Removing the clause removed that tree. Only the raw title cursor needs
SQLite to put rows in order. It still gets both the stored title and
the ID, which breaks ties.

I ran a second experiment on the baseline query with Python's SQLite
3.54.1. These are medians of five runs after one warmup, on the
50,000-show fixture with saved states. The aggregate reads all three
key columns and returns one number. Fetching all rows includes turning
them into Python tuples. The two plans can differ and neither measures
SQLx decoding in isolation. These times help locate the work and
don't add up to the Rust timings.

| Profile | Filter | Keys | Aggregate, old / no sort | Fetch all, old / no sort |
|---|---|---:|---:|---:|
| Full | All | 50,000 | 51.0 / 33.8 | 64.5 / 56.4 |
| Full | Started | 16,667 | 109.8 / 103.6 | 113.5 / 111.0 |
| Restricted | All | 40,000 | 155.4 / 142.1 | 166.3 / 160.7 |
| Restricted | Started | 13,333 | 214.1 / 209.4 | 217.3 / 216.1 |

### Why the database sort stays

I also [ran both workloads without that sort](2026-12-27-library-first-load-stream.json)
at `b8a36d7c8`, with the new counters but the original comparisons and
SQL key expression. Letting SQLite hand each row directly to SQLx saved
1.7–2.2 MiB per reader at 50,000 shows but raised CPU. For example,
unfiltered with saved states, full rose from 76.3 to 81.5 ms CPU and
restricted from 140.2 to 149.6 ms. Full API requests in those cases
took 70.5 and 135.9 ms against 68.9 and 137.8 ms. Restricted Started
rose from 184.1 to 187.2 ms. Faster SQL alone did not predict a faster
request.

I tried collecting the unsorted rows in SQLite first. To reproduce,
wrap the unsorted query from `b8a36d7c8` in
`WITH keys AS MATERIALIZED (…) SELECT * FROM keys`, keeping the raw
title query unchanged. Refresh [SQLx data](../crates/db/migrations/README.md#queries-checked-at-build-time).
On a single saved 50,000-show fixture I alternated six fresh readers
per build and profile, reversing the order each time. Full unfiltered
medians were 58.7 ms original, 58.9 streamed and 58.3 materialized.
Restricted were 125.9, 126.0 and 126.7 ms. Materialization recovered
most of the CPU cost but gave no consistent speedup. I dropped both
variants.

### A filter change left out

Moving the watch test before the title access check in the unsorted
query cut the restricted Started aggregate to 131.8 ms. But it forced
SQLite to work out watch states even when no show passed the access
check. Changing the age limit from 13 to 5 left no visible shows and
made the saved states unusable. Started went from 158.0 to 359.5 ms
and Not started from 161.9 to 490.8 ms. All variants returned identical
sets of keys. The shipped query keeps the access check first.

To repeat the SQL experiment on the benchmark commit, run this Python
code from the root. It needs SQLite with `unhex` and JSON support.

```python
import json, runpy, sqlite3, statistics, tempfile, time
from pathlib import Path

b = runpy.run_path("tools/library-bench.py")
binary = b["build"]()
sql = next(json.loads(f.read_text())["query"] for f in Path(".sqlx").glob("*.json")
           if "ORDER BY CASE WHEN ?9 IS NULL THEN w.sort_title END" in f.read_text())
plain = sql.split("ORDER BY CASE WHEN ?9 IS NULL")[0]
cut = plain.rindex("AND (?3 IS NULL OR (NOT EXISTS")
watch = plain.rindex("AND (?6 IS NULL OR CASE")
early = plain[:cut] + plain[watch:] + plain[cut:watch]
with tempfile.TemporaryDirectory() as folder:
    for step in ("seed", "keep"):
        b["step"](binary, folder, 50000, step)
    db = sqlite3.connect(Path(folder) / "library.db")
    db.execute("PRAGMA temp_store=MEMORY")
    db.execute("PRAGMA cache_size=-8192")
    for profile, hidden in [(1, False), (2, False), (2, True)]:
        pid = profile.to_bytes(16, "big")
        libs, rules = db.execute("SELECT libraries, rules FROM show_watch WHERE profile_id=? LIMIT 1",
                                 (pid,)).fetchone()
        if hidden:
            rules = rules.replace('"age":13', '"age":5')
        for status in (("started", "not_started") if hidden else (None, "started")):
            args = (bytes(16), libs, rules, 0, None, status, pid, "2026-11-18", "name", "[]")
            expected = sorted(db.execute(sql, args))
            for name, variant in [("old", sql), ("unsorted", plain), ("early", early)]:
                assert sorted(db.execute(variant, args)) == expected
                aggregate = ('SELECT sum(length("id!: Uuid")+length(sort_title)'
                             '+ifnull(length("key!: SortKey"),0)) FROM (' + variant + ')')
                for query in (aggregate, variant):
                    print([r[3] for r in db.execute("EXPLAIN QUERY PLAN " + query, args)
                           if "ORDER BY" in r[3]])
                    times = []
                    for _ in range(6):
                        start = time.perf_counter()
                        rows = db.execute(query, args).fetchall()
                        times.append((time.perf_counter() - start) * 1000)
                    print(profile, hidden, status, name, query == aggregate, statistics.median(times[1:]))
    db.close()
```
