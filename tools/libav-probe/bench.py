"""Compare the three background FFprobe calls with an isolated libav worker."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import re
import statistics
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "crates/transcoder/src"
# Keep the commands in step with the demuxer list and requested side data.
FORMATS = "".join(re.findall(r'"([^"]+)"', (SRC / "util.rs").read_text()
                             .split("const MEDIA_DEMUXERS:")[1].split(");")[0]))
FRAMES = re.sub(r"\\\s*", "", (SRC / "probe.rs").read_text()
                .split('const FRAME_ENTRIES: &str = "')[1].split('";')[0])
WORKERS = 4
MODES = ["ffprobe", "per_file", "reused"]


def run(*args):
    return subprocess.check_output(args, stdin=subprocess.DEVNULL, timeout=120)


def reference(ffprobe, file):
    def read(*args):
        return run(ffprobe, "-hide_banner", "-v", "error", *args, "-format_whitelist", FORMATS, file)

    head = json.loads(read("-print_format", "json", "-show_format", "-show_streams", "-show_chapters",
                           "-show_entries", "packet=stream_index,pts,dts", "-read_intervals", "%+#128"))
    video, audio = head["streams"]
    duration = round(float(head["format"]["duration"]) * 1000)
    frames = json.loads(read("-select_streams", "0", "-read_intervals", "%+#12",
                             "-show_entries", FRAMES, "-of", "json"))["frames"]
    tail = read("-show_entries", "packet=stream_index,pts_time,duration_time", "-of", "csv=p=0",
                "-read_intervals", f"{duration / 1000 - 1:.3f}%")
    ends = [0, 0]
    for line in tail.decode().splitlines():
        if not line:
            continue
        stream, pts, length = line.split(",")[:3]
        end = round(float(pts) * 1000) + round(float(length) * 1000)
        ends[int(stream)] = max(ends[int(stream)], end)
    return {
        "video": [video["codec_name"], video["width"], video["height"]],
        "audio": [audio["codec_name"], audio["channels"], int(audio["sample_rate"])],
        "duration": duration,
        "packets": [[p["stream_index"], p["pts"], p["dts"]] for p in head["packets"]],
        "frames": [[f["key_frame"], int(any("A53" in d["side_data_type"]
                                            for d in f.get("side_data_list", [])))] for f in frames],
        "ends": ends,
    }


def fixtures(ffmpeg, folder, smoke):
    def movie(name, size, seconds, sound, preset="medium"):
        path = folder / (name + ".mp4")
        run(ffmpeg, "-nostdin", "-v", "error", "-f", "lavfi", "-i", f"testsrc2=size={size}:rate=24",
            "-f", "lavfi", "-t", str(sound), "-i", "anullsrc=r=48000:cl=stereo",
            "-c:v", "libx264", "-threads", "1", "-preset", preset, "-c:a", "aac",
            "-t", str(seconds), "-movflags", "+faststart", path)
        return path

    clip = movie("small", "320x180", 3, 3).read_bytes()
    files = []
    for i in range(8 if smoke else 500):
        file = folder / f"{i}.mp4"
        file.write_bytes(clip + struct.pack(">I4sI", 12, b"free", i))
        files.append(file)
    yield "short", files
    yield "early_audio", [movie("early", "320x180", 60, 25, "veryfast")]
    for name, size in [("hd", "1920x1080"), ("uhd", "3840x2160")]:
        yield name, [movie(name, size, 24, 24, "veryfast")] * (4 if smoke else 16)


def compare(outputs):
    for key in MODES[1:]:
        for i, (expected, found) in enumerate(zip(outputs["ffprobe"], outputs[key])):
            if len(found) != len(expected):
                raise ValueError(f"{key} returned the wrong result count in lane {i}")
            for a, b in zip(expected, found):
                if a != b:
                    raise ValueError(f"{key} disagrees on {[k for k in a if a[k] != b.get(k)]}")


def measure(pool, worker, ffprobe, paths, smoke):
    files = ["file:" + str(p) for p in paths]
    lanes = [files[i::WORKERS] for i in range(min(len(files), WORKERS))]

    def lane(batch):
        if mode == "ffprobe":
            return [reference(ffprobe, file) for file in batch]
        if mode == "per_file":
            return [json.loads(run(worker, file)) for file in batch]
        return [json.loads(line) for line in run(worker, *batch).splitlines()]

    samples = {key: [] for key in MODES}
    for trial in range(1 if smoke else 3):
        outputs = {}
        for mode in MODES[trial:] + MODES[:trial]:
            start = time.monotonic()
            outputs[mode] = list(pool.map(lane, lanes))
            elapsed = time.monotonic() - start
            samples[mode].append(round(elapsed, 4))
            print(mode, len(paths), round(elapsed, 3), file=sys.stderr, flush=True)
        compare(outputs)
    return {"files": len(paths), "bytes_each": paths[0].stat().st_size, "seconds": samples,
            "median_s": {key: statistics.median(values) for key, values in samples.items()}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=Path, help="FFmpeg installation with headers, libraries and binaries")
    parser.add_argument("--smoke", action="store_true")
    args = parser.parse_args()
    prefix = args.prefix.resolve()
    ffprobe = prefix / "bin/ffprobe"
    version = run(ffprobe, "-version").decode().split()[2]
    cases = {}
    with tempfile.TemporaryDirectory() as tmp, ThreadPoolExecutor(WORKERS) as pool:
        folder = Path(tmp)
        worker = folder / "probe"
        run("cc", "-std=c11", "-O3", "-Wall", "-Wextra", "-Werror", "-I", prefix / "include",
            "-L", prefix / "lib", f"-Wl,-rpath,{prefix / 'lib'}", Path(__file__).with_name("probe.c"),
            "-lavformat", "-lavcodec", "-lavutil", "-o", worker)
        for name, paths in fixtures(prefix / "bin/ffmpeg", folder, args.smoke):
            print(name, file=sys.stderr)
            cases[name] = measure(pool, worker, ffprobe, paths, args.smoke)
    print(json.dumps({"ffprobe": version, "cases": cases}, indent=2))


if __name__ == "__main__":
    main()
