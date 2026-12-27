# Seeking, resume and live startup, 2026-12-27

PERF19, #1059 and the two PF1 investigations in #490. Follow the
[playback instructions](README.md#playback-to-first-frame) on both revisions. The baseline is
`4750098cb`, the candidate `194f9469f`. Both use the same debug server and managed transcoder
with a production web build, local disk, Apple M1 Max, 32 GiB, macOS 27.2.1, Rust 1.99.1,
Node 22.23.1, Bun 1.4.4 and FFmpeg 9.0.2. The clips and live feeds are synthetic and local.

## Direct playback

All three headless browsers reported H.264 and AAC support for MP4 and Media Source Extensions.
All three played the MP4 directly, with the requested copy and start. Each build has 30 plays,
30 seeks and 30 resumes per browser. Tables include the first run and use milliseconds,
medians and nearest-rank p95. The 90 ms count describes the slow group in the
[earlier investigation](2026-12-26-first-frame.md). It isn't a pass condition.

**Reproducing the first picture.** In an initial pilot before the player edits, Chromium trial 4
and WebKit trial 19 both returned frame 1 at zero with the red mark despite the 68 s decision.
Their stops saved 68,298 and 68,313 ms. Firefox had four first callbacks at zero with no readable
mark and another unreadable mark at 68 s. All 90 stops saved the advanced position.
Some pilot runs overlapped. The comparisons below use separate runs, one browser at a time.

**Why it happens.** The server returns the right place. The browser can submit the first
picture of the file before it finishes the seek made on `loadedmetadata`. In a separate
Firefox probe on the generated MP4 with 20 loads per method, setting `currentTime` on
attachment still gave one zero timestamp. A time fragment gave seven. The player now keeps the picture out of
view while that initial seek is in progress. It makes the same seek and sends the same reports.
No extra play call, timeout or change to how playback is chosen.

A frame callback gives a media timestamp and an expected display time. A canvas read checks
the mark at callback time. Where a callback comes while the video is hidden, the runner keeps it,
checks the mark when the seek completes and also takes the first callback with the video visible.
That later callback can overstate the wait. For instance, in Chromium the picture was already
blue at 47.1 ms on one resume and the next callback put the following frame at 145.1 ms.

| Browser | Build | Visible callback median / p95 | Seek complete median / p95 | First count above 1 | Hidden samples | Failed resumes |
|---|---|---:|---:|---:|---:|---:|
| Chromium 159.0.8154.6 | [Before](2026-12-27-seeking-before-chromium.json) | 43.5 / 44.9 | 44.5 / 46.7 | 30 | 0 | 0 |
| | [After](2026-12-27-seeking-after-chromium.json) | 43.5 / 47.2 | 44.8 / 47.1 | 30 | 1 | 0 |
| Firefox 159.0 | [Before](2026-12-27-seeking-before-firefox.json) | 71.4 / 82.9 | 61.0 / 70.0 | 26 | 0 | 4 |
| | [After](2026-12-27-seeking-after-firefox.json) | 74.2 / 81.2 | 61.5 / 71.0 | 24 | 6 | 0 |
| WebKit 27.2 | [Before](2026-12-27-seeking-before-webkit.json) | 87.0 / 91.0 | 97.0 / 101.0 | 0 | 0 | 0 |
| | [After](2026-12-27-seeking-after-webkit.json) | 292.0 / 307.0 | 98.0 / 100.0 | 0 | 25 | 0 |

The four Firefox baseline failures are included. All four callbacks carried a zero
timestamp and the canvas had no readable mark. On the candidate the six zero timestamps
were all hidden. The canvas read blue at seek completion on all six. Three earlier Firefox
candidate attempts stopped at resume 10 on a request failure. The first recorded no code.
The next two reported `NS_ERROR_PARSED_DATA_CACHED` on a media request. Those incomplete
runs are excluded. The runner now retains such samples when it gets a picture and still
exits unsuccessfully. The complete run had no request failures.

Further diagnostics during compilation are outside the timing tables. Firefox reported the
same code on two of 12 candidate resumes and one of 15 in a second run. All 27 had the right
visible frame and saved position. In the second run the request for bytes from zero had
already received HTTP 206. That trial showed blue at 68,000 ms and saved 68,297 ms. A repeat
of 15 on the baseline had no request failure, three zero timestamps and one more unreadable
mark. The cause of the request failures remains uncertain.

**Saved positions.** All 180 resumes in the tables started from a verified 68,000 ms in
the catalog. All 180 stops saved the advanced position within 3 ms of the video clock at
the press. Saved positions ranged from 68,287 to 68,486 ms before and 68,286 to 68,366 ms
after. Firefox and WebKit exposed the stop report body. The saved value matched it exactly.
Chromium omitted the body, so the check used the response and the catalog read.

In WebKit all 25 hidden pictures already had the 68 s timestamp and the right mark. All 25
were blue when revealed. The longer time to a callback with the video visible is real.
The browser could show the correct picture at seek completion, about 10 ms after the baseline
callback. These tests can't tell exactly when it reached the screen. In Chromium every first
callback in the comparison had a count of two. It could have missed an earlier picture.

## Seeking to 45 seconds

| Browser | Build | Frame median / p95 | Seek complete median / p95 | Frames at or above 90 ms | Count gaps |
|---|---|---:|---:|---:|---:|
| Chromium | Before | 16.8 / 110.5 | 18.2 / 19.8 | 8/30 | 8 |
| | After | 16.6 / 110.6 | 19.0 / 20.0 | 5/30 | 5 |
| Firefox | Before | 20.9 / 24.7 | 9.0 / 10.0 | 0/30 | 30 |
| | After | 21.3 / 24.2 | 9.0 / 11.0 | 0/30 | 29 |
| WebKit | Before | 75.5 / 108.0 | 100.5 / 132.0 | 9/30 | 0 |
| | After | 78.0 / 108.0 | 101.5 / 135.0 | 10/30 | 0 |

All 13 slow Chromium samples were at 45,042 ms, one frame after the target. In each, the
presented count jumped by two since the last callback before pointer release. The other
47 gave 45,000 ms and advanced by one. The seek itself finished quickly in both groups.
WebKit's slower callbacks still had the exact target. A count gap alone can't identify
which frames the callback missed or show that playback stalled. Firefox often skipped counts
despite returning 45,000 ms. These runs don't establish a change in the rate. The seek bar
and ordinary seeking are unchanged.

## Remux, conversion and live playback

Chromium completed all 54 actions per build with the expected methods, streams, positions
and marks. Six samples per action make p95 the maximum. The last two rows measure when
playback starts moving. The others measure the first frame callback.

| Action | [Before](2026-12-27-seeking-before-full.json) median / p95 | [After](2026-12-27-seeking-after-full.json) median / p95 |
|---|---:|---:|
| Remux seek | 19.0 / 20.7 | 18.5 / 20.3 |
| Transcode seek | 719.0 / 737.7 | 723.4 / 728.7 |
| Remux resume at 72 s | 225.2 / 235.2 | 224.1 / 226.2 |
| Red picture | 346.8 / 357.8 | 345.9 / 349.6 |
| Blue picture | 349.2 / 354.1 | 348.0 / 350.9 |
| Red playing | 2291.4 / 2296.5 | 2190.1 / 2192.7 |
| Blue playing | 2295.0 / 2296.4 | 2191.6 / 2195.6 |

The two channels started moving about 100 ms sooner with the same two-second minimum.
The player checks every 50 ms while starting, then stops that timer. A stall still gets
four seconds of buffer, checked every 250 ms. The playing event saw 2,133 ms buffered
before and 2,125 ms after. The gain depends on when the data arrives relative to each check.
Neither remux nor conversion shows a clear gain. Both gave the picture at 45,000 ms.
The server, encoder settings and read-ahead policy are unchanged.

This covers a local 320×180 workload with raw live streams, 100 ms bursts and one viewer.
It doesn't measure remote libraries, constrained networks, 4K fallback, native Safari or a TV.
The real-device parts of [CLI-3, CLI-7 and CLI-20](../specs/hand-checks.md) remain hand checks.
