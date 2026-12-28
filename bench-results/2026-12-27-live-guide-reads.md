# Live TV guide reads and channel jumps, December 27, 2026

On 5,000 channels, a three-hour page of 100 rows took 1.66 ms at
the median, down from 5.09 ms. Jumping to the last number took
2.32 ms, down from 38.94 ms. The first response in each of 16
cases had the same JSON digest in both builds, twice.

## Measurements

Release builds on an Apple M1 Max with macOS 27.2.1, Rust 1.99.1
and local SQLite. The before build is `b5944e744` with the same
workload. The final fixture shares a fixed clock between Live and
its connections and spells out each time window. Each case runs alone, with other builds and checks paused.
After three warm-ups the fixture times 40 serial calls to
`Live::guide_for` or `Live::place_of`. The median averages samples
20 and 21 in sorted order. The p95 is sample 38.

Latency in milliseconds excludes opening the database, dropping the
answer, hashing and serialization. CPU seconds and peak resident
memory (MiB) cover the entire reader process, including startup,
warm-ups and one JSON digest, excluding fixture creation. CPU is
rounded to hundredths of a second per user and system counter, so
0.00 means below the reporting resolution. Small differences in peak
memory can reflect the process and SQLite caches.

The table gives the first pair. Repeating in reverse order gave
5.08 to 1.63 ms for the same page and 39.04 to 2.33 ms for the last
number. The small single-channel case had no consistent gain. It went
from 0.150 to 0.175 ms here and 0.108 to 0.103 ms on repeat.
The largest window returned 14,400 programs faster in both runs, at
a cost of 0.12–0.14 more CPU seconds across 43 calls and 1.6–2.0 MiB
more peak memory. The common three-hour page used less CPU.

| Channels | Case | Before median / p95 | After median / p95 | CPU before / after | MiB before / after |
|---:|---|---:|---:|---:|---:|
| 24 | single | 0.150 / 0.295 | 0.175 / 0.266 | 0.02 / 0.01 | 14.8 / 14.8 |
| 24 | page | 1.138 / 1.336 | 0.377 / 0.505 | 0.06 / 0.03 | 15.2 / 15.6 |
| 24 | wide | 4.712 / 4.828 | 4.117 / 4.218 | 0.31 / 0.34 | 17.2 / 17.4 |
| 24 | empty | 0.920 / 0.955 | 0.168 / 0.201 | 0.04 / 0.01 | 13.7 / 14.2 |
| 24 | early | 0.100 / 0.137 | 0.017 / 0.022 | 0.01 / 0.00 | 14.4 / 13.2 |
| 24 | late | 0.101 / 0.140 | 0.024 / 0.030 | 0.01 / 0.00 | 14.5 / 13.3 |
| 24 | missing | 0.099 / 0.149 | 0.024 / 0.028 | 0.01 / 0.00 | 14.5 / 13.2 |
| 24 | filtered | 0.091 / 0.121 | 0.024 / 0.031 | 0.01 / 0.00 | 13.7 / 13.4 |
| 5000 | single | 0.798 / 0.852 | 0.458 / 0.513 | 0.04 / 0.02 | 15.1 / 14.4 |
| 5000 | page | 5.089 / 5.181 | 1.663 / 1.769 | 0.24 / 0.10 | 17.4 / 17.1 |
| 5000 | wide | 19.626 / 19.808 | 17.357 / 17.761 | 1.28 / 1.42 | 31.5 / 33.5 |
| 5000 | empty | 4.203 / 4.322 | 0.959 / 1.006 | 0.20 / 0.05 | 16.7 / 16.3 |
| 5000 | early | 0.875 / 0.896 | 0.743 / 0.751 | 0.04 / 0.04 | 13.8 / 14.6 |
| 5000 | late | 38.942 / 39.556 | 2.319 / 2.327 | 1.80 / 0.10 | 15.1 / 14.7 |
| 5000 | missing | 38.966 / 39.124 | 2.326 / 2.337 | 1.80 / 0.10 | 15.0 / 14.7 |
| 5000 | filtered | 23.639 / 23.753 | 1.603 / 1.615 | 1.08 / 0.07 | 15.5 / 15.0 |

Each lineup has two groups, one for even numbers and one for odd.
All channels are shown. Each has 144 half-hour news programs, for
3,456 or 720,000 programs in all. The fixture gathers statistics
and reopens the same databases for both builds.

- `single` reads one channel by ID for three hours. `page` asks for 100
  rows for the same window, returning 24 or 100. `wide` takes the full
  three days. `empty` ends at the first program's start.
- `early`, `late` and `missing` jump to the first, last and absent
  numbers. `filtered` looks for the last number with a profile limited
  to the even group and a search for “TV” matching every name.
  This exercises the Live method directly. The jump route itself
  accepts group, favorites and recent filters.

These are local reads. They exclude HTTP, the browser, provider calls,
imports and contention with other viewers.

## Work per request

Counting SELECT statements sent by Live, a guide used two for the
channel page and count, then one per returned channel. It now sends
three for a populated page of 24 or 100 rows, down from 26 or 102.
An empty channel page still skips the program query. At offset zero
a filter by channel ID can match at most one row, so the player now
needs two statements instead of three, or just one if the channel
is absent. Later offsets still count to distinguish a missing channel
from a channel on the previous page.

With the program batch alone the large single-channel median went
from 0.800 to 0.821 ms. Skipping this count brought it to 0.458 ms.

A jump used two statements per 200 channels visited.
The large late and missing jumps went from 50 statements to one,
the filtered jump from 26 to one and the first channel from two to one.

The guide sends only the page's channel IDs. SQLite finds the start
of the 501st overlapping program for each channel, if any, and uses it
as the exclusive end for that channel. The extra lookup reads some
program keys twice. Both reads use the existing primary key on guide,
channel and start. Rust streams programs into their rows by lineup ID,
so two channels sharing one listing each get their own programs and
the result keeps the channel page's order.

The jump numbers the filtered rows in the same order as the channel
page. SQLite sorts those rows and can stop numbering at the first
exact match. It no longer returns the other channels' details to Rust
or repeats the count. No new index or persistent cache is needed.

## Repeat

Use two clean checkouts, one at `b5944e744` with the new
[fixture](../crates/live/tests/it/view.rs) and its `mod view;` line in
`crates/live/tests/it/main.rs` copied over, and one at this revision.
Run from each root, on the same idle machine. Keep the same temporary
directory in both shells and seed it just once. Build each test program
before timing it.

```sh
export BOSH_LIVE_BENCH=$(mktemp -d)  # once, before the first build
export CARGO_BUILD_JOBS=3
cargo test --release -p live --test it --no-run
# Set EXE to the executable printed by Cargo for this checkout.
for CHANNELS in 24 5000; do
  export CHANNELS
  CASE=seed "$EXE" --exact view::guide_reads --ignored  # first checkout only
done
for CHANNELS in 24 5000; do
  export CHANNELS
  for CASE in single page wide empty early late missing filtered; do
    export CASE
    /usr/bin/time -l "$EXE" --exact view::guide_reads --ignored --nocapture
  done
done
```

Each process prints an `answer` line with the SHA-256 digest of the
first JSON response and an `ms` line with the median and p95. Compare
the answer lines across builds. On macOS add user and system seconds
for CPU and divide maximum resident bytes by 1,048,576 for MiB.
