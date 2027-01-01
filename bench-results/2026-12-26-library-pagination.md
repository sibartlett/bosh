# Paging an unchanged library, 2026-12-26

For #1046, PERF9. The [baseline samples](2026-12-26-library-pagination-before.json)
at `b770ebea8` and [candidate samples](2026-12-26-library-pagination-after.json)
at `fcc24b902` used the same Apple silicon Mac, local disk, Rust 1.99.1 and Python 3.15.2.

Follow [Library regressions](README.md#library-regressions) from the repository root.
Run the first command at the baseline and the others on the candidate.

```sh
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run > /tmp/before.json
CARGO_BUILD_JOBS=4 python3 tools/library-bench.py run > /tmp/after.json
python3 tools/library-bench.py compare /tmp/before.json /tmp/after.json
```

Neither `fcc24b902` nor `d66f8ea87` (the [final check](#final-check)) is on `main`:
pull request #1051 was squashed. Fetch them from the pull request:

```sh
git fetch origin refs/pull/1051/head
```

Both builds checked all 72 sequences, including IDs, keys, offsets, totals and all
27 counts. Each cell gives **before / after**, in milliseconds except for peak
resident memory in MiB. CPU covers all threads. The peak covers the reader process,
including the Started query and test expectations.

The Started page with its counts (`pair`) runs first in each sequence. It leaves
the unfiltered order alone. In the first sequence, the first unfiltered page still
reads and sorts all visible keys and opens the change observer. The four calls
together are that page, the next page, the trip back and the jump to M. The next
five sequences repeat the same calls without writes. Their first pages can also
reuse the order. The warm tables show the median for each call.

Across all 12 cases the first four unfiltered calls together used **37–75% less CPU**
and **27–75% less wall time**. At 50,000 shows with limits they went from
561–563 to 143–147 ms of CPU. A warm next page there took 0.024–0.026 ms of CPU
and 0.022–0.026 ms of wall time.

The first unfiltered page cost 1.8–5.0 ms more CPU. That matters most at 1,000
shows, where the first page alone took up to 2.4 times as much CPU. The observer
opens once per database. At 50,000 shows, the reader peaked 0.7–1.0 MiB higher.
The Started read with counts changed by −0.3% to +2.2% in warm CPU time and
−0.3% to +1.6% in warm wall time.

## First sequence

| Shows | Profile | States | First CPU | First wall | Four calls CPU | Four calls wall | Peak MiB |
|---:|---|---|---:|---:|---:|---:|---:|
| 1,000 | Unrestricted | Missing | 1.45 / 3.43 | 1.06 / 3.01 | 5.56 / 3.48 | 4.18 / 3.06 | 15.8 / 13.6 |
| 1,000 | Restricted | Missing | 2.66 / 4.63 | 2.37 / 4.33 | 10.6 / 4.69 | 9.45 / 4.38 | 13.4 / 13.9 |
| 1,000 | Unrestricted | Populated | 1.45 / 3.38 | 1.06 / 2.95 | 5.63 / 3.43 | 4.13 / 3.00 | 11.6 / 12.1 |
| 1,000 | Restricted | Populated | 2.69 / 4.63 | 2.38 / 4.28 | 10.5 / 4.69 | 9.44 / 4.33 | 14.1 / 12.4 |
| 10,000 | Unrestricted | Missing | 14.1 / 16.3 | 10.4 / 12.5 | 55.8 / 16.3 | 41.3 / 12.5 | 29.3 / 30.4 |
| 10,000 | Restricted | Missing | 26.4 / 28.9 | 23.5 / 26.0 | 104.9 / 28.9 | 93.5 / 26.1 | 27.8 / 28.7 |
| 10,000 | Unrestricted | Populated | 14.0 / 17.0 | 10.3 / 12.8 | 55.2 / 17.0 | 40.9 / 12.9 | 20.8 / 21.7 |
| 10,000 | Restricted | Populated | 26.5 / 28.6 | 23.6 / 25.7 | 105.1 / 28.6 | 93.7 / 25.7 | 22.6 / 23.4 |
| 50,000 | Unrestricted | Missing | 76.0 / 78.2 | 58.2 / 60.3 | 302.9 / 78.2 | 231.7 / 60.3 | 69.5 / 70.5 |
| 50,000 | Restricted | Missing | 141.3 / 143.1 | 126.7 / 128.3 | 563.2 / 143.2 | 505.0 / 128.4 | 60.8 / 61.6 |
| 50,000 | Unrestricted | Populated | 76.1 / 80.2 | 58.3 / 61.2 | 303.0 / 80.3 | 231.9 / 61.3 | 35.4 / 36.2 |
| 50,000 | Restricted | Populated | 141.6 / 146.6 | 127.3 / 129.9 | 560.7 / 146.7 | 503.1 / 130.0 | 33.4 / 34.1 |

## Warm medians

| Shows | Profile | States | First CPU | Next CPU | Back CPU | Jump CPU | Pair CPU |
|---:|---|---|---:|---:|---:|---:|---:|
| 1,000 | Unrestricted | Missing | 1.38 / 0.014 | 1.36 / 0.022 | 1.35 / 0.017 | 1.35 / 0.014 | 7.36 / 7.44 |
| 1,000 | Restricted | Missing | 2.62 / 0.017 | 2.63 / 0.015 | 2.62 / 0.014 | 2.62 / 0.013 | 11.6 / 11.7 |
| 1,000 | Unrestricted | Populated | 1.36 / 0.015 | 1.35 / 0.014 | 1.35 / 0.015 | 1.34 / 0.015 | 1.95 / 1.99 |
| 1,000 | Restricted | Populated | 2.60 / 0.015 | 2.60 / 0.016 | 2.60 / 0.017 | 2.60 / 0.018 | 3.28 / 3.32 |
| 10,000 | Unrestricted | Missing | 14.0 / 0.021 | 14.0 / 0.019 | 14.0 / 0.013 | 13.9 / 0.018 | 81.1 / 81.3 |
| 10,000 | Restricted | Missing | 26.3 / 0.020 | 26.3 / 0.015 | 26.2 / 0.016 | 26.2 / 0.016 | 124.4 / 125.6 |
| 10,000 | Unrestricted | Populated | 13.8 / 0.019 | 13.8 / 0.019 | 13.8 / 0.013 | 13.7 / 0.013 | 20.5 / 21.0 |
| 10,000 | Restricted | Populated | 26.2 / 0.023 | 26.2 / 0.023 | 26.2 / 0.018 | 26.2 / 0.018 | 33.6 / 33.8 |
| 50,000 | Unrestricted | Missing | 75.7 / 0.027 | 76.0 / 0.019 | 76.0 / 0.016 | 75.9 / 0.019 | 420.5 / 421.0 |
| 50,000 | Restricted | Missing | 140.9 / 0.033 | 141.2 / 0.026 | 140.9 / 0.018 | 140.9 / 0.024 | 646.8 / 644.6 |
| 50,000 | Unrestricted | Populated | 75.8 / 0.027 | 76.3 / 0.022 | 76.1 / 0.016 | 76.3 / 0.020 | 117.1 / 117.6 |
| 50,000 | Restricted | Populated | 140.8 / 0.035 | 140.6 / 0.024 | 140.4 / 0.019 | 140.3 / 0.020 | 185.3 / 186.8 |

| Shows | Profile | States | First wall | Next wall | Back wall | Jump wall | Pair wall |
|---:|---|---|---:|---:|---:|---:|---:|
| 1,000 | Unrestricted | Missing | 1.02 / 0.013 | 1.01 / 0.021 | 1.01 / 0.016 | 1.00 / 0.013 | 7.25 / 7.30 |
| 1,000 | Restricted | Missing | 2.34 / 0.016 | 2.35 / 0.014 | 2.35 / 0.013 | 2.33 / 0.012 | 11.6 / 11.6 |
| 1,000 | Unrestricted | Populated | 1.02 / 0.014 | 1.00 / 0.013 | 0.999 / 0.013 | 1.01 / 0.013 | 1.84 / 1.86 |
| 1,000 | Restricted | Populated | 2.33 / 0.015 | 2.35 / 0.015 | 2.33 / 0.015 | 2.34 / 0.017 | 3.20 / 3.21 |
| 10,000 | Unrestricted | Missing | 10.4 / 0.020 | 10.3 / 0.018 | 10.3 / 0.012 | 10.3 / 0.017 | 79.9 / 80.0 |
| 10,000 | Restricted | Missing | 23.4 / 0.019 | 23.4 / 0.014 | 23.3 / 0.015 | 23.3 / 0.015 | 123.5 / 124.7 |
| 10,000 | Unrestricted | Populated | 10.2 / 0.018 | 10.2 / 0.018 | 10.2 / 0.012 | 10.2 / 0.012 | 19.3 / 19.7 |
| 10,000 | Restricted | Populated | 23.3 / 0.022 | 23.4 / 0.023 | 23.3 / 0.017 | 23.3 / 0.018 | 32.6 / 32.9 |
| 50,000 | Unrestricted | Missing | 57.9 / 0.026 | 58.0 / 0.018 | 58.0 / 0.015 | 57.9 / 0.018 | 414.5 / 415.0 |
| 50,000 | Restricted | Missing | 126.2 / 0.031 | 126.4 / 0.026 | 126.4 / 0.016 | 126.2 / 0.023 | 641.8 / 639.7 |
| 50,000 | Unrestricted | Populated | 57.9 / 0.025 | 58.4 / 0.020 | 58.2 / 0.014 | 58.2 / 0.019 | 111.1 / 111.6 |
| 50,000 | Restricted | Populated | 125.7 / 0.033 | 125.8 / 0.022 | 125.6 / 0.018 | 125.6 / 0.019 | 180.2 / 181.2 |

## Repeat and watch checks

I repeated the run with the [candidate](2026-12-26-library-pagination-repeat-after.json)
first and the [baseline samples](2026-12-26-library-pagination-repeat-before.json)
second, using the saved baseline executable and fresh databases. The four calls used 38–74% less
CPU and 27–74% less wall time. The first page was still slower, with the largest
CPU increase at 50,000 shows of 7.7 ms. Warm CPU for the filtered pair changed by
−1.8% to +2.4%.

I also ran the [watch workload](README.md#watch-reads-and-upkeep) in that order.
To reproduce it, add `--refresh` to both run commands and compare the resulting
files. The [baseline](2026-12-26-library-pagination-refresh-before.json) and
[candidate](2026-12-26-library-pagination-refresh-after.json) each checked 180
filtered reads and all upkeep counts after playback, a scan and a change of day.
At 50,000 shows, warm read CPU rose 0.3–2.2% and wall time rose 0.2–1.4%.
Peak RSS was 181.6 MiB on both. Across all sizes the largest increase in
warm read CPU was 3.8%. These small changes do not establish a speedup for
filters. The watch queries and upkeep are unchanged.

## Final check

After simplifying the tests and stopping the size check early for oversized
listings, I ran the original workload again at `d66f8ea87`. Compare the
[final samples](2026-12-26-library-pagination-final.json) with the same
`b770ebea8` baseline. All 72 sequences passed. The four unfiltered calls saved
38–75% of CPU and 26–75% of wall time. The first page alone cost 1.0–11.6 ms
more CPU. Warm CPU for the filtered pair changed by −0.2% to +3.2%.

At 50,000 shows with limits, the four calls took 142.4 ms CPU and 127.9 ms
wall with missing states, and 153.3 ms CPU and 136.2 ms wall with populated
states. The reader peaked at 61.7 and 34.3 MiB respectively, about 0.9 MiB
above baseline in both cases.

## Where it helps

SQLite's title index orders the stored text. A cursor uses the folded title,
including Bosh's grouping of punctuation and other scripts. Seeking directly in
that index could skip works, and exact totals and positions still need the profile's
visible set. Keeping one sorted set lets the next request search it by the same key
and copy just the page. There is no new index or migration.

The catalog keeps at most 8 MiB of key and access buffers for one listing. A larger
listing, a different profile or order, a change to access, or any database write
can require another full read and sort. This includes unrelated writes. Readers
already using an older set can finish while a replacement is built. The limit
does not cover those in-flight reads, SQLite or allocator overhead.

Filtered and time-dependent orders still read and sort their keys on each request.
Asking for counts with a page still counts the whole visible set. The separate
letters endpoint still reads all its keys. The benchmark times ascending title order
with short titles and no competing requests or writes. It measures neither the
frequency of reuse on a busy server nor HTTP, card details or drawing the grid.
The other eligible orders and descending pages have correctness tests only.
