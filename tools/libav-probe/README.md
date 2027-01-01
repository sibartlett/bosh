# Probing through FFmpeg's libraries

This experiment compares FFprobe with a worker that calls libavformat
and libavcodec directly. It runs outside Bosh. Use only the generated clips.

From the repository root on macOS or Linux, use Python 3.9 or newer, a C
compiler and one FFmpeg 9 installation with shared libraries, development
headers, FFprobe, lavfi, libx264 and AAC. The format tests also need
10-bit libx265, AC-3 and SubRip. The prefix must have `bin`, `include`
and `lib` directories. With Homebrew, run

```sh
prefix="$(brew --prefix ffmpeg-full)"
python3 tools/libav-probe/bench.py "$prefix" --smoke
python3 tools/libav-probe/bench.py "$prefix" > /tmp/libav.json
python3 tools/libav-probe/bench.py "$prefix" --formats > /tmp/formats.json
```

The runner compiles the worker in a temporary folder and generates all
media there. Each command has a 120-second timeout, including the 4K encode.
The runner prints progress to stderr and writes JSON to stdout after the
checks pass. Each trial splits the files across four lanes and times
each approach separately. The order rotates over three trials.

- `ffprobe` reads streams and, for MP4, the first 128 packets. For files
  that open, it decodes the first 12 video packets and then seeks near the
  end to check where video and audio stop. These are the three commands
  Bosh uses for these clips.
- `per_file` runs the C worker once per file. It opens the file once,
  decodes the same video packets on one thread and seeks in the same
  input to read the last packets without decoding them.
- `reused` runs one worker per lane. Each worker takes the whole list of
  paths for its lane at startup. It closes each file and frees its decoder
  before opening the next. The timer includes starting and stopping workers.

All three times include process startup, reading output and parsing the
results in Python. Timings exclude compilation, fixture generation and
checking the answers. FFprobe also reports metadata beyond the fields
checked here.

## Workloads

The [original MP4 run](../../bench-results/2026-12-31-libav-probing.md)
covers 500 short clips, early audio, 1080p and 4K. Add `--smoke` for one
trial with eight small files and four reads per higher resolution.

The [format run](../../bench-results/2026-12-31-libav-formats.md) uses
`--formats` for 16 reads of each 1080p sample. Add `--smoke` for one
trial with eight reads each. A final untimed batch puts a good file after
each damaged one in the same worker. The JSON records the results in
`mixed_batch` in read order. Each stream lists codec, language, default
and forced flags, followed by either video dimensions, pixel format,
primaries, transfer and matrix or audio channel count and sample rate.
A rejected header gives `null`. Track ends exclude subtitles.

The worker assumes a local, seekable MP4 or Matroska file starting at
zero, up to four streams, video first and all audio and video ends
visible after a seek to the last second. It can continue after invalid
data at open. Unexpected errors during probing stop the run. The worker
doesn't implement Bosh's complete probe, job queue or database.
