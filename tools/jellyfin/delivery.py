"""Playback with a second disposable library, independent of the audit's lists and history."""

import json
import os
import re
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from copy import copy
from mmap import ACCESS_READ, mmap
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode, urljoin, urlsplit

from probe import ROUTES, pick, safe
from servers import MISSING, MOVIES, FixtureError, member, run, scan_idle, server, wait


MOVIE = Path("Movies") / "Test Feature (2026).mkv"


def movie(root):
    path = root / MOVIE
    path.parent.mkdir()
    inside = root / "inside.srt"
    outside = path.with_suffix(".eng.srt")
    cues = "1\n00:00:01,000 --> 00:00:03,000\nFirst\n\n2\n00:00:06,000 --> 00:00:09,000\nSecond\n"
    inside.write_text(cues)
    outside.write_text(cues.replace("First", "Side").replace("Second", "End"))
    chapters = root / "chapters.txt"
    chapters.write_text(
        ";FFMETADATA1\n"
        + "".join(
            f"[CHAPTER]\nTIMEBASE=1/1000\nSTART={start * 1000}\nEND={end * 1000}\ntitle={title}\n"
            for start, end, title in [(0, 10, "Intro"), (10, 580, "Feature"), (580, 600, "Credits")]
        )
    )
    # Select audio by its channel count. A mono output proves the second track made it to the player.
    run(
        "ffmpeg",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        # A flat frame leaves Jellyfin without a video bitrate and rules out stream copy.
        "testsrc2=s=640x360:r=12",
        "-f",
        "lavfi",
        "-i",
        "anullsrc",
        "-i",
        inside,
        "-i",
        chapters,
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "1:a",
        "-map",
        "2",
        "-map_chapters",
        "3",
        "-metadata:s:a:0",
        "language=eng",
        "-metadata:s:a:1",
        "language=fra",
        "-metadata:s:s:0",
        "language=spa",
        "-t",
        "600",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-g",
        "36",
        "-c:a",
        "aac",
        # FFmpeg 6 starts AAC one frame before zero. Decoding from that start
        # shifts the embedded subtitle cues by 23 ms on both servers.
        "-af",
        "asetpts=PTS+1024",
        "-ac:a:1",
        "1",
        "-c:s",
        "srt",
        path,
    )
    for file in (path, outside):
        os.utime(file, (1700000000,) * 2)
    return path


def scan(c, path):
    c.login()
    if c.bosh:
        wait("transcoder", lambda: c.setup("GET", "/api/v1/playback/settings").get("transcoder"))
        # The cancellation check needs two workers even when the CPU count would allow only one.
        c.setup("PATCH", "/api/v1/playback/settings", {"video_conversions": 2})
        c.setup(
            "POST", "/api/v1/libraries", {"name": "Movies", "kind": "movies", "locations": [{"root": str(path.parent)}]}
        )
    else:
        wait("initial library scan", lambda: scan_idle(c))
        query = urlencode(
            {"name": "Movies", "collectionType": "movies", "paths": path.parent, "refreshLibrary": "false"}
        )
        c.setup(
            "POST",
            "/Library/VirtualFolders?" + query,
            {
                "LibraryOptions": {
                    "EnableRealtimeMonitor": False,
                    "EnableChapterImageExtraction": False,
                    "EnableTrickplayImageExtraction": True,
                    "ExtractTrickplayImagesDuringLibraryScan": True,
                    "TypeOptions": [{"Type": "Movie", "MetadataFetchers": [], "ImageFetchers": []}],
                }
            },
        )
        wait("Jellyfin library scan", lambda: scan_idle(c))
        c.setup("POST", "/Library/Refresh")

    def scanned():
        for item in c.setup("GET", "/Items?" + MOVIES)["Items"]:
            detail = c.setup("GET", "/Items/" + item["Id"])
            if detail.get("RunTimeTicks") and len(detail.get("MediaStreams", [])) == 5 and detail.get("Trickplay"):
                return detail

    detail = wait("five tracks and seek previews", scanned)
    c.alpha = detail["Id"]
    c.source = detail["MediaSources"][0]["Id"]
    return detail


def track(source, kind, **fields):
    # Jellyfin numbers the sidecar first, Bosh gives it a stable index of its own.
    (result,) = (t for t in source["MediaStreams"] if t["Type"] == kind and fields.items() <= t.items())
    return result


def record(p, n, label, response, **fields):
    key = f"b{n}.x-{label}"
    if key in p.results:
        raise ValueError("duplicate case")
    finding = "D2" if n in (17, 78, 79, 80, 81) else "I3" if n in (91, 93, 95) else "U1"
    p.results[key] = (p.area, " ".join(ROUTES[n]), finding, {"status": response.status, **fields})


def playback_info(p, c, label, body=None, query=""):
    p.current = label
    url = f"/Items/{c.alpha}/PlaybackInfo?UserId={c.user}" + query
    response = c.request("GET" if body is None else "POST", url, body)
    data = response.data
    fields = {"session": bool(data.get("PlaySessionId")), **pick(data, "ErrorCode")}
    sources = data["MediaSources"]
    if sources:
        (source,) = sources
        fields.update(
            pick(
                source,
                "Container SupportsDirectPlay SupportsDirectStream SupportsTranscoding "
                "TranscodingContainer TranscodingSubProtocol",
            )
        )
        fields.update(source=source["Id"] == c.source, url=bool(source.get("TranscodingUrl")))
        if body is None:
            fields["tracks"] = [
                pick(t, "Type Codec Channels IsExternal IsDefault IsForced") for t in source["MediaStreams"]
            ]
        for kind in ("Audio", "Subtitle"):
            index = source.get("Default" + kind + "StreamIndex")
            selected = next((s for s in source["MediaStreams"] if s["Index"] == index), None)
            fields[kind] = pick(selected, "Type Codec Channels IsExternal DeliveryMethod") if selected else None
    record(p, 84 if body is None else 85, label, response, **fields)
    return data


def static_files(p, c, actual):
    length = len(actual)
    for n in (88, 89, 94, 95):
        method, template = ROUTES[n]
        url = template.format(id=c.alpha, file="stream.mkv") + "?static=true&MediaSourceId=" + c.source
        for label, spec, expected, content_range in (
            ("mixed", "Bytes=8-31", actual[8:32], f"bytes 8-31/{length}"),
            ("suffix", "bytes=-32", actual[-32:], f"bytes {length - 32}-{length - 1}/{length}"),
            ("open", f"bytes={length - 16}-", actual[-16:], f"bytes {length - 16}-{length - 1}/{length}"),
            ("past", f"bytes={length}-", b"", f"bytes */{length}"),
            ("reversed", "bytes=4-2", actual, None),
        ):
            r = c.request(method, url, headers={"Range": spec})
            record(
                p,
                n,
                label,
                r,
                type=safe(r.mime),
                ranges=safe(r.headers.get("Accept-Ranges")),
                length=r.headers.get("Content-Length") == str(len(expected)),
                range=r.headers.get("Content-Range") == content_range,
                exact=memoryview(r.body) == (b"" if method == "HEAD" else expected),
            )
        r = c.request(method, template.format(id=MISSING, file="stream.mkv") + "?static=true")
        record(p, n, "absent", r)


def player_get(c, path):
    # Players load the returned address alone. Never follow an off-server or administrative link.
    url = urlsplit(path)
    if url.scheme or url.netloc or not url.path.lower().startswith("/videos/"):
        raise FixtureError("unexpected media URL")
    return c.request("GET", path, headers={"Authorization": ""})


def subtitles(p, c, detail, body):
    for external, label in [(False, "embedded"), (True, "sidecar")]:
        index = track(detail, "Subtitle", IsExternal=external)["Index"]
        info = playback_info(p, c, label, body | {"SubtitleStreamIndex": index})
        sub = track(info["MediaSources"][0], "Subtitle", IsExternal=external)
        base = f"/Videos/{c.alpha}/{c.source}/Subtitles/{index}"
        for n, case, url in (
            (92, "url", sub["DeliveryUrl"]),
            (92, "shift", base + "/50000000/Stream.vtt"),
            (92, "keep", base + "/50000000/Stream.vtt?copyTimestamps=true"),
            (92, "override", base + "/0/Stream.vtt?startPositionTicks=50000000"),
            (90, "query", base + "/Stream.vtt?startPositionTicks=50000000"),
            (91, "head", base + "/Stream.srt"),
            (93, "head", base + "/50000000/Stream.srt"),
        ):
            r = player_get(c, url) if case == "url" else c.request(ROUTES[n][0], url)
            # Compare cue times and text without storing the returned subtitle file.
            cues = re.findall(rb"(?m)^(?:00:)?00:(\d\d)\.000 --> (?:00:)?00:(\d\d)\.000\s+(\w+)", r.body)
            record(
                p,
                n,
                label + "-" + case,
                r,
                type=safe(r.mime),
                cues=[[int(start), int(end), safe(text.decode())] for start, end, text in cues],
                empty=not r.body,
            )


def links(url, response):
    if response.status != 200 or not response.body.startswith(b"#EXTM3U"):
        raise FixtureError(f"playlist HTTP {response.status}")
    return [urljoin(url, line) for line in response.body.decode().splitlines() if line and not line.startswith("#")]


def previews(p, c, detail):
    for label, query in (("chapters", ""), ("intro", "?includeSegmentTypes=Intro")):
        r = c.request("GET", "/MediaSegments/" + c.alpha + query)
        record(p, 83, label, r, markers=[pick(row, "Type StartTicks EndTicks") for row in r.data["Items"]])
    info = detail["Trickplay"][c.source]["320"]
    base = f"/Videos/{c.alpha}/Trickplay/320/"
    url = base + "tiles.m3u8?MediaSourceId=" + c.source
    playlist = c.request("GET", url)
    sheets = links(url, playlist)
    record(
        p,
        137,
        "generated",
        playlist,
        **pick(info, "Width Height TileWidth TileHeight Interval ThumbnailCount"),
        sheets=len(sheets),
        end=playlist.body.strip().endswith(b"#EXT-X-ENDLIST"),
    )
    for label, sheet in [("first", sheets[0]), ("last", sheets[-1])]:
        r = player_get(c, sheet)
        record(
            p, 137, label, r, type=safe(r.mime), jpeg=r.body.startswith(b"\xff\xd8") and r.body.endswith(b"\xff\xd9")
        )
    record(p, 137, "past", c.request("GET", base + "999.jpg?MediaSourceId=" + c.source))


def first_picture(path):
    # Compare H.264 picture bytes across different containers, ignoring headers and timing.
    video = subprocess.check_output(
        [
            "ffmpeg",
            "-nostdin",
            "-i",
            path,
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-c",
            "copy",
            "-bsf:v",
            "h264_mp4toannexb",
            "-f",
            "h264",
            "-",
        ],
        stderr=subprocess.DEVNULL,
    )
    return next(unit.rstrip(b"\0") for unit in video.split(b"\0\0\1") if unit and unit[0] & 31 == 5)


def hls(p, c, root, label, body):
    info = playback_info(p, c, label, body)
    (source,) = info["MediaSources"]
    url = source["TranscodingUrl"]
    variant = links(url, player_get(c, url))[0]
    playlist = player_get(c, variant)
    segments = links(variant, playlist)
    init = re.search(rb'#EXT-X-MAP:URI="([^"]+)"', playlist.body)
    prefix = player_get(c, urljoin(variant, init[1].decode())).body if init else b""
    if label == "remux":
        first = urlsplit(segments[0])
        missing = first._replace(path=first.path.rsplit("/", 1)[0] + "/missing.ts")
        record(p, 87, "missing-file", player_get(c, missing.geturl()))
    for at, segment in [("start", segments[0]), ("seek", segments[len(segments) // 2])]:
        r = player_get(c, segment)
        part = root / "segment"
        part.write_bytes(prefix + r.body)
        streams = json.loads(run("ffprobe", "-show_streams", "-of", "json", part))["streams"]
        copied = {"videoCopy": first_picture(part) == c.picture} if at == "start" else {}
        record(
            p,
            87,
            label + "-" + at,
            r,
            type=safe(r.mime),
            init=bool(prefix),
            **copied,
            streams=[pick(t, "codec_name channels width height") for t in streams],
        )
    report = {
        "ItemId": c.alpha,
        "MediaSourceId": c.source,
        "PlaySessionId": info["PlaySessionId"],
        "PositionTicks": 0,
        "PlayMethod": "Transcode",
    }
    record(p, 79, label, c.request("POST", "/Sessions/Playing", report))
    return report, segments, url


def stop(p, c, label, report):
    record(p, 81, label, c.request("POST", "/Sessions/Playing/Stopped", report))


def segment_folders(work, processes):
    # Linux can put segments in RAM or move a running job to disk. Only inspect
    # this server's managed transcoder, identified by its private work directory.
    yield work / "jobs"
    for line in processes:
        if "bosh-transcoder" in line and f"--work-dir {work} " in line:
            yield Path("/dev/shm") / ("bosh-transcoder-" + line.split()[0])


def processes():
    # Never put command lines or paths in the report.
    return run("ps", "-axww", "-o", "pid=,args=").splitlines()


def workers(root, snapshot):
    movie_path = str(root / MOVIE)
    return {line.split()[0] for line in snapshot if movie_path in line and "ffmpeg" in line}


def resources(root, bosh):
    snapshot = processes()
    if bosh:
        folders = list(segment_folders(root / "server/transcode", snapshot))
        jobs = {file.parent.name for folder in folders for file in folder.glob("*/*.ts")}
        outputs = {tuple(folder / job for folder in folders) for job in jobs}
    else:
        # Jellyfin prefixes each segment with the playlist's stem.
        outputs = {f.parent / f.stem[:32] for f in (root / "server/cache/transcodes").glob("*.ts")}
    return workers(root, snapshot), outputs


def released(root, bosh, job):
    pids, paths = job

    def gone():
        if bosh:
            files = any(path.exists() for folders in paths for path in folders)
        else:
            files = any(any(path.parent.glob(path.name + "*")) for path in paths)
        return not files and pids.isdisjoint(workers(root, processes()))

    # Jellyfin delays deleting the partial files. Bosh waits for the transcoder before replying.
    return gone() if bosh else wait("Jellyfin worker and partial files", gone)


def jobs(p, c, root, body):
    other = copy(c)
    other.device = "second-player"
    other.login()
    other.source = other.setup("GET", "/Items/" + c.alpha)["MediaSources"][0]["Id"]
    stranger = member(c)
    forced = body | {"EnableDirectPlay": False, "AllowVideoStreamCopy": False, "AllowAudioStreamCopy": False}
    first, _, master = hls(p, c, root, "forced", forced)
    one = resources(root, c.bosh)
    second, urls, _ = hls(p, other, root, "second", forced | {"MediaSourceId": other.source})
    both = resources(root, c.bosh)
    if not all(len(a) == 1 and len(pair) == 2 and a < pair for a, pair in zip(one, both)):
        raise FixtureError("expected two live workers with distinct segment files")
    two = tuple(pair - a for a, pair in zip(one, both))

    def cancel(client, query):
        return client.request("DELETE", "/Videos/ActiveEncodings?" + query)

    session = first["PlaySessionId"]
    match = f"deviceId={c.device}&playSessionId={session}"
    for label, query in [
        ("no-device", "playSessionId=" + session),
        ("no-session", "deviceId=" + c.device),
        ("blank", "deviceId=%20&playSessionId=" + session),
        ("unrelated", f"deviceId={c.device}&playSessionId={MISSING}"),
    ]:
        record(p, 78, label, cancel(c, query), bothLive=resources(root, c.bosh) == both)
    before = c.setup("GET", f"/UserItems/{c.alpha}/UserData")
    deleted = cancel(c, match)
    # Check the second worker before waiting for Jellyfin's delayed cleanup. It can finish in that time.
    second_live = all(group <= current for group, current in zip(two, resources(root, c.bosh)))
    record(p, 78, "matching", deleted, released=released(root, c.bosh, one), secondLive=second_live)
    retry = cancel(c, match)
    after = c.setup("GET", f"/UserItems/{c.alpha}/UserData")
    fields = "Played PlayCount PlaybackPositionTicks"
    record(p, 78, "retry", retry, unchanged=pick(before, fields) == pick(after, fields))
    record(p, 87, "first-after-delete", player_get(c, master))
    record(p, 87, "after-delete", player_get(other, urls[len(urls) // 2 + 1]))
    stop(p, c, "first", first)
    stop(p, c, "retry", first)
    record(p, 87, "first-after-stop", player_get(c, master))
    record(p, 87, "after-stop", player_get(other, urls[len(urls) // 2 + 2]))

    # Race a stop against cancellation, then send another report for that play.
    query = f"deviceId={other.device}&playSessionId={second['PlaySessionId']}"
    with ThreadPoolExecutor(max_workers=1) as pool:
        pending = pool.submit(cancel, other, query)
        stop(p, other, "second", second)
        record(p, 78, "concurrent", pending.result(), released=released(root, c.bosh, two))
    late = second | {"PositionTicks": 1200000000}
    record(p, 80, "late", other.request("POST", "/Sessions/Playing/Progress", late))
    data = other.request("GET", f"/UserItems/{c.alpha}/UserData")
    record(p, 17, "late", data, **pick(data.data, fields))

    # Jellyfin matches by play session alone, so give each mismatch a fresh live job.
    for label, client, device in [
        ("wrong-device", c, other.device),
        ("wrong-player", other, c.device),
        ("wrong-profile", stranger, c.device),
    ]:
        info = playback_info(p, c, label, forced)
        url = info["MediaSources"][0]["TranscodingUrl"]
        variant = links(url, player_get(c, url))[0]
        segment = links(variant, player_get(c, variant))[0]
        if player_get(c, segment).status != 200:
            raise FixtureError("no segment before cancellation")
        job = resources(root, c.bosh)
        if any(len(group) != 1 for group in job):
            raise FixtureError("expected one live worker with segment files")
        session = info["PlaySessionId"]
        deleted = cancel(client, f"deviceId={device}&playSessionId={session}")
        alive = resources(root, True) == job if c.bosh else not released(root, False, job)
        record(p, 78, label, deleted, stillLive=alive)
        stop(p, c, label, first | {"PlaySessionId": session})


def delivery(p, bosh):
    p.current = "delivery"
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        path = movie(root)
        with server(root / "server", bosh) as c:
            detail = scan(c, path)
            c.picture = first_picture(path)
            playback_info(p, c, "tracks")
            with path.open("rb") as file, mmap(file.fileno(), 0, access=ACCESS_READ) as actual:
                static_files(p, c, actual)
            previews(p, c, detail)
            # Missing items also count against the profile's ten play requests per second.
            time.sleep(1)
            audio = track(detail, "Audio", Channels=1)["Index"]
            video = {"Type": "Video", "Container": "mkv", "VideoCodec": "h264", "AudioCodec": "aac"}
            profile = {
                "DirectPlayProfiles": [video],
                "TranscodingProfiles": [video | {"Protocol": "hls", "Context": "Streaming", "Container": "ts"}],
                "SubtitleProfiles": [{"Format": "vtt", "Method": "External"}],
            }
            body = {
                "MediaSourceId": c.source,
                "AudioStreamIndex": audio,
                "SubtitleStreamIndex": -1,
                "DeviceProfile": profile,
            }
            stereo = track(detail, "Audio", Channels=2)["Index"]
            playback_info(p, c, "direct", body, f"&AudioStreamIndex={stereo}")
            playback_info(p, c, "file-only", body | {"DeviceProfile": {"DirectPlayProfiles": [video]}})
            playback_info(p, c, "absent", body | {"MediaSourceId": MISSING})
            subtitles(p, c, detail, body)
            limited = profile | {"MaxStreamingBitrate": 1000}
            playback_info(p, c, "limited", body | {"DeviceProfile": limited})
            playback_info(p, c, "override", body | {"DeviceProfile": limited, "MaxStreamingBitrate": 8000000})
            # Leave the ten starts per profile per second window before opening several HLS jobs.
            time.sleep(1)
            remux = profile | {"DirectPlayProfiles": [video | {"Container": "mp4"}]}
            report, _, _ = hls(p, c, root, "remux", body | {"DeviceProfile": remux})
            stop(p, c, "remux", report)
            mp4 = profile | {"TranscodingProfiles": [profile["TranscodingProfiles"][0] | {"Container": "mp4"}]}
            report, _, _ = hls(
                p,
                c,
                root,
                "mp4",
                body
                | {
                    "DeviceProfile": mp4,
                    "EnableDirectPlay": False,
                    "AllowVideoStreamCopy": False,
                    "StartTimeTicks": 600000000,
                },
            )
            stop(p, c, "mp4", report)
            jobs(p, c, root, body)
