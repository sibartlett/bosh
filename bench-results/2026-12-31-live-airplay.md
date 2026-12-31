# Live TV startup on two Apple TVs, December 31, 2026

Partial [CLI-36](../specs/hand-checks.md) check on `e2d7c80c0`. Start
a live group with two paired Apple TVs and cold timing estimates.
Use a disposable server and account, one provider connection and a
silent H.264 and AAC feed at 640 × 360, 25 fps, with one-second
keyframes. The test build limited playback to the two receivers and
recorded requests and player timings.

Before the fix, one receiver started three seconds into this feed and
the group failed to start. With the fix, both requested the first
segment and reported 1 ms before release. Both briefly played at
1.05×. The server never held the group after release, even with seven
empty-buffer reports from a ready receiver with a positive rate.
Stopping the group closed the provider connection and both players
returned to idle.

## Estimated playhead gap

Start the clock 600 ms after the later first usable reading. At each
100 ms point, interpolate between advancing positions on the same
server clock, using the query midpoint and the playlist origin.
Keep speed corrections. Exclude missing, unready, stationary or
discontinuous pairs, round trips of 40 ms or more and intervals over
500 ms. All 3,000 points had readings for both TVs.

| Window | Within 20 ms | Median | 95th percentile | Maximum |
| --- | ---: | ---: | ---: | ---: |
| Full five minutes | 97.20% | 0.69 ms | 3.73 ms | 94.93 ms |
| From 8.5 s to the end | 100% | 0.65 ms | 2.90 ms | 7.87 ms |

The last of 84 points over 20 ms came at 8.4 s. The full run fell
short of 99% within 20 ms. Median round trips were 9 ms and 12 ms.
Network asymmetry, rounding and interpolation limit precision. This
run did not measure displayed frames or speaker delay. A 30-minute
run on this revision remains open.
