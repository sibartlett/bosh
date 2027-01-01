# Probing through FFmpeg's libraries

This experiment compares FFprobe with a worker that calls libavformat
and libavcodec directly. It runs outside Bosh. Use only the generated clips.
The worker assumes a local, seekable, two-stream MP4 with H.264 followed
by AAC, a zero start time, at least 128 packets and both track ends
visible after a seek to the last second.

From the repository root on macOS or Linux, use Python 3.9 or newer, a C
compiler and one FFmpeg 9 installation with shared libraries, development
headers, FFprobe, lavfi, libx264 and AAC. The prefix must have `bin`,
`include` and `lib` directories. With Homebrew, run

```sh
prefix="$(brew --prefix ffmpeg-full)"
python3 tools/libav-probe/bench.py "$prefix" --smoke
python3 tools/libav-probe/bench.py "$prefix" > /tmp/libav.json
```

The runner compiles the worker in a temporary folder and generates all
media there. Each command has a 120-second timeout, including the 4K encode.
The runner prints progress to stderr and writes JSON to stdout after the
checks pass. Each trial splits the files across four lanes and times
each approach separately. The order rotates over three trials.

- `ffprobe` runs the three commands Bosh uses for these clips. It reads
  streams and the first 128 packets, decodes the first 12 video packets,
  then seeks near the end to check where the tracks stop.
- `per_file` runs the C worker once per file. It opens the file once,
  decodes the same video packets on one thread and seeks in the same
  input to read the last packets without decoding them.
- `reused` runs one worker per lane. Each worker takes the whole list of
  paths for its lane at startup. It closes each file and frees its decoder
  before opening the next. The timer includes starting and stopping workers.

All three times include process startup, reading output and parsing the
results in Python. Timings exclude compilation, fixture generation and
checking the answers. FFprobe also reports metadata beyond the fields
checked here. The worker doesn't implement Bosh's complete probe or handle
arbitrary media. It has no server, job queue, database or production
worker protocol.

The smoke run takes one trial with eight small files and four reads per
higher resolution. Both runs check one file whose audio stops early.

See the [local MP4 results](../../bench-results/2026-12-31-libav-probing.md) for timings and limitations.
