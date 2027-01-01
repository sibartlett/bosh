"""Compare the three background FFprobe calls with an isolated libav worker."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from fractions import Fraction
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
    return subprocess.check_output(args, stdin=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=120)


def stream_fields(stream):
    flags = stream["disposition"]
    fields = [stream["codec_name"], stream.get("tags", {}).get("language", ""), flags["default"], flags["forced"]]
    if stream["codec_type"] == "video":
        fields.extend([stream["width"], stream["height"], stream["pix_fmt"]])
        fields.extend(stream.get(k, "unknown") for k in ("color_primaries", "color_transfer", "color_space"))
    elif stream["codec_type"] == "audio":
        fields.extend([stream["channels"], int(stream["sample_rate"])])
    return fields


def frame_fields(frame):
    data = frame.get("side_data_list", [])
    captions = any("A53" in d["side_data_type"] for d in data)
    peak = next((round(Fraction(d["max_luminance"])) for d in data if "max_luminance" in d), 0)
    max_cll = next((int(d["max_content"]) for d in data if "max_content" in d), 0)
    return [frame["key_frame"], int(captions), peak, max_cll]


def reference(ffprobe, file):
    def read(*args):
        return run(ffprobe, "-hide_banner", "-v", "error", *args, "-format_whitelist", FORMATS, file)

    packets = ["-show_entries", "packet=stream_index,pts,dts", "-read_intervals", "%+#128"]
    try:
        head = json.loads(read("-print_format", "json", "-show_format", "-show_streams", "-show_chapters",
                               *(packets if file.endswith(".mp4") else [])))
    except subprocess.CalledProcessError as error:
        if error.returncode == 1 and file.endswith("/broken.mkv") and b"Invalid data" in error.stderr:
            return None
        raise
    streams = head["streams"]
    duration = round(float(head["format"]["duration"]) * 1000)
    frames = json.loads(read("-select_streams", "0", "-read_intervals", "%+#12",
                             "-show_entries", FRAMES, "-of", "json"))["frames"]
    tail = read("-show_entries", "packet=stream_index,pts_time,duration_time", "-of", "csv=p=0",
                "-read_intervals", f"{duration / 1000 - 1:.3f}%")
    ends = [0] * len(streams)
    for line in tail.decode().splitlines():
        if not line:
            continue
        stream, pts, length = line.split(",")[:3]
        end = round(float(pts) * 1000) + round(float(length) * 1000)
        ends[int(stream)] = max(ends[int(stream)], end)
    return {
        "streams": [stream_fields(s) for s in streams],
        "duration": duration,
        "packets": [[p["stream_index"], p["pts"], p["dts"]] for p in head.get("packets", [])],
        "frames": [frame_fields(f) for f in frames],
        "ends": [end for end, s in zip(ends, streams) if s["codec_type"] != "subtitle"],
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


def format_fixtures(ffmpeg, folder, smoke):
    def make(name, *args):
        path = folder / name
        run(ffmpeg, "-nostdin", "-v", "error", *args, path)
        return path

    source = ["-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=24",
              "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo",
              "-t", "6", "-c:a", "aac", "-metadata:s:a:0", "language=eng"]
    mp4 = make("control.mp4", *source, "-c:v", "libx264", "-preset", "veryfast",
               "-threads:v", "4", "-movflags", "+faststart")
    mkv = make("control.mkv", "-i", mp4, "-c", "copy")
    video = [*source, "-c:v", "libx265", "-pix_fmt", "yuv420p10le", "-preset", "ultrafast"]
    params = "pools=4:log-level=error:repeat-headers=1"
    hevc = make("hevc.mkv", *video, "-x265-params", params)
    hdr = make("hdr.mkv", *video, "-vf",
               "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc",
               "-x265-params", params + ":hdr10=1:max-cll=800,400:master-display="
               "G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1)")

    srt = folder / "sample.srt"
    srt.write_text("1\n00:00:01,000 --> 00:00:03,000\nExample\n")
    sub = ["-metadata:s:s:0", "language=eng", "-disposition:s:0", "forced"]
    subtitles = make("subtitles.mkv", "-i", mkv, "-i", srt, "-map", "0", "-map", "1", "-c", "copy", *sub)
    surround = make("surround.ac3", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=5.1", "-t", "6", "-c:a", "ac3")
    audio = ["-metadata:s:a:1", "language=fra", "-disposition:a:0", "default", "-disposition:a:1", "0"]
    dual = make("dual.mkv", "-i", mkv, "-i", surround, "-map", "0", "-map", "1", "-c", "copy", *audio)
    combined = make("combined.mkv", "-i", hdr, "-i", surround, "-i", srt, "-map", "0", "-map", "1",
                    "-map", "2", "-c", "copy", *audio, *sub)
    broken = folder / "broken.mkv"
    truncated = folder / "truncated.mkv"
    data = mkv.read_bytes()
    broken.write_bytes(data[:32])
    truncated.write_bytes(data[:len(data) * 2 // 3])
    # A good file follows each damaged one in the mixed batch.
    order = (mp4, broken, combined, truncated, mkv, subtitles, dual, hdr, hevc)
    return [(path.name, [path] * (8 if smoke else 16)) for path in order]


def run_batch(worker, files):
    return [json.loads(line) for line in run(worker, *files).splitlines()]


def check_formats(worker, ffprobe, paths):
    # One worker must get the next file right after each kind of damage.
    files = ["file:" + str(path) for path in paths]
    expected = [reference(ffprobe, file) for file in files]
    found = run_batch(worker, files)
    if found != expected:
        raise ValueError("Worker disagrees with FFprobe in the mixed batch")
    observed = {}
    for path, result in zip(paths, expected):
        if path.name == "broken.mkv":
            if result is not None:
                raise ValueError("Expected an unreadable header")
            observed[path.name] = None
            continue
        video, *tracks = result["streams"]
        hevc = path.stem in ("hevc", "hdr", "combined")
        hdr = path.stem in ("hdr", "combined")
        dual = path.stem in ("dual", "combined")
        pixels = "yuv420p10le" if hevc else "yuv420p"
        if video[0] != ("hevc" if hevc else "h264") or video[4:7] != [1920, 1080, pixels]:
            raise ValueError(f"Unexpected video in {path.name}")
        if len(result["frames"]) != 12 or any(f[2:] != ([1000, 800] if hdr else [0, 0]) for f in result["frames"]):
            raise ValueError(f"Unexpected decoded frames in {path.name}")
        if hdr and video[7:] != ["bt2020", "smpte2084", "bt2020nc"]:
            raise ValueError("Missing HDR10 color tags")
        if tracks[0][:2] != ["aac", "eng"] or tracks[0][4:] != [2, 48000]:
            raise ValueError("Missing stereo track")
        if dual and (not tracks[0][2] or tracks[1] != ["ac3", "fra", 0, 0, 6, 48000]):
            raise ValueError("Expected default stereo and alternate surround tracks")
        if path.stem in ("subtitles", "combined") and tracks[-1] != ["subrip", "eng", 0, 1]:
            raise ValueError("Missing forced subtitle")
        if path.stem == "truncated":
            if not all(3000 < end < 5000 for end in result["ends"]) or result["duration"] < 6000:
                raise ValueError("Expected a shortened tail and intact duration")
        elif not all(5900 < end < 6100 for end in result["ends"]):
            raise ValueError(f"Unexpected track end in {path.name}")
        observed[path.name] = {
            "streams": result["streams"], "duration_ms": result["duration"], "ends_ms": result["ends"],
            "mastering_nits": result["frames"][0][2], "max_cll": result["frames"][0][3],
        }
    return observed


def compare(outputs):
    for key in MODES[1:]:
        for i, (expected, found) in enumerate(zip(outputs["ffprobe"], outputs[key])):
            if len(found) != len(expected):
                raise ValueError(f"{key} returned the wrong result count in lane {i}")
            for a, b in zip(expected, found):
                if a != b:
                    if a is None or b is None:
                        raise ValueError(f"{key} disagrees on whether the file opened")
                    raise ValueError(f"{key} disagrees on {[k for k in a if a[k] != b.get(k)]}")


def measure(pool, worker, ffprobe, paths, smoke):
    files = ["file:" + str(p) for p in paths]
    lanes = [files[i::WORKERS] for i in range(min(len(files), WORKERS))]

    def lane(batch):
        if mode == "ffprobe":
            return [reference(ffprobe, file) for file in batch]
        if mode == "per_file":
            return [json.loads(run(worker, file)) for file in batch]
        return run_batch(worker, batch)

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
    parser.add_argument("--formats", action="store_true", help="Run the 1080p format and damage cases")
    parser.add_argument("--smoke", action="store_true")
    args = parser.parse_args()
    prefix = args.prefix.resolve()
    ffprobe = prefix / "bin/ffprobe"
    version = run(ffprobe, "-version").decode().split()[2]
    cases = {}
    report = {"ffprobe": version, "cases": cases}
    with tempfile.TemporaryDirectory() as tmp, ThreadPoolExecutor(WORKERS) as pool:
        folder = Path(tmp)
        worker = folder / "probe"
        run("cc", "-std=c11", "-O3", "-Wall", "-Wextra", "-Werror", "-I", prefix / "include",
            "-L", prefix / "lib", f"-Wl,-rpath,{prefix / 'lib'}", Path(__file__).with_name("probe.c"),
            "-lavformat", "-lavcodec", "-lavutil", "-o", worker)
        generate = format_fixtures if args.formats else fixtures
        for name, paths in generate(prefix / "bin/ffmpeg", folder, args.smoke):
            print(name, file=sys.stderr)
            cases[name] = measure(pool, worker, ffprobe, paths, args.smoke)
        if args.formats:
            report["mixed_batch"] = check_formats(worker, ffprobe, [folder / name for name in cases])
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.stderr.buffer.write(error.stderr)
        raise
