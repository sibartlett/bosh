# Playback to first frame, 2026-12-26

For #1046, PERF10. Follow [Playback to first frame](README.md#playback-to-first-frame) for the commands
and checks. The [baseline](2026-12-26-first-frame-before.json) at `0bc1ea8f5` ran before editing the
player or server. The [candidate](2026-12-26-first-frame-after.json) at `b4f38b291` used the same local
disk, Apple M1 Max with 32 GiB, macOS 27.2.1, Rust 1.99.1, Bun 1.4.4, Node 22.23.1, Chromium
159.0.8154.6 and FFmpeg 9.0.2. Both used debug servers with production clients. These small local clips
don't measure a remote library, a cold disk or a TV.

The candidate, `b4f38b291`, isn't on `main`: pull request #1052 was squashed. Fetch it from the pull
request:

```sh
git fetch origin refs/pull/1052/head
```

Each build passed all 54 actions. Times in ms end at the expected display time of the first frame callback observed. The first
column pair is one sequence, the second the median of the next five. The last two rows end at the
playing event, after the live buffer fills.

| Action | First before | First after | Warm before | Warm after |
|---|---:|---:|---:|---:|
| Play direct | 483.4 | 213.4 | 366.0 | 83.7 |
| Seek direct | 16.4 | 95.1 | 16.5 | 16.4 |
| Play remux | 450.5 | 128.5 | 440.4 | 120.1 |
| Seek remux | 21.1 | 20.4 | 18.1 | 18.2 |
| Play transcode | 1120.0 | 794.2 | 1132.0 | 817.7 |
| Seek transcode | 721.7 | 712.5 | 720.7 | 724.2 |
| Resume remux | 544.0 | 231.6 | 543.5 | 227.1 |
| Watch Red | 658.5 | 346.0 | 657.2 | 345.7 |
| Channel up to Blue | 347.5 | 347.6 | 348.8 | 348.2 |
| Red playing | 2651.1 | 2289.3 | 2652.0 | 2289.7 |
| Blue playing | 2343.9 | 2292.4 | 2343.7 | 2293.9 |

**Opening a player.** The largest avoidable wait came before the play or watch request. Even with a title's
player loaded ahead, React kept the loading message up. Mounting when the import and translations resolve
brought the warm median time to send the request from 328–330 ms to 22–59 ms. The player still asks once
it mounts. Nothing starts a session for a canceled opening. The server chose the same methods, and Resume
started and showed its first frame at 72,000 ms.

**Changing channels.** The player is already loaded. Waking the viewer when the tuner has the codec
information removed a 50 ms poll. The warm median from Channel up to the answer fell from 86.8 to
36.0 ms. With this paced source both builds still needed the same burst for the first picture. The
playing event came 50 ms sooner with the same two-second cushion. This part depends on where the
buffer checks fall relative to the incoming data.

**Seeking.** No consistent gain. The first direct seek was 79 ms slower and three of six candidate
direct seeks took 95–111 ms. The slower samples showed the frame at 45,042 ms, one frame after the
target. Remux and transcode seeks changed little. The converted seek still took about 0.72 s. This
change leaves seeking, conversion and how far the player reads ahead alone.

The [baseline repeated after the candidate](2026-12-26-first-frame-repeat.json) used the saved original
builds and the same checks as the candidate. The first baseline checked the decision and frame. For the
candidate and repeat the runner also checked that the browser read the stream URL the server gave it,
rejected network failures other than canceled requests and checked CSS visibility and opacity. The
repeat had one 111 ms direct seek, as the first baseline had one 110 ms seek. Its warm medians for
direct, remux and transcode starts were 366.5, 440.6 and 1141.2 ms. The two runs bracket the candidate
but don't establish whether slow direct seeks became more frequent.

An earlier direct-resume pilot sometimes presented the red opening frame at zero despite the correct
68 s server decision. That fails the first-frame check. The table excludes that pilot and makes no
claim for direct resume. The fixed resume case uses a separate remux. The runner checks the mark
and position on the first callback it receives. It did not record the browser's presented frame count,
so it cannot rule out an earlier picture submitted before that callback.

**Startup.** The production build's initial JavaScript went from 248,511 to 248,529 compressed bytes.
In the [startup check](../site/capture/startup.mjs), 21 fresh phone contexts per build, Home's median
and p95 went from 110.6 and 111.5 ms to 110.8 and 115.0 ms. The menu opened at 126.9 and 127.4 ms
before and 126.6 and 127.2 ms after. This check uses local sample answers. Timing doesn't gate CI.

The cross-browser and hardware parts of [CLI-3](../specs/hand-checks.md) and the 4K fallback in
CLI-20 remain hand checks. The benchmark uses Chromium's Media Source Extensions and raw Live TV.
