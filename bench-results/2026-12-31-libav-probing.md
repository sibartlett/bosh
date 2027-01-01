# Probing local MP4s with libavformat and libavcodec

On December 31, 2026, four workers using FFmpeg's libraries directly
probed 500 short clips at 1,136 files per second. Running Bosh's three
FFprobe commands per file reached 15.9 files per second. These timings
cover probing alone. Bosh's scanner, queue and database were outside the test.

## Results

Each time is the median elapsed time for the entire row over three trials.
Both speedups use FFprobe as the baseline. The [raw samples](2026-12-31-libav-probing.json)
include file sizes and every trial.

| Workload | FFprobe | libav per file | libav reused | Per file gain | Reuse gain |
| --- | ---: | ---: | ---: | ---: | ---: |
| 500 files at 320×180 | 31.4578 s | 6.9291 s | 0.4401 s | 4.5× | 71.5× |
| 16 reads at 1080p | 1.2201 s | 0.3960 s | 0.2330 s | 3.1× | 5.2× |
| 16 reads at 4K | 1.8244 s | 0.9037 s | 0.7252 s | 2.0× | 2.5× |
| One file with short audio | 0.2325 s | 0.0496 s | 0.0520 s | 4.7× | — |

The two libav columns run identical C code. Batching 125 clips per worker
made the short run 15.7× faster than starting that worker for each clip.
At 4K, with four reads per worker, reuse contributed a smaller 1.2×
speedup. The one-file case starts a fresh process in both modes and
checks where the audio ends.

## How to repeat the run

Follow the [runner instructions](../tools/libav-probe/README.md) at
`f80862a41` and omit `--smoke`. This run used local disk on ARM64 macOS
27.2.1, Python 3.15.2, Apple Clang 21 with `-O3` and FFmpeg 9.0.2
(libavformat and libavcodec 63.1.102, libavutil 61.1.102).

The runner generates H.264 video at 24 frames per second with stereo AAC.
The 500 three-second files have the same encoded content and different
numbers in a free space box. Each higher resolution uses one 24-second
file read 16 times. The last case has 60 seconds of video and 25 seconds
of audio. Files are freshly written and the operating system can cache
them. These workloads do not measure cold storage or a network share.

Up to four lanes run concurrently. Each trial rotates the order of the
three approaches. Timers include launching processes and parsing output
in Python. The worker opens each file once, decodes the first 12 video
packets on one thread, then seeks to a second before the end and reads
packets without decoding the tail. FFprobe uses its default threading
and reports more metadata. The difference includes output volume,
decoder settings and repeated file opens as well as process startup.

## What matched

Both worker modes matched FFprobe in all 3,198 comparisons. The runner
checks video codec and dimensions, audio codec, channels and sample rate,
container duration, stream indices and timestamps (PTS and DTS) for the
first 128 packets, keyframe and A53 caption flags on the decoded frames,
and both track ends. The clips contain no captions or HDR. The short
audio case returned 25 seconds for audio and 60 seconds for video.

## What to test next

Keep the worker in a separate process and compare all fields Bosh uses
against its production prober. Include Matroska, HEVC, HDR, captions,
multiple tracks, nonzero start times and damaged files. Test recovery
when a seek misses a track end or a decoder stalls or exits. Measure the
cost of dispatching jobs to supervised workers before estimating a full
library scan.
