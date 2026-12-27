# Remote playback startup, 2026-12-27

PERF27, #1071. On the simulated 3 Mbps connection with an empty browser cache,
requesting the master playlist while hls.js loads brought the first remux
picture forward by about 0.1 s. The video clock advanced sooner too. We kept that change.
Both ways of sending less video before playback started had costs in the tests below.

Follow [Playback to first frame](README.md#playback-to-first-frame) and
[Playback on a limited connection](README.md#playback-on-a-limited-connection),
including `--startup`. Copy this change's runner to both builds. The baseline is
`1bee6f159` on main, measured before editing playback. The candidate is
`e5a27ca15`. Both used the same debug server, managed transcoder and a production
web build on an Apple M1 Max with 32 GiB, local disk, macOS 27.2.1, Rust 1.99.1,
Node 22.23.1, Bun 1.4.4, FFmpeg 9.0.2 and headless Chromium 159.0.8154.6.
All accounts, media and live feeds were temporary and synthetic. Only Chromium's
connection to the loopback server was limited. After measurement, cleanup
grouped the runner's resume cases and skipped a server check if the script
fails after cancellation. Neither changes a successful play.

## Loading the library and playlist together

The play decision gives the master playlist's address. For a single rendition,
a preload hint lets the browser start that request while the script downloads.
hls.js still opens the same address. A browser can ignore the hint. A cancel
or a failed import can waste a playlist fetch (231 bytes of body here). The
player makes no guesses about segment addresses and leaves the session check
and `no-store` headers in place. The adaptive transcode gets no hint.

On the [baseline](2026-12-27-remote-before-startup.json) at 3 Mbps and 100 ms
latency the library finished loading 592 ms after the play request and the
first playlist request started at 601 ms, medians across six remux starts
including resumes. On the [candidate](2026-12-27-remote-after-startup.json)
that request started at 118 ms and finished at 230 ms, while the library
took until 593 ms. Chromium fetched the master once per play. The first
video request moved from 837 to 726 ms.

Times below are milliseconds from the click. Picture uses the first visible
frame callback's expected display time, playing the browser event and moving
the video clock 250 ms past the target. Each entry gives the median of three,
with the range for picture and moving. Buffer is time ahead when moving.

| Action | Build | Picture | Playing | Moving | Buffer |
|---|---|---:|---:|---:|---:|
| Remux | Before | 5004 (5002–5095) | 5006 | 5342 (5340–5427) | 3760 |
| | After | 4921 (4912–4990) | 4923 | 5258 (5240–5329) | 3761 |
| Transcode | Before | 2822 (2819–2839) | 2826 | 3175 (3174–3190) | 3761 |
| | After | 2789 (2778–2821) | 2793 | 3144 (3127–3174) | 3759 |
| Resume remux | Before | 4407 (4389–4428) | 4412 | 4756 (4728–4773) | 2245 |
| | After | 4299 (4276–4321) | 4303 | 4642 (4627–4675) | 2237 |

All first callbacks were frame 1, with the expected mark. Remux and transcode
started at 21 ms and played through the first boundary without a stall. The
adaptive transcode requested rendition 0 for segment 0 and rendition 1 for
segments 1 through 5 in every run on both builds. Resume showed the blue mark at
73,500 ms in segment 18 every time. Stops saved within 1 ms of the click.
Median throughput on TS transfers over 300,000 bytes was 3.00 Mbps on each build.

## Alternatives tried

The [pilot samples](2026-12-27-remote-pilots.json) are separate from the comparisons.
For each of the first three, run one round of `--startup` (change the loop bound from 3 to 1).
Rebuild the client or transcoder after each change. Restore the baseline
between trials.

- **Progressive delivery** (`progressive`). Set `progressive: true` in the
  movie player's hls.js options. The remux picture came at 2191 ms and moving
  playback at 2527 ms with 469 ms ahead. The transcode took 1365 and 1724 ms,
  with 820 ms ahead. Neither stalled in six seconds. Resume still waited for
  the complete segment (4457 ms to the picture).
- **Overlapping requests** (`overlap`). Preloading every master playlist (`68a7b9ba5`) gave remux,
  transcode and resume pictures at 4994, 2720 and 4262 ms. The callback missed
  the first remux frame. The final comparison above limits the preload to single renditions.
- **Shorter opening segments** (`short`). In the transcoder's
  `keyframe_layout`, use half the target while the last boundary is below
  the target, then the usual target. The fixture has keyframes every second.
  Splitting the opening four seconds into two segments got the remux picture at
  3255 ms and moving playback at 3493 ms, with 1760 ms buffered. It then
  stalled for 1358 ms. Segment 2 took another 3.5 s to arrive. This test
  applies to copied video. Converted video forces keyframes at a fixed
  interval across renditions, so that edit doesn't shorten its opening.
- **Progressive delivery with seeks** (`combo`). On `68a7b9ba5` enable
  progressive delivery and also allow `PARSING` alongside `FRAG_LOADING`
  in the backward seek guard, since the download can still be in progress.
  Run one ordinary round at 4 Mbps with Remux and Transcode. Forward seeks
  requested segment 11, then 10 and then 11 again. The remux took 4584 ms
  to show the target and the transcode 4834 ms. The transcode also requested
  rendition 2 and later 1. These slower seeks and quality changes rule out
  keeping the progressive setting.
- **Preloading adaptive playlists** (`adaptive`). In the full run of
  `68a7b9ba5`, two of the three 4 Mbps transcodes reached the backward
  seek target about 600 ms sooner. Both received segment 5 without waiting
  for a new conversion. Both then stalled (528 and 548 ms) while segment 6
  arrived and switched to rendition 1 for segment 7. Three trials can't
  isolate the effect of playlist timing from variation in how far ahead
  conversion gets. We left adaptive requests in their original order.

## Cancellation and browser checks

For cancellation, use the startup fixture and link in Chromium. On the request
for the hls.js script, press Cancel and go back. Wait for the stop report and
the script to finish, then check after another half second. On both builds,
for both remux and transcode, the report succeeded, the stream answered 410
and no video or playlist hint remained. Neither requested a media segment.
The candidate had started one master request on the remux.

As a separate check in headless Firefox 159.0, use the smaller first-frame
fixture on loopback without changing browser capabilities. Play Remux,
Transcode and Remux in fresh tabs in the same context. Stop each after the
clock passes half a second. Both builds returned one master and one media
playlist per play. This checks successful requests. We did not time Firefox.

## Seeking, direct playback and the home control

The [baseline](2026-12-27-remote-before.json) and
[candidate](2026-12-27-remote-after.json) each passed 90 actions in 36 plays.
The table gives median **picture / moving** times in ms, before → after.
Only the first remux had a cold browser cache. Its picture moved from 3993
to 3891 ms and moving playback from 4338 to 4227 ms. With the library
cached there's little time to save.

| Link | Movie | Start or resume | Forward | Back |
|---|---|---:|---:|---:|
| 4 Mbps, 100 ms | Remux | 3543 / 3890 → 3498 / 3858 | 3068 / 3377 → 3072 / 3376 | 2599 / 2911 → 2612 / 2927 |
|  | Transcode | 2181 / 2525 → 2187 / 2540 | 2156 / 2459 → 2160 / 2459 | 2754 / 3062 → 2774 / 3078 |
|  | Direct | 477 / 911 → 505 / 942 | 388 / 843 → 389 / 826 | 586 / 977 → 597 / 979 |
|  | Direct resume | 924 / 1141 → 926 / 1142 |  |  |
| 8 Mbps, 150 ms | Remux | 2246 / 2591 → 2248 / 2607 | 1693 / 1994 → 1679 / 1994 | 1463 / 1779 → 1452 / 1779 |
|  | Transcode | 1521 / 1874 → 1506 / 1857 | 1485 / 1792 → 1483 / 1793 | 2312 / 2627 → 2311 / 2629 |
|  | Direct | 508 / 891 → 505 / 874 | 300 / 676 → 301 / 694 | 402 / 746 → 403 / 746 |
|  | Direct resume | 840 / 1057 → 840 / 1057 |  |  |
| Home | Remux | 173 / 525 → 173 / 524 | 9 / 324 → 75 / 309 | 94 / 327 → 94 / 327 |
|  | Transcode | 825 / 1174 → 831 / 1173 | 787 / 1094 → 792 / 1092 | 819 / 1145 → 1251 / 1561 |
|  | Direct | 89 / 441 → 88 / 441 | 19 / 341 → 18 / 341 | 26 / 329 → 25 / 327 |
|  | Direct resume | 95 / 441 → 97 / 441 |  |  |

Each play had one decision, Automatic at Original. Direct and remux stayed
at 960×540. Transcoding used 854×480 with the same 1808 kbps video target,
AAC and rendition 0 throughout. All pictures were within 42 ms of the target.
All direct resumes saved within 2 ms of the press. Each build had three
stalls, all after seeking back on the 4 Mbps remux. They totaled 3423 ms
before and 3388 ms after. The playhead reached the next boundary before
the segment arrived, as in [the earlier test](2026-12-27-constrained-streaming.md).

Two home medians deserve a closer look. In the buffered forward remux seek
the callback missed a frame once before and twice after. The seek itself
finished within 20 ms every time. On the adaptive transcode's backward seek,
hls.js sometimes waited for segment 14 before requesting segment 5, once
before and twice after. It took 1274 ms to the picture in the longer baseline
case and 1251 and 1281 ms in the longer candidate cases. This path has no
preload. Neither small sample establishes a change in seeking.

## Live TV and scope

The [baseline](2026-12-27-remote-before-live.json) and
[candidate](2026-12-27-remote-after-live.json) passed all 54 first-frame
actions each, including the 72 s remux resume. The latter records
`9b2575ab5`, the test commit after `e5a27ca15`, with the same built client.
Median times to the Red and Blue pictures were 345 and 346 ms before,
341 and 348 ms after. Playing took 2190 and 2192 ms before, 2191 and 2192 ms
after, with 2125 ms buffered every time. Each channel change and stop used
the one-connection provider. This covers raw Live TV. It doesn't exercise
the separate live HLS fallback.

The runs measure short windows, one viewer, a warm disk and steady limits.
They don't measure loss, jitter, a remote host, a cold disk or a physical
display. A frame callback can miss a picture. No timing is a CI requirement.
[CLI-3 and CLI-7](../specs/hand-checks.md) remain real-device hand checks.
