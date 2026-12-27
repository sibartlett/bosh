# Looking up a show's episodes, 2026-12-27

Before SQLite gathers statistics, Home and the metadata matcher read the
library once per candidate show. Asking for `library_works_by_root` cuts
that to the show's episodes there. On the first run, Home's six candidates
took 0.82 ms instead of 38.48 ms. With statistics the times were close.

Median process CPU milliseconds per query, including fetching the rows,
on a shared Apple silicon Mac (M1 Max, macOS 27.2.1). All eight comparisons
returned the same rows in the same order, including season numbers,
arrival times and show revisions.

| Query | Before | After | Before with statistics | After with statistics |
|---|---:|---:|---:|---:|
| Newest episode, 6 shows | 38.482 | 0.815 | 0.704 | 0.700 |
| Newest episode, 6 shows with profile limits | 45.755 | 2.310 | 2.043 | 2.033 |
| Newest episode, 24 shows | 156.337 | 3.189 | 3.026 | 3.056 |
| Shows to fill, 10 matches among 500 | 835.117 | 33.329 | 32.788 | 29.927 |

On a repeat without statistics the six-show read took 38.14 and 0.80 ms,
the restricted read 39.33 and 2.04 ms, the 24-show read 153.14 and 2.86 ms,
and the metadata query 772.80 and 28.37 ms. Other builds ran on the same
machine. Small differences with statistics may be noise.

## Plans

`EXPLAIN QUERY PLAN` showed these steps for `library_works lw`.

- Before, without statistics, both used `SEARCH lw USING PRIMARY KEY (library_id=?)`.
  Each had to check the show against rows from the whole library.
- Before, with statistics, both used `library_works_by_root`. Home used all
  three columns. The matcher used only `library_id` and `root_id` because
  it checked the kind on `works`.
- After, with or without statistics, both used
  `SEARCH lw USING INDEX library_works_by_root (library_id=? AND root_id=? AND kind=?)`.
  The matcher checks the kind copied from the work into its library row.

## Reproduce

From the repository root at this revision, with Git history through
`7f809d6e3`, run the [fixture](2026-12-26-large-libraries.py) with Python
3.15.2 and SQLite 3.54.1.

```sh
python3 bench-results/2026-12-26-large-libraries.py --episode-lookups
```

The script reads both versions of the SQL from the catalog source. It
uses one in-memory database with Bosh's migrations, 500 shows and 24,952
episodes in the first library. Every third show is also in a second
library. Home asks for six shows at a time. The 24-show case measures
a larger group in one query. The restricted profile sees the first
library, has an age limit of 13 and hides every sixth episode by label.
Four episodes each of ten shows have files and still need identification.
The matcher asks for up to 32 shows, so it checks all 500.

After a warm-up the script alternates which version goes first over seven
pairs, then repeats after `PRAGMA analysis_limit=1000` and
`PRAGMA optimize=0x10002`. A different result stops the run. This measures
the SQL alone, excluding disk reads, other catalog calls and provider work.
