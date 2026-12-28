# Delivering posters to the browser

PERF36, part of #1080. With 48 requests for missing poster sizes, limiting
how far the server reads ahead cut median peak resident memory **68%**,
from 169.9 to 54.9 MiB. The last response took 7 ms longer. Posters in the
browser showed no consistent speedup.

## Where the memory went

The server already resizes at most two pictures at a time. Each request
could read, hash and hold a full original while it waited. For a missing
copy whose dimensions are known, the server now reads one original ahead
per resize slot. Canceling before that read starts saves the read
and hash. Once a resize starts it finishes and the server keeps the result.
The limit excludes originals already in memory, including those the server
has to read to find their dimensions. It doesn't bound the whole process.

Seven runs per build of the release test, with 48 simultaneous requests
for distinct 2,807,465-byte JPEGs. The server decoded 48 originals every
time and returned 447,279 bytes per poster, identical to an independent
resize. Except for the range, each value is the median of seven runs. Within
each run, p95 is the 46th of 48 completion times in increasing order.

| Release test | Before | After |
| --- | ---: | ---: |
| Peak resident memory (MiB) | 169.9 | 54.9 |
| Range of peaks (MiB) | 164.1–174.5 | 53.7–55.9 |
| Process CPU (s) | 2.64 | 2.64 |
| Median response (ms) | 605 | 609 |
| p95 response (ms) | 1,095 | 1,104 |
| Last response (ms) | 1,144 | 1,151 |

The memory saving held across every run. The small increase in p95 is
a cost worth watching on slower storage. Taking a resize slot before
reading would save another two originals but could leave both processors
waiting for disk. Reading ahead still lets reads overlap the resizes.
Raising concurrency would allow more decoded originals in memory. Keeping
the existing widths, quality and encoder preserves the bytes and cache keys.

## When posters appear

The production client ran against a debug server, as in the
[grid measurements](2026-12-27-grid.md). The debug server makes cold resizes
especially expensive. The comparison applies only to these builds on
this machine. The release test above
isolates server work without HTTP or the browser.

Milliseconds from navigation, median / p95 (nearest rank) across 120
posters per condition, 12 in each of ten visits. Posters on one page
often appear in the same frame, so the 120 samples aren't independent.

| Cache state | Onset before | Onset after | Paint before | Paint after |
| --- | ---: | ---: | ---: | ---: |
| Cold | 1,454 / 2,154 | 1,482 / 2,154 | 1,952 / 2,660 | 1,980 / 2,656 |
| Prepared | 504 / 520 | 504 / 520 | 1,008 / 1,028 | 1,012 / 1,028 |
| Repeat | 470 / 471 | 470 / 487 | 976 / 980 | 980 / 996 |

Cold median onset rose 28 ms. Taking the median within each visit first
gave 1,470 and 1,465 ms instead. The first poster began appearing at
779 and 771 ms respectively and the last at 2,154 ms on both builds
(medians across visits). The repeat p95 rose by a frame, with one slower
visit. Repeat visits transferred no poster bytes and skipped server resizing.

The client chose 480 pixels for all 12 images. Each page had 625,566
bytes of poster bodies. The combined SHA-256 in both runs was
`30cc02a4c09036b082a536341d3e874e9df5b1bae99dfdfa3927e411a912e530`. Values below are medians per visit. Memory is in MiB,
times in milliseconds. The small grid's server memory readings include
the scanner and earlier visits, so they don't isolate the change.

| Visit | Server CPU | Server RSS | Renderer tasks | JS heap | Decode | Poster transfer (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Cold before | 3,410 | 170.7 | 213 | 6.49 | 11.7 | 629,166 |
| Cold after | 3,415 | 167.1 | 209 | 6.50 | 11.7 | 629,166 |
| Prepared before | 100 | 170.9 | 178 | 6.38 | 12.8 | 629,166 |
| Prepared after | 100 | 167.1 | 178 | 6.37 | 13.1 | 629,166 |
| Repeat before | 40 | 170.9 | 164 | 6.30 | 15.1 | 0 |
| Repeat after | 40 | 167.2 | 166 | 6.91 | 14.7 | 0 |

## Following one page's requests

At most five poster requests overlapped from request start to response end
on every cold and prepared visit. With two resize slots, a cold request
spent most of its time waiting for the first byte. Transfer on loopback
was short. There were 12 browser decode events on every visit, even with
a warm HTTP cache. Times below pool the same 120 posters per condition.

| Interval (ms), median / p95 | Before | After |
| --- | ---: | ---: |
| Cold resource start to request start | 287 / 1,108 | 288 / 1,106 |
| Cold request start to cache write | 549 / 827 | 550 / 827 |
| Cold cache write to first byte | 7.2 / 11.6 | 7.6 / 11.6 |
| Cold first byte to response end | 0.3 / 0.4 | 0.3 / 0.4 |
| Prepared request start to first byte | 2.0 / 2.9 | 1.9 / 2.8 |
| Prepared first byte to response end | 0.5 / 0.8 | 0.6 / 0.9 |

With 12 independent requests for the **same** missing copy, median / p95
time to the full body went from 285 / 291 to 282 / 290 ms. With 12
**distinct** misses it went from 975 / 1,661 to 974 / 1,660 ms. Median
server CPU per burst was 290 and 280 ms for one picture, 3,330 ms on
both builds for 12. These requests include automation overhead. The server
already makes a copy once under its lock. The measurements gave no reason
to add another cache of responses.

## Measuring a library opening

The [runner](../tools/artwork-delivery.mjs) starts a temporary server on
loopback, completes setup and scans 12 one-frame movies with distinct
1000 × 1500 JPEGs. It waits for the scanner's 480-pixel copies and keeps
their bytes as references. Chromium uses the production client at
1536 × 1100 and twice the pixel density, signed in as an administrator,
with service workers blocked. Each round opens the library three times.

- **Cold** starts with a new browser context and removes the 480-pixel
  copies. The server still knows the original dimensions from the scan.
  Its operating system may have the originals in memory.
- **Prepared** opens a fresh browser context with the copies in place.
- **Repeat** opens a new page in that same context with the HTTP cache warm.

Both times start at navigation. Onset is the first animation frame sample
where the image has loaded, has the client's loaded class and passes the
browser's visibility and opacity checks. This approximates the start of the
fade. Paint uses Chromium's Element Timing render time for each image in
the viewport. In this run that signal came near the end of the 500 ms
fade. Neither tells when pixels reached a physical display.
Resource Timing gives request and response times, body
lengths and transfer sizes. The latter include Chromium's allowance for
headers. A browser cache hit has zero transfer size.

The server timestamps a copy just before writing it. Subtracting the
browser's request start from that timestamp approximates the time through
access checks, the queue, reading, hashing, decoding, resizing and encoding.
It includes loopback and clock error. Time from there to the first response
byte includes writing, syncing and publishing the copy. These intervals
overlap across requests.

Chromium's renderer task time and JavaScript heap exclude native image
buffers. The sum of “Decode Image” trace durations includes other images
in the page and can overlap across threads. Server CPU is the change in
process CPU time reported by ps, rounded to hundredths of a second on
macOS. Resident memory is sampled at the end of each visit.

After each trio of visits, 12 concurrent authenticated HTTP requests ask
for one missing copy, then 12 ask for distinct missing copies. Each response
must be the prepared JPEG byte for byte. The runner checks the cache policy,
then outside the timed work verifies an old version, a matching ETag and a
profile denied the library with and without that ETag. Both builds returned
the current bytes with revalidation for the stale URL, 304 for a matching
tag and 404 with no storage allowed for both restricted requests.

## Repeating the measurements

These runs used Apple silicon, macOS 27.2.1, Rust 1.99.1, Bun 1.4.4,
Node 22.23.1, FFmpeg 9.0.2 and headless Chromium 159.0.8154.6. They
exclude network shares, outside services and physical phones and TVs.
The commands also need jq. Timings never decide whether a test passes.
For the baseline use `7efa7c66a` with the runner and the
[ignored test](../crates/metadata/src/resize/bench.rs) from this change.
Run from the repository root for each build. Save each build's results
separately. Keep builds and other tests outside the measurements.

```sh
export CARGO_BUILD_JOBS=3
bun install --frozen-lockfile
(cd web && bun install --frozen-lockfile && bun run build)
(cd site && bun install --frozen-lockfile)
node site/node_modules/playwright-core/cli.js install chromium
cargo build --locked -p bosh
node tools/artwork-delivery.mjs 10 > visits.jsonl

export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
binary=$(cargo test --locked --release -p metadata --lib --no-run --message-format=json |
  jq -r 'select(.target.name=="metadata" and .executable!=null) | .executable')
/usr/bin/time -l "$binary" --ignored --exact resize::bench::delivering_posters --nocapture
```

Run the ignored test alone so the decode counter and peak resident memory
belong to this process. Each run stores 48 originals with identical pixels
and distinct JPEG comments, remembers their dimensions and requests their
480-pixel copies together. Two runtime workers and two processor threads
serve the requests. Times run from the start of the burst through each
response, including cache writes. Each copy must match a separate 480 × 720
render. The process CPU and peak resident memory include setup, that
reference and byte checks.

## Samples

The [samples](2026-12-27-artwork-delivery.json) give the ten rounds
in order per build, before first, then after. The runner changed how it
looks up the finished measurements after tracing and cleans up temporary
files between builds. The requests and timed portions stayed the same.
After both runs the observer stopped trimming and restoring the origin
in its image URL lookup.
Each visit gives server CPU in milliseconds, RSS in KiB, task time in
milliseconds, heap in bytes and decode durations in microseconds. Resource
times are milliseconds relative to navigation, sizes in bytes. The two
direct request groups per round give elapsed milliseconds in request order.
Values are rounded to three decimal places.

For the release test, save each binary before building the next. Run the
test command once per sample, choosing the binaries in order
A A A B A B B A B B A B A B, where A is before and B after. The first
three runs preceded the production edit. The `burst` samples give the run
number, user and system CPU seconds, peak resident bytes and sorted
completion times in microseconds.
