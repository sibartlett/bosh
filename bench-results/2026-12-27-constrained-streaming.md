# Seeking back over a limited connection, 2026-12-27

PERF22, #1059. See [how to run it](README.md#playback-on-a-limited-connection) and the raw
samples [before](2026-12-27-constrained-before.json) and [after](2026-12-27-constrained-after.json).
The baseline `c23d0ca43` adds the runner to `c1978af0b`. The candidate is `ed3f48723`.

The backward remux seek reached the right picture 1.80 s sooner at 4 Mbps
and 0.57 s sooner at 8 Mbps. The clock started moving sooner too. Startup
and forward seeks showed no consistent gain.

## What takes the time

In the remux, a jump from the opening to 45 s interrupts the download of segment 1
and requests segment 11. The player then reads ahead into segment 12. On a jump back
to 22.5 s, hls.js 1.6.15 waits for that later download to finish before requesting
segment 5, even though the new place isn't buffered. On the first 4 Mbps baseline
play it finished all 1,264,864 bytes of segment 12. Segment 5 started 10,598 ms
after the play request.

When a person seeks back outside the buffer in a single rendition, the client asks hls.js to load
from the new position if it's downloading a segment that starts later. It uses the
library's segment lookup tolerance around the boundary. The browser still makes the
seek. The player keeps the existing buffer, session and quality settings.
Returning to the abandoned segment can cost another download, including bytes
already received. A buffered target, an initialization segment or a pending retry
leaves the download alone. Direct files, native HLS and live TV are unchanged.

**A change we dropped.** The first attempt (`527a25c4b`) also redirected adaptive
streams. All three 4 Mbps transcodes switched from rendition 0 to rendition 1
at segment 5. That segment shrank from about 674 KB to 458 KB. The displayed
854×480 size and the server decision stayed the same, so checking just those
would have missed the change. The final player leaves adaptive streams alone.
The tables exclude this attempt.

## Measurements

Both builds ran on an Apple M1 Max, macOS 27.2.1, Rust 1.99.1, Bun 1.4.4,
Node 22.23.1, FFmpeg 9.0.2 and headless Chromium 159.0.8154.6. A temporary
loopback debug server and managed transcoder served the production client
and synthetic media from local disk. No host network settings changed.

The limited runs exercised Bosh's away decision for an unnamed forwarding peer.
Each browser context started with no network history. Automatic stayed at
Original throughout. The home control used ordinary loopback. Network shaping
alone doesn't change [that decision](../specs/playback.md#automatic).
The runner suppressed Chromium's native HLS capability answer for this comparison.
The result applies to hls.js playback, including browsers that rely on Media Source
Extensions, and doesn't measure a physical device or an internet path.

Tables give medians of three in milliseconds, **before / after**, rounded to whole
milliseconds. The first remux includes loading hls.js. Picture uses the first
visible callback with the expected mark and timestamp. Playing uses the browser
event. Moving requires the video clock to reach 250 ms past the requested place.
The last column measures how much more will play at that point without another byte.
Forward goes to 45 s and back to 22.5 s. All seeks on the limited connections were
outside the buffer. Small differences and tails need more samples.
The frame counter stops on the first seek. Ignore `before` on the backward
seek in these raw files. It still holds the earlier count. The runner now
omits it there. No comparison here uses that field.

### 4 Mbps, 100 ms

| Movie and action | Picture | Playing | Moving | Buffer at moving |
|---|---:|---:|---:|---:|
| Remux start | 3527 / 3504 | 3530 / 3507 | 3875 / 3857 | 3764 / 3760 |
| Remux forward | 3072 / 3074 | 3075 / 3077 | 3376 / 3376 | 2766 / 2759 |
| Remux back | 4398 / 2596 | 4402 / 2599 | 4711 / 2911 | 1254 / 1260 |
| Transcode start | 2184 / 2182 | 2187 / 2185 | 2541 / 2540 | 3756 / 3755 |
| Transcode forward | 2159 / 2161 | 2164 / 2165 | 2462 / 2476 | 2757 / 2768 |
| Transcode back | 2759 / 2756 | 2762 / 2759 | 3078 / 3062 | 1263 / 1263 |
| Direct start | 515 / 511 | 638 / 633 | 957 / 957 | 802 / 806 |
| Direct forward | 389 / 384 | 526 / 523 | 842 / 842 | 508 / 503 |
| Direct back | 588 / 587 | 660 / 655 | 961 / 978 | 971 / 1002 |
| Direct resume | 925 / 878 | 826 / 786 | 1142 / 1094 | 688 / 678 |

### 8 Mbps, 150 ms

| Movie and action | Picture | Playing | Moving | Buffer at moving |
|---|---:|---:|---:|---:|
| Remux start | 2236 / 2244 | 2239 / 2247 | 2591 / 2591 | 3758 / 3760 |
| Remux forward | 1686 / 1683 | 1689 / 1686 | 1994 / 1993 | 2760 / 2759 |
| Remux back | 2018 / 1453 | 2023 / 1456 | 2329 / 1779 | 1260 / 1263 |
| Transcode start | 1515 / 1503 | 1519 / 1506 | 1874 / 1859 | 3755 / 3761 |
| Transcode forward | 1474 / 1483 | 1478 / 1487 | 1792 / 1793 | 2757 / 2759 |
| Transcode back | 2286 / 2298 | 2289 / 2301 | 2596 / 2611 | 1270 / 1265 |
| Direct start | 497 / 500 | 553 / 558 | 874 / 874 | 1335 / 1333 |
| Direct forward | 303 / 299 | 370 / 369 | 677 / 677 | 887 / 893 |
| Direct back | 400 / 404 | 437 / 440 | 746 / 745 | 1503 / 1489 |
| Direct resume | 857 / 841 | 768 / 759 | 1074 / 1058 | 1173 / 1180 |

### Home, no shaping

| Movie and action | Picture | Playing | Moving | Buffer at moving |
|---|---:|---:|---:|---:|
| Remux start | 171 / 172 | 173 / 174 | 525 / 524 | 83759 / 83761 |
| Remux forward | 10 / 10 | 16 / 15 | 325 / 323 | 44767 / 44769 |
| Remux back | 94 / 95 | 16 / 16 | 327 / 329 | 67265 / 67266 |
| Transcode start | 816 / 831 | 820 / 835 | 1174 / 1174 | 3766 / 3771 |
| Transcode forward | 788 / 790 | 792 / 794 | 1093 / 1109 | 2766 / 2757 |
| Transcode back | 816 / 1267 | 819 / 1270 | 1128 / 1578 | 1257 / 1267 |
| Direct start | 90 / 90 | 91 / 92 | 440 / 440 | 17466 / 17036 |
| Direct forward | 19 / 20 | 21 / 22 | 341 / 342 | 17209 / 17210 |
| Direct back | 26 / 26 | 31 / 30 | 327 / 344 | 16915 / 16900 |
| Direct resume | 97 / 207 | 103 / 100 | 440 / 440 | 13678 / 13674 |

## Checks and tradeoffs

- **Delivery.** For transfers over 300,000 data bytes, median rates on MP4
  ranges were 3.98 / 3.98 and 7.99 / 7.99 Mbps. For TS they were
  4.00 / 4.00 and 8.00 / 8.00 Mbps. On the first candidate 4 Mbps remux
  the player received 393,000 bytes of segment 12 and started segment 5
  at 8,807 ms. Across the three runs it saved about 0.88 MB of that
  download at 4 Mbps and 0.54 MB at 8 Mbps. These are bytes received
  by Chromium. The server may already have sent more.
- **Stalls.** On both builds the only waits after playing were one per
  backward remux seek at 4 Mbps. The playhead had about 1.5 s left in
  segment 5 when it landed, and the next four seconds of video took about
  2.6 s to arrive. Waits lasted 1,131, 1,140 and 1,137 ms before, then
  1,146, 1,141 and 1,136 ms. That's three stalls each, 3,408 / 3,423 ms
  in total. The 15 ms difference over three trials is too small to establish
  a change in duration. At 8 Mbps the next segment arrived in time.
  Buffer targets and segment lengths didn't change.
- **Quality.** All 90 actions on each build had the expected picture, within
  42 ms of the target. Each play got one decision with the expected copy,
  method and start. Direct and remux stayed at 960×540. Transcoding used
  the server's 2 Mbps choice, 854×480, H.264 at a target of 1,808 kbps.
  Both HLS paths kept AAC and used TS. Neither build requested a lower
  rendition. No errors or extra play requests were recorded.
- **Resume.** All nine direct resumes per build started from 68,000 ms.
  Every hidden opening picture was followed by the blue mark at seek
  completion. All stops saved within 1 ms of the clock at the press.
  At home two candidate callbacks caught the following frame, so the
  visible callback median was 110 ms later. The correct mark was already
  there at seek completion and the clock advanced at the same time.
  As in [PERF19](2026-12-27-seeking-and-resume.md), a callback can miss
  a picture. These measurements can't establish physical display times.

## Checking the home results

At home the remux seeks were inside the buffer. The adaptive transcode's backward
seek was slower in two of three candidate trials. Both times hls.js had just
requested segment 14 before the seek and waited for it before asking for segment
5. That took about 450 ms extra. To check whether this happened only on the
candidate, I ran the home control again in reverse build order, six times each
with just Transcode and Return. To repeat, use the same runner with only the
home entry in the link list, six iterations and those two titles in that order.

The [baseline repeat](2026-12-27-constrained-home-before.json) had the extra segment
in four of six trials and the [candidate repeat](2026-12-27-constrained-home-after.json)
in one of six. The backward seek medians reversed to 1,268 / 816 ms. The direct
resume callback medians also reversed to 151 / 96 ms, with moving playback at
441 / 440 ms. Neither repeat stalled. The extra wait is real on both builds.
These samples don't show a consistent regression or improvement on either path.

The measurements cover short windows with one viewer, steady limits, a warm disk
and a synthetic workload. They don't cover sustained congestion, loss, jitter,
several viewers or remembered rates from earlier quality changes. Browser and
multi-file checks [CLI-3](../specs/hand-checks.md) and CLI-7 still need real devices.
