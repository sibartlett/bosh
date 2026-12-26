# Show listings and season counts, 2026-12-26

Median CPU milliseconds for each SQLite query on a shared Apple silicon Mac.
The restricted profile sees one of two libraries, has an age limit of 13 and
hides a label on every sixth episode. All 16 comparisons returned the same
rows in the same order, including dates, counts and sort keys.

| Query | Profile | Before | After | Before with statistics | After with statistics |
|---|---|---:|---:|---:|---:|
| Available, 500 shows | Restricted | 6429.12 | 33.09 | 37.70 | 31.45 |
| Available, 500 shows | Unrestricted | 2.27 | 2.26 | 1.46 | 1.43 |
| Recount one show card | Restricted | 17.61 | 0.35 | 19.00 | 0.37 |
| Recount 60 show cards | Restricted | 34.86 | 17.65 | 33.47 | 17.45 |
| 4 seasons, 48 episodes | Restricted | 1.98 | 0.40 | 1.91 | 0.38 |
| 4 seasons, 48 episodes | Unrestricted | 0.31 | 0.14 | 0.31 | 0.15 |
| 50 seasons, 1,000 episodes | Restricted | 68.91 | 8.20 | 69.73 | 8.58 |
| 50 seasons, 1,000 episodes | Unrestricted | 38.99 | 3.69 | 35.54 | 3.58 |

Without statistics the Available filter scanned the library index for
each show. Starting with the libraries the profile sees gives SQLite the
first key of `library_works_by_root`, so it can seek to the episodes of
just that show. The card query uses the same index for the requested shows.
Unrestricted profiles skip the recount. The season query used to look up
episodes separately for each count and date. It now collects visible
episodes once and groups them by season.

## Reproduce

From the root of this revision, with Git history through `2464bd4f7` and
Python with SQLite 3.54.1, run the [fixture](2026-12-26-large-libraries.py).

```sh
python3 bench-results/2026-12-26-large-libraries.py
```

The script runs the original and changed SQL on the same in-memory
database with Bosh's migrations, 500 shows and 24,952 episodes. It times
seven reads per query after a warm-up, alternating which version goes
first, then repeats after SQLite gathers sampled statistics. A different
answer stops the run. CPU time includes fetching the rows and excludes
time spent waiting for other builds. These measurements cover the queries
alone. They don't measure whole requests, disk I/O or the reference server.
