"""A loopback M3U tuner and XMLTV guide for disposable Live TV servers."""

import time
from contextlib import contextmanager
from datetime import UTC, datetime, timedelta
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Condition, Thread
from urllib.parse import urlencode

from delivery import record
from playback_users import hidden_channel, live_users
from probe import ROUTES, pick, safe
from servers import LOCAL, MISSING, FixtureError, member, run, server, wait


def guide(now):
    def stamp(seconds):
        return (now + timedelta(seconds=seconds)).strftime("%Y%m%d%H%M%S +0000")

    xml = '<tv><channel id="audit"><display-name>Audit TV</display-name></channel>'
    for start, stop, title, episode, repeat in [
        (-600, 45, "Audit Movie", 0, False),
        (3600, 5400, "Audit Series", 1, False),
        (7200, 9000, "Audit Series", 2, False),
        (10800, 12600, "Audit Series", 1, True),
    ]:
        xml += f'<programme channel="audit" start="{stamp(start)}" stop="{stamp(stop)}"><title>{title}</title>'
        if episode:
            xml += f'<sub-title>Part {episode}</sub-title><category>Series</category>'
            xml += f'<episode-num system="xmltv_ns">0.{episode-1}.</episode-num>'
        else:
            xml += '<category>Movie</category>'
        xml += '<previously-shown/>' if repeat else '<new/>'
        xml += '</programme>'
    return (xml + '</tv>').encode()


@contextmanager
def tuner(root):
    path = root / "feed.ts"
    run("ffmpeg", "-nostdin", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=12", "-f", "lavfi", "-i", "anullsrc",
        "-t", "60", "-c:v", "libx264", "-preset", "ultrafast", "-g", "12", "-c:a", "aac", "-muxrate", "1000000", path)
    feed = path.read_bytes()
    xml = guide(datetime.now(UTC))
    connections = Condition()
    active = 0

    def expect_feed(opened):
        with connections:
            if not connections.wait_for(lambda: bool(active) == opened, timeout=10):
                raise FixtureError("tuner did not open" if opened else "tuner did not close")

    class Tuner(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/feed.ts":
                self.send_response(200)
                self.send_header("Content-Type", "video/mp2t")
                self.end_headers()
                nonlocal active
                with connections:
                    active += 1
                    connections.notify_all()
                try:
                    size = 66 * 188
                    for offset in range(0, len(feed), size):
                        self.wfile.write(feed[offset:offset + size])
                        time.sleep(0.1)
                except ConnectionError:
                    pass
                finally:
                    with connections:
                        active -= 1
                        connections.notify_all()
                return
            data = {"/guide.xml": xml, "/list.m3u": playlist}.get(self.path)
            if not data:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer((LOCAL, 0), Tuner) as http:
        url = f"http://{LOCAL}:{http.server_port}"
        playlist = (f'#EXTM3U x-tvg-url="{url}/guide.xml"\n'
                    f'#EXTINF:-1 tvg-id="audit" tvg-chno="1" group-title="Audit",Audit TV\n{url}/feed.ts\n').encode()
        thread = Thread(target=http.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
        thread.start()
        try:
            yield url, expect_feed
        finally:
            http.shutdown()
            thread.join()


def configure(c, root, url):
    playlist = url + "/list.m3u"
    if c.bosh:
        for kind in ("movies", "shows"):
            folder = root / kind
            folder.mkdir()
            c.setup("POST", "/api/v1/libraries", {"name": kind, "kind": kind, "locations": [{"root": str(folder)}]})
        c.setup("POST", "/api/v1/live/providers", {"integration": "m3u", "settings": {"address": playlist}})
    else:
        c.setup("POST", "/LiveTv/TunerHosts", {"Type": "m3u", "Url": playlist, "TunerCount": 2})
        c.setup("POST", "/LiveTv/ListingProviders", {"Type": "xmltv", "Path": url + "/guide.xml"})


def viewer(c):
    other = member(c)
    if c.bosh:
        c.setup("PUT", f"/api/v1/profiles/{other.profile}/limits", {"live_tv": {"watch": True, "record": False}})
    else:
        policy = c.setup("GET", f"/Users/{other.user}")["Policy"]
        policy.update(EnableLiveTvAccess=True, EnableLiveTvManagement=False, EnableContentDeletion=False)
        c.setup("POST", f"/Users/{other.user}/Policy", policy)
    other.login()
    policy = other.setup("GET", "/Users/Me")["Policy"]
    if not policy["EnableLiveTvAccess"] or policy["EnableLiveTvManagement"]:
        raise FixtureError("viewer policy")
    return other


def tune(p, c, channel, expect_feed):
    info = c.request("GET", f"/Items/{channel}/PlaybackInfo?UserId={c.user}")
    (source,) = info.data["MediaSources"]
    record(p, 84, "channel", info, opening=safe(source.get("RequiresOpening")), token=bool(source.get("OpenToken")))
    body = {"OpenToken": source["OpenToken"], "UserId": c.user, "ItemId": channel}
    opened = p(74, "U1", "x-open", actor=c, body=body)["MediaSource"]
    expect_feed(True)
    query = urlencode({"LiveStreamId": opened["LiveStreamId"]})
    p(75, "U1", "x-close", query, actor=c)
    expect_feed(False)


def created(p, c, n, name):
    response = c.request(*ROUTES[n])
    (item,) = response.data["Items"]
    p.live_ids[item["Id"]] = name
    p(n, "U1", "x-created", response=response)
    return item["Id"]


def timers(p, c, other, one, repeat):
    body = p(104, "B7", "x-known", "ProgramId=" + one, actor=c)
    p(104, "B7", "x-repeat", "ProgramId=" + repeat, actor=c)
    p(104, "B7", "x-viewer", "ProgramId=" + one, actor=other)
    p(104, "B7", "x-viewer-generic", actor=other)
    for n in (105, 110):
        p(n, "B7", "x-viewer-missing", actor=other, id=MISSING)
    for n in (103, 109):
        p(n, "U1", "x-viewer", actor=other, body=body)
        p(n, "U1", "x-invalid", actor=c, body={"ProgramId": "bad"})
    p(103, "U1", "x-create", actor=c, body=body)
    tid = created(p, c, 102, "single")
    p(105, "B7", "x-viewer", actor=other, id=tid)
    p(107, "U1", "x-viewer", actor=other, id=tid)
    single = p(105, "U1", "x-single", actor=c, id=tid)
    p(106, "U1", "x-viewer", actor=other, id=tid, body=single | {"PostPaddingSeconds": 90})
    p(106, "U1", "x-edit", actor=c, id=tid, body=single | {"PostPaddingSeconds": 60})
    p(105, "U1", "x-edited", actor=c, id=tid)
    p(107, "U1", "x-cancel", actor=c, id=tid)
    p(102, "U1", "x-canceled", actor=c)
    p(105, "B7", "x-canceled", actor=c, id=tid)
    p(109, "U1", "x-create", actor=c, body=body | {"RecordNewOnly": False, "RecordAnyChannel": False})
    sid = created(p, c, 108, "series")
    p(110, "B7", "x-viewer", actor=other, id=sid)
    p(112, "U1", "x-viewer", actor=other, id=sid)
    rule = p(110, "U1", "x-series", actor=c, id=sid)
    p(111, "U1", "x-viewer", actor=other, id=sid, body=rule | {"KeepUpTo": 3})
    p(111, "U1", "x-edit", actor=c, id=sid, body=rule | {"PrePaddingSeconds": 60, "KeepUpTo": 2})
    p(110, "U1", "x-edited", actor=c, id=sid)
    p(102, "U1", "x-episodes", "SeriesTimerId=" + sid, actor=c)
    p(112, "U1", "x-cancel", actor=c, id=sid)
    p(108, "U1", "x-canceled", actor=c)
    p(102, "U1", "x-after-series", actor=c)
    p(110, "B7", "x-canceled", actor=c, id=sid)


def recording(p, c, other, movie, root):
    body = p(104, "B7", "x-movie", "ProgramId=" + movie, actor=c)
    p(103, "U1", "x-record", actor=c, body=body)

    def finished():
        if any(t["ProgramId"] == movie for t in c.setup("GET", "/LiveTv/Timers")["Items"]):
            return None
        items = c.setup("GET", "/LiveTv/Recordings")["Items"]
        if items and items[0].get("RunTimeTicks", 0) > 0:
            return items[0]["Id"]

    rid = wait("finished movie", finished)
    p.live_ids[rid] = "recording"
    p(113, "U1", "x-finished", actor=c)
    p(117, "U1", "x-movie", actor=c, id=rid)
    p(113, "U1", "x-viewer", actor=other)
    p(118, "U1", "x-viewer", actor=other, id=rid)
    info = c.request("GET", f"/Items/{rid}/PlaybackInfo?UserId={c.user}")
    (source,) = info.data["MediaSources"]
    record(p, 84, "recording", info, tracks=[pick(t, "Type Codec") for t in source["MediaStreams"]])
    query = urlencode({"static": "true", "MediaSourceId": source["Id"]})
    response = c.request("GET", f"/Videos/{rid}/stream.ts?" + query)
    path = root / "received.ts"
    path.write_bytes(response.body)
    frames = run("ffmpeg", "-nostdin", "-i", path, "-map", "0:v:0", "-frames:v", "3", "-f", "framemd5", "-")
    record(p, 88, "recording", response, type=safe(response.mime),
           frames=sum(1 for line in frames.splitlines() if line.startswith("0,")))
    p(118, "U1", "x-remove", actor=c, id=rid)
    p(113, "U1", "x-removed", actor=c)
    p(117, "U1", "x-removed", actor=c, id=rid)


def configured(p, bosh):
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        with server(root / "server", bosh) as c, tuner(root) as (url, expect_feed):
            c.login()
            configure(c, root, url)

            def guide_ready():
                response = c.request(*ROUTES[70])
                if response.status == 200 and len(response.data["Items"]) == 4:
                    return response

            guide_page = wait("guide", guide_ready)
            channels = c.request(*ROUTES[68])
            (station,) = channels.data["Items"]
            channel = station["Id"]
            p.live_ids[channel] = "channel"
            programs = sorted(guide_page.data["Items"], key=lambda t: t["StartDate"])
            movie, one, two, repeat = [item["Id"] for item in programs]
            p.live_ids.update({movie: "movie", one: "first", two: "second", repeat: "repeat"})
            for n in (66, 67, 72):
                p(n, "U1", "x-configured", actor=c)
            p(68, "U1", "x-configured", response=channels)
            p(69, "U1", "x-configured", actor=c, id=channel)
            p(70, "U1", "x-configured", response=guide_page)
            p(73, "U1", "x-configured", actor=c, id=one)
            p(104, "B7", "x-configured", actor=c)
            p(71, "U1", "x-configured", actor=c, body={"ChannelIds": [channel]})
            p(104, "B7", "x-configured-missing", "ProgramId=" + MISSING, actor=c)
            other = viewer(c)
            live_users(p, c, other, channel, expect_feed)
            tune(p, c, channel, expect_feed)
            timers(p, c, other, one, repeat)
            recording(p, c, other, movie, root)
            hidden_channel(p, c, other, channel)
