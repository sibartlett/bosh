# Needs a match, December 27, 2026

With 10,000 movies waiting and 10,000 other files missing, the catalog
returned a later page of 200 movies in 74 ms, down from 2,036 ms.
On this fixture missing files added about 9.5 ms per row before the
change. The extra cost no longer grew with page size.

Median elapsed milliseconds on an Apple M1 Max running macOS 27.2.1,
local disk, Rust 1.99.1, Cargo test profile (optimized SQLite and SQLx).
The columns compare all files present with 10,000 missing. A bulk read
finds which other works and revisions can take the same choice.

| Waiting | Read | Before, present | After, present | Before, missing | After, missing |
|---:|---|---:|---:|---:|---:|
| 16 | First 1 | 0.488 | 0.351 | 14.432 | 0.333 |
| 16 | First 16 | 3.320 | 0.949 | 156.488 | 0.933 |
| 16 | Last 8 | 1.749 | 0.623 | 80.748 | 0.632 |
| 16 | Bulk | 0.366 | 0.273 | 14.339 | 0.287 |
| 10,000 | First 1 | 93.689 | 65.886 | 109.161 | 66.039 |
| 10,000 | First 50 | 103.044 | 67.906 | 584.392 | 67.710 |
| 10,000 | Rows 5,001–5,200 | 129.739 | 73.643 | 2,035.830 | 73.522 |
| 10,000 | Bulk | 75.746 | 49.649 | 91.436 | 49.512 |

## What changed

Counting SELECT statements sent by the catalog, a page of N works with
files took 3 + 4N, including two reads through `visible_copies` per row.
Each of those built the set of hidden copies from missing files across
the server. On the fixture the new page takes seven statements,
including the total and the search for other movies named alike. The
bulk read still takes five. All reads for one call share one transaction.

If a work's most recent arrival ties across libraries, the catalog runs
one extra statement for that work. The old lookup sorted only by arrival.
SQLite can choose a different library on a tie when that lookup is part
of a larger query, which can change the movies offered for a bulk choice.
The original lookup settles these ties. File reads stay batched.

SQLite now checks each selected copy's own parts for a missing file
that neither its drive nor its location holds. It sorts the visible
parts for the page to find the first and counts distinct files.
The order matters when a scan has just marked files missing. With
statistics gathered before marking the 10,000 files missing, a trial
query started from the missing files for each copy. With the final
query, `EXPLAIN QUERY PLAN` showed a primary key lookup by copy in
`copy_parts`, followed by a lookup by ID in `files` (SQLite 3.54.1).

The group lookup still compares folded titles and years across the
queue, then looks up paths only for matching names. This saves little
file work if every movie has the same name and year, and the list of
matching IDs can grow to the size of the queue. There is no new index
or persistent cache.

## Repeat

From the repository root, run the [fixture](../crates/catalog/tests/it/waiting.rs)
on this revision. For the baseline use `a873a8c97` with just the fixture
and its module declaration in `crates/catalog/tests/it/main.rs` copied over.

```sh
cargo test -p catalog --test it waiting::time_waiting -- --ignored --nocapture
```

Each case uses a fresh migrated database with statistics gathered.
Waiting movies share a folder and come in pairs with the same title.
Each has one file, one provider ID and two ordered candidates. Arrival
times tie in groups of seven. Another 10,000 movies have files in the
same location and no match attempt. In the missing case their copies
are hidden. Each page starts at the beginning or halfway through the
queue, with limits 1, 50 and 200 respectively for the first, default
and later reads. The output uses 0 for the bulk read.

The test discards one warm-up and prints five sorted samples in
microseconds. It checks work order, cursor, total, IDs, candidate order,
path, file count and bulk choices outside the timed section. No timing
threshold applies. These measurements exclude the HTTP layer, provider
calls and writes. Small differences can reflect other work on the Mac.

For the table I recorded each full page and bulk result after timing.
All 96 answers matched the baseline byte for byte in Rust's debug format.
Without recording the answers the later 200 rows with missing files took
2,044 ms on main before the edits and 78 ms after.
The regular API tests also exercise a choice
through the fake provider, shared episode files, paging during changes
and administrator access.
