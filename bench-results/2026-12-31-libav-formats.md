# Probing 1080p video across formats and damaged files

On December 31, 2026, four reused libav workers probed an MKV containing
10-bit HEVC, HDR10, two audio tracks and forced subtitles 3.4× faster
than the FFprobe commands Bosh uses. Starting a libav worker for each
file was 2.4× faster than FFprobe on the same workload.

## Results

Each cell shows median wall time for **16 reads of one local file** over
three trials. The last column divides FFprobe time by reused worker time.
See the [individual timings and observed metadata](2026-12-31-libav-formats.json).

| Sample | FFprobe | libav per file | libav reused | Speedup |
| --- | ---: | ---: | ---: | ---: |
| MP4 H.264 | 1.2076 s | 0.3968 s | 0.2360 s | 5.1× |
| MKV H.264 | 1.2057 s | 0.3978 s | 0.2355 s | 5.1× |
| MKV H.264 + subtitles | 1.2086 s | 0.3950 s | 0.2350 s | 5.1× |
| MKV H.264 + dual audio | 1.2137 s | 0.3987 s | 0.2371 s | 5.1× |
| MKV HEVC Main 10 | 1.3180 s | 0.5476 s | 0.3818 s | 3.5× |
| MKV HEVC HDR10 | 1.3191 s | 0.5472 s | 0.3810 s | 3.5× |
| HDR10 + dual audio + subtitles | 1.3273 s | 0.5494 s | 0.3851 s | 3.4× |
| MKV truncated media | 1.2092 s | 0.3995 s | 0.2379 s | 5.1× |
| MKV unreadable header | 0.3195 s | 0.2040 s | 0.0520 s | 6.1× |

The MP4 and MKV controls contain the same H.264 and AAC streams.
The subtitle and dual audio cases copy those streams too. The HEVC
cases use 10-bit video and a different encoder preset. These measurements
compare probing strategies on each file. They cannot isolate codec cost
from differences in the encoded streams.

## Correctness and recovery

Both worker modes matched FFprobe in all 864 timed comparisons on the
fields the [runner](../tools/libav-probe/README.md) checks. A separate
nine-file batch checked the same results in a single worker, including
a good file immediately after each damaged one.

- HDR10 samples carried BT.2020 primaries, PQ transfer and a BT.2020
  non-constant luminance matrix. All 12 sampled frames carried a
  1,000-nit mastering peak and 800-nit maximum content light level.
  The test measures HDR signaling only.
- The subtitle was an English SubRip track marked forced. The check
  covers stream metadata only. The dual audio files had default English
  stereo AAC and alternate French 5.1 AC-3, both silent at 48 kHz.
- Keeping just the first 32 bytes of the MKV caused both probes to
  reject the header. That row measures rejection alone. The same worker
  then read the combined HDR10 file successfully.
- Keeping the first two thirds of the MKV left the declared duration
  at 6021 ms. Both methods still opened it and found video ending
  at 3958 ms and audio at 3882 ms. The worker then read the intact MKV.
  Successful probing alone cannot establish file integrity.

## How to repeat the run

Use the [instructions](../tools/libav-probe/README.md) at `0166d242c`
with `--formats` and without `--smoke`. This run used local disk on
ARM64 macOS 27.2.1, Apple Clang 21 with `-O3`, Python 3.15.2 and FFmpeg
9.0.2. The runner generates six-second clips at 24 frames per second.
The operating system can cache them.

Four lanes each read the sample four times. Trials rotate the order of
the three methods. Timers include process startup and parsing output.
The worker opens the file once, decodes the first 12 video packets on
one thread and seeks to read the final packets without decoding them.
FFprobe uses default threading and reports additional metadata. Only
MP4 gets the extra timestamp sample of 128 packets.

The test excludes Bosh's job scheduling, database writes and network
storage. It does not cover arbitrary corruption, decoder crashes, hangs
or full metadata parity. Test supervised workers and fallback on a mixed
library before predicting time for a complete scan.
