# Remux buffering, 2026-12-27

PERF34, #1080. Returning to a buffered picture at 4 Mbps can still leave
the player waiting a few seconds later. Asking for the video after that
picture first removed a pause of about 0.9 seconds. We kept this change.

[PERF22](2026-12-27-constrained-streaming.md) stopped an
unneeded segment download when seeking back. [PERF27](2026-12-27-remote-playback.md)
overlapped the first playlist request with loading hls.js. Both found a
pause after seeking to 22.5 s at 4 Mbps. It takes about 2.6 s to get the
next four seconds of video and only 1.5 s to play to that boundary.
This is a different wait. It remains,
as does the time to start a remux at 3 Mbps. Both experiments with
progressive loading below had costs or lost their early start.

## How to repeat it

Use the [remux buffering runner](README.md#remux-buffering) on main
at `87ead33da40818dae79795046c68df3ba5c7670c`. Copy this change's
`tools/playback/` into the checkout. Use the same debug server and managed
transcoder throughout. Rebuild the production client between variants.
All samples record the base commit in `revision`. For the change kept here
apply this branch's `web/src/player/Playing.tsx` to main. For each experiment
start again from main and use the edits below. Run `--buffering` and
`--revisit` on main, the progressive candidate and the change kept here.

The tests used an Apple M1 Max with 32 GiB on macOS 27.2.1, local disk,
Rust 1.99.1, FFmpeg 9.0.2, Node 22.23.1, Bun 1.4.4 and headless Chromium
159.0.8154.6. Each run had a temporary server, user, browser context and
synthetic files. Only the browser's connection to loopback was limited.
Builds, checks and runs took turns.

## Returning to the opening

At 4 Mbps the [baseline](2026-12-27-remux-revisit-before.json) played
750 ms from the start, sought to 45 s and played another 750 ms. On
returning to 0.5 s it still had 3520 ms of video there. But segment 12
was coming in. The player let all 1,264,864 bytes arrive before fetching
segment 1 to follow the opening. The two downloads together took longer
than the 3520 ms left to play.

The [change](2026-12-27-remux-revisit-final.json) reuses the existing hls.js
restart for a backward seek. When a remux has less than one segment
of video before a gap, and the current download starts beyond the gap,
it cancels that download. It keeps the video already buffered. There is
no new play decision. With a longer buffer the player lets
the request finish. This uses the downloading segment's duration as an
estimate. It can't predict future bandwidth or keyframe spacing. It can
discard bytes from a nearly complete download that would have finished
in time and need them again if the viewer immediately jumps forward.

I repeated `--revisit` in reverse build order with
`/usr/bin/time -l node tools/playback/constrained.mjs --revisit` on the
[final build](2026-12-27-remux-revisit-final-repeat.json) and
[main](2026-12-27-remux-revisit-before-repeat.json). Across both orders the
return was buffered in all 12 plays. Main stalled six times in six plays
(869–924 ms, median 919 ms). The change canceled segment 12 at 375,000
to 388,500 bytes, asked for segment 1 and played through without a stall
in all six. Every play kept the same copied H.264 at 960×540 and AAC.
The last frame was within 21 ms of 10.5 s on both builds.

| Return to 0.5 s at 4 Mbps | Main | Final |
|---|---:|---:|
| First visible callback, ms | 93 / 95 | 95 / 95 |
| Clock 250 ms past target, ms | 328 / 341 | 328 / 345 |
| Presented frame 250 ms past target, ms | 345 / 358 | 345 / 361 |
| Elapsed through ten seconds, ms | 10,978 / 11,009 | 10,078 / 10,094 |
| Media bytes per play | 8,794,385 / 8,845,000 | 8,347,963 / 8,408,524 |
| Renderer task time per play, ms | 651 / 727 | 627 / 659 |
| JavaScript heap at the end, MB | 13.48 / 14.39 | 13.46 / 13.69 |

These are median / nearest-rank p95 (the maximum with six observations).
The seek itself finished in 15–28 ms on both builds. Some first callbacks
missed a frame. There is no evidence of earlier motion. Less data arrived
before stop, in part because the player finished sooner. It downloaded
more of segment 4 on the final build.

For the reverse-order runs alone, `time -l` reported 33.41 / 32.22 s
user CPU and 7.33 / 7.32 s system CPU (main / final). Maximum resident
size was 280 / 274 MB and peak footprint 127 / 130 MB. These are whole
command figures including setup and media generation. They don't isolate
the player's cost or sum the memory of all processes. One pair doesn't
establish a CPU or memory change.

For comparison, [progressive loading](2026-12-27-remux-revisit-progressive.json)
left no buffered time at 0.5 s after the forward seek. Each play fetched
segment 0 again. The median time to a moving clock on return was 1511 ms,
and all three plays then stalled (65, 105 and 130 ms).

## Checking the change on the other routes

The [final build](2026-12-27-remux-final.json) passed all 32 actions in
`--buffering` and the cancellation. Compare these times with the main rows
in the [experiment below](#starting-earlier-and-seeking-later). Each pair
gives median / nearest-rank p95 in ms over three trials. With three trials
p95 is the maximum. The remux copied the same 960×540 video and stereo AAC.
The first 3 Mbps callback caught frame 2 at 104 ms. The other starts
caught frame 1. The marks and the later frames passed on every route.

| Mbps, action | Picture | Clock +250 ms | Frame +250 ms | Elapsed |
|---|---:|---:|---:|---:|
| 3 start | 4806 / 4977 | 5144 / 5194 | 5144 / 5194 | 14893 / 14944 |
| 3 resume | 4235 / 4241 | 4579 / 4594 | 4562 / 4578 | 4829 / 4844 |
| 4 start | 3721 / 3724 | 4079 / 4079 | 4079 / 4079 | 4579 / 4579 |
| 4 forward | 3049 / 3050 | 3361 / 3361 | 3361 / 3361 | 3844 / 3860 |
| 4 back | 2572 / 2574 | 2894 / 2894 | 2910 / 2911 | 13744 / 13761 |
| 2.5 start | 5708 / 5710 | 6076 / 6077 | 6076 / 6077 | 15976 / 16010 |

- The unbuffered 4 Mbps returns to 22.5 s still waited 1107, 1103 and
  1112 ms. At 2.5 Mbps the two waits per play totaled 136, 132 and 176 ms.
  The 3 Mbps starts and resumes had none. The change doesn't run on startup.
  The small timing differences there don't demonstrate a speedup.
- Median media bytes per remux were 5,157,436 at 3 Mbps, 1,466,984 on
  resume, 10,049,674 with seeks at 4 Mbps and 4,596,436 at 2.5 Mbps.
  Median TS rates were within 0.01 Mbps of the limits. Canceled segment 0
  ended at 164,126 bytes and the old playlist returned 410. All four
  checked stops saved within 1 ms of the press.
- At 8 Mbps and at home the remux clocks reached the backward threshold
  in 1695 and 344 ms. Direct playback took 927, 843 and 911 ms to move
  at start and on the two seeks. MP4 resume took 1093 ms. None stalled.
- Adaptive playback at 3 Mbps used rendition 0 then 1 as on main.
  At 4 Mbps the backward seek took 3225 ms to move, up from 1928 ms.
  This time hls.js requested rendition 1 for segments 5 and 6, 457,780
  bytes each (854×480 at the target), against rendition 2 and about
  279,000 bytes each on main (640×360). It later returned to 0.
  The player never redirects an adaptive request. These single controls
  show the cost of a different rendition and can't establish a timing trend.

## Starting earlier and seeking later

To reproduce the first experiment, make these changes in `web/src/player/Playing.tsx`.

- In the options for `new Hls`, set
  `progressive: !decision.adaptive && decision.method === "remux" && decision.output?.segments === "ts"`.
  hls.js 1.6.15 can then feed parts of MPEG-TS segments to the decoder
  as they arrive. This keeps adaptive rendition selection on its usual loader.
- In `seekTo.current`, move `at < before` from the outer condition into
  the test for a seek before the segment. Allow `PARSING` as well as
  `FRAG_LOADING`, since the loader can still be receiving data. Replace
  the final comparison before `stream.startLoad(at, true)` with
  `((at < before && at < frag.start - stream.config.maxFragLookUpTolerance) ||
  (stream.config.progressive && at > frag.end + stream.config.maxFragLookUpTolerance))`.
  Starting a new load also resets the parser when skipping past a partial
  segment. PERF27 saw hls.js go back one segment and fetch the target again
  when left to cancel that request itself.

The [baseline](2026-12-27-remux-before.json) and
[progressive candidate](2026-12-27-remux-progressive.json) each completed 32 actions
in 18 plays, plus one cancellation. Each cell is the median / nearest-rank
p95 in milliseconds. With three repeats p95 is just the slowest sample.
Picture is the expected display time of the first visible frame. Clock and
motion time the clock and a presented frame reaching 250 ms past the target.
Ahead is the buffer left when the clock gets there. Elapsed includes waits
through the end of each window, measured from the same click or release.

| Mbps, action | Build | Picture | Clock | Motion | Ahead | Elapsed |
|---|---|---:|---:|---:|---:|---:|
| 3 start | Main | 4870 / 4985 | 5206 / 5225 | 5206 / 5225 | 3759 / 3760 | 14955 / 14975 |
| | Progressive | 1911 / 2053 | 2263 / 2294 | 2263 / 2294 | 464 / 467 | 12012 / 12043 |
| 3 resume | Main | 4272 / 4308 | 4626 / 4657 | 4595 / 4640 | 2240 / 2241 | 4876 / 4907 |
| | Progressive | 4222 / 4222 | 4528 / 4528 | 4528 / 4528 | 2243 / 2245 | 4778 / 4778 |
| 4 start | Main | 3806 / 3823 | 4159 / 4173 | 4159 / 4173 | 3760 / 3760 | 4659 / 4673 |
| | Progressive | 1548 / 1552 | 1895 / 1896 | 1896 / 1911 | 470 / 475 | 2395 / 2411 |
| 4 forward | Main | 3070 / 3076 | 3375 / 3377 | 3391 / 3393 | 2760 / 2763 | 3875 / 3877 |
| | Progressive | 4544 / 4545 | 5110 / 5111 | 5127 / 5127 | 586 / 592 | 5610 / 5611 |
| 4 back | Main | 2596 / 2615 | 2912 / 2927 | 2929 / 2944 | 1256 / 1263 | 13812 / 13843 |
| | Progressive | 4614 / 4620 | 5179 / 5192 | 5196 / 5208 | 544 / 544 | 14929 / 14941 |
| 2.5 start | Main | 5734 / 5742 | 6073 / 6075 | 6073 / 6075 | 3764 / 3766 | 16008 / 16023 |
| | Progressive | 2197 / 2199 | 2546 / 2546 | 2546 / 2562 | 109 / 112 | 14179 / 14562 |

At 3 Mbps the first picture and motion both came earlier. Both builds played ten seconds without
a pause. At 2.5 Mbps the candidate still finished sooner, but it stopped
three times per play for a total of 2232, 1843 and 1848 ms. Main stopped
twice per play for 165, 177 and 167 ms in total.

On main, after seeking back at 4 Mbps the player waited 1152, 1143 and
1145 ms. The candidate had no such wait, but took 1117 ms longer to
finish that window at the median. On every forward seek it received
132,000 bytes of segment 11, canceled it, downloaded 10 and started 11
again. On the way back it requested 4 twice (one received no data)
before 5. Main went straight to 11 and then 5. Summing the three elapsed
times within each play gives a median of 22,348 ms on main and 22,934 ms
on the candidate, including the faster start.

### Cost per play

Medians across three plays. Media counts bytes Chromium received, including
abandoned requests and read-ahead beyond the window. The server may have
sent more. Finishing sooner also leaves less time to download. Task time includes the runner's page work and can fall just
because the play finishes sooner. Heap size is one sample, sensitive to
garbage collection. Neither captures process CPU or peak memory use.

| Mbps, case | Media bytes, main → progressive | Task ms | Heap MB |
|---|---:|---:|---:|
| 3 start | 5,146,336 → 4,078,744 | 668 → 492 | 12.49 → 15.00 |
| 3 resume | 1,468,484 → 1,444,484 | 334 → 207 | 10.95 → 11.34 |
| 4 with seeks | 10,059,940 → 10,473,852 | 1099 → 902 | 14.63 → 14.72 |
| 2.5 start | 4,583,836 → 4,033,744 | 689 → 536 | 12.01 → 14.21 |

### Controls and correctness

- Each play had one decision, Automatic playing Original. The remux copied
  H.264 at 960×540 and stereo AAC into TS. The first visible marks were
  correct and within 63 ms of the target across all routes. Both builds
  resumed the remux at 73.5 s in segment 18 and the MP4 at 68 s. All stops
  checked against a saved place were within 1 ms of the click.
- Canceling a 3 Mbps remux 500 ms after the first segment request aborted
  that download at 175,500 / 159,000 bytes. Both stop reports succeeded.
  The old playlist returned 410. No video or hint remained.
- Median TS rates over 300,000 bytes were 2.50 / 2.49, 3.00 / 3.00,
  4.00 / 4.00 and 8.00 / 8.01 Mbps at the four limits. MP4 reached
  3.99 / 3.98 Mbps at 4 Mbps.
- Each control ran once. At 8 Mbps the remux clock reached the start,
  forward and back thresholds at 2723, 1976 and 1762 ms on main and
  1545, 2995 and 2947 ms on the candidate. At home both seeks were
  buffered (523, 326, 329 → 496, 310, 328 ms). Direct playback at 4 Mbps
  took 940, 843, 977 → 912, 845, 962 ms and resume 1141 → 1094 ms.
  None stalled.
- The adaptive transcode started at 854×480 with the server's 1808 kbps
  video target on both builds. At 3 Mbps both requested rendition 0 then 1.
  The candidate also requested 2 then 1 again. At 4 Mbps main requested
  rendition 2 for segments 5 and 6 (640×360 at the backward target),
  then 1 for 7. The candidate stayed at 0 through 6, waited 547 ms and
  requested 1 for 7. Both later returned to 0. The candidate leaves
  adaptive loading alone. A single play per link can't separate timing
  variation from a regression.

## Waiting for a whole target segment

In a [second experiment](2026-12-27-remux-follow.json) I kept the
progressive loader but turned off progressive parsing until hls.js reported
a buffered fragment. This avoided the extra segment before each seek target.
It also lost the early start. At 3 Mbps the first picture took 4811 ms
and the clock 5144 ms. At 4 Mbps the backward seek took 2574 / 2574 ms
to picture and 2879 / 2880 ms to a moving clock. The waits were still
1135, 1114 and 1121 ms. The library's own `FRAG_BUFFERED` listener can start
the next load before the player's listener runs.

To repeat, start from the progressive edits above. Immediately after
`new Hls`, if `hls.config.progressive` is true, set it to false and register
an `Hls.Events.FRAG_BUFFERED` listener that sets it to true. In the outer
seek condition, save `stream.config.progressive` before setting it to false
and use the saved value for the forward comparison. In the runner's
`--buffering` branch run `play(4)` three times, then `play(3)`,
`play(3, "Continue")`, `play(2.5)`, `play(8)` and `play(null)` once each,
awaiting each call. All eight plays kept the copied video and audio.


## Limits

The same fixture recipe generates fresh media each time. The encoder can
produce slightly different sizes, including 1,475,988 versus 1,477,492
bytes for the opening remux segment on main and the final build.
Callbacks measure submission to Chromium's compositor. They can miss a
frame and can't tell when a display showed it. These runs cover one viewer,
short windows, steady limits and warm local storage. They don't model
packet loss or a busy home network. [CLI-3 and CLI-7](../specs/hand-checks.md#clients)
still need browsers on real devices and multi-file movies.
