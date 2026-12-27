# Preparing both card widths from one decode

On December 26, 2026, preparing 16 cold pairs of cards took 35% less
elapsed time. The median over seven runs fell from 1,480 to 967 ms.
CPU time for the whole test fell 28% (1.45 to 1.04 s). The decoder ran
32 times before and 16 after. Each run wrote the same 2,311,936 bytes
of cards and checked every copy against a separate resize.

In the [scan and browse workload](2026-12-26-scanning-artwork.md),
the median time from starting the walk that added posters through the
last card fell 24%, from 422 to 319 ms. **The scan itself took longer**
(141 to 150 ms). The scanner runs alongside the worker, which can now
write more cards during the walk. These timings don't isolate the cause
of the longer walk or predict scan speed on a network share.

The median of each run's page p95 during that interval was 1.066 ms
before and 1.109 ms after. The first three baseline runs had faster
page reads than later runs of either build. In the last eight runs,
with the builds interleaved, p95 medians were 1.122 and 1.108 ms.
There was no consistent improvement in browse latency. Fewer pages
fit in the shorter interval, and all had the same 48 movies, order
and total. All 24 cards were present and byte-identical to fresh resizes.

Median peak resident memory for the isolated test rose from 36.16 to
36.53 MiB. For the scan test it went from 45.09 to 44.83 MiB. The
ranges overlap in both cases. Peaks include setup and reference renders.
They measure this fixture, not the server's worst case.

## What shares a decode

Both sizes use the original pixels. The worker sends the first card for
writing before scaling the second. It counts that output and the cache
writer's copy against the same 192 MiB limit. If the second won't fit,
it takes a separate turn with its own size check. The decoded original
never waits for a cache write, a lock or another turn. A single worker,
a busy resize slot or a request already making a copy can also mean
separate turns. Cached cards need no decode.

## Repeating the measurements

Use jq and the pinned Rust toolchain from the repository root. These runs used
a shared Apple M1 Max with 32 GiB of memory, macOS 27.2.1 and a local
disk. A is `5b84e08ff` (the test on `ed62dd72c`), B is `fe9e7a24b`.
Build each in turn and save the two executables Cargo names, so compiler
work stays outside the measurements. Use a common temporary directory
for the two builds.

```sh
export CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
out=$(mktemp -d)
# Run this block first on A with build=A, then on B with build=B.
build=A
scan=$(cargo test --locked --release -p scan --test it --no-run --message-format=json |
  jq -r 'select(.target.name == "it" and .executable != null) | .executable')
meta=$(cargo test --locked --release -p metadata --lib --no-run --message-format=json |
  jq -r 'select(.target.name == "metadata" and .executable != null) | .executable')
cp "$scan" "$out/$build-scan"
cp "$meta" "$out/$build-meta"

# Run each test alone. The first three A trials preceded the production edit.
for build in A A A B B B A B B A A B B A; do
  /usr/bin/time -l "$out/$build-meta" preparing_large_cards --ignored --nocapture
  /usr/bin/time -l "$out/$build-scan" browsing_during_scans --ignored --nocapture
done
```

The [isolated test](../crates/metadata/src/resize/bench.rs) generates
one 2000 by 3000 JPEG and renders independent references before starting
its timer and decode count. It prepares 240 and 480 pixel widths in
16 fresh cache directories with two pool threads and two runtime workers.
It waits for each pair's writes, reads from the cache and checks both
answers inside the timer. Only test builds count calls to the decoder.

The [scan test](../crates/scan/tests/it/scan.rs) uses 512 local folders,
12 different 780 by 1170 JPEGs (1,213,304 bytes), the same worker counts
and a reader asking for the first page continuously. Walk measures the
poster import. Last card, pages and page p95 cover that walk through
the final cache check and the page in progress. Only the background
worker can populate the cache. Both CPU columns sum user and system
seconds from macOS time, and both RSS columns give peak bytes for the
whole corresponding test process. For the scan this includes the reader,
fixture setup, unchanged walks and output checks. Times are observations
and never gate CI.

## Samples in run order

| Build | Decodes | Pairs ms | CPU s | RSS bytes | Walk µs | Last card ms | Pages | Page p95 µs | Scan CPU s | Scan RSS bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| A | 32 | 1436.193 | 1.43 | 37912576 | 133821 | 413.66 | 741 | 639 | 3.94 | 47169536 |
| A | 32 | 1436.437 | 1.39 | 37371904 | 132761 | 414.959 | 726 | 665 | 3.98 | 47988736 |
| A | 32 | 1445.768 | 1.42 | 38748160 | 150116 | 435.136 | 757 | 852 | 4.1 | 49004544 |
| B | 16 | 979.444 | 1.05 | 38912000 | 161311 | 321.911 | 488 | 1139 | 4.12 | 47251456 |
| B | 16 | 966.735 | 1.04 | 38305792 | 147325 | 317.114 | 486 | 1132 | 4.18 | 47005696 |
| B | 16 | 973.12 | 1.04 | 38305792 | 161646 | 327.954 | 527 | 1102 | 4.1 | 46989312 |
| A | 32 | 1497.218 | 1.47 | 38797312 | 147189 | 421.835 | 617 | 1158 | 4.26 | 47087616 |
| B | 16 | 971.607 | 1.04 | 38256640 | 145815 | 318.957 | 491 | 1109 | 4.05 | 47022080 |
| B | 16 | 958.389 | 1.03 | 38223872 | 149458 | 314.356 | 483 | 1107 | 3.98 | 46333952 |
| A | 32 | 1487.437 | 1.46 | 38060032 | 138927 | 421.683 | 668 | 1086 | 4.24 | 47775744 |
| A | 32 | 1479.816 | 1.46 | 37502976 | 140878 | 428.325 | 697 | 1066 | 4.21 | 47169536 |
| B | 16 | 961.928 | 1.03 | 39845888 | 150482 | 321.458 | 489 | 1152 | 4.0 | 47448064 |
| B | 16 | 960.154 | 1.03 | 38961152 | 151803 | 318.768 | 512 | 1075 | 4.03 | 45563904 |
| A | 32 | 1484.972 | 1.45 | 37470208 | 140733 | 425.944 | 628 | 1164 | 4.25 | 47284224 |
