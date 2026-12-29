"""Which user limits PlaybackInfo, who owns the play and who gets progress."""

import time
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from uuid import UUID

from probe import ROUTES, pick
from servers import MISSING, library, member, movies, restrict, server
from session_events import connected
from watch_history import state

ZERO = "0" * 32


def record(p, n, label, response, **fields):
    key = f"b{n}.x-profile-{label}"
    if key in p.results:
        raise ValueError("duplicate playback profile case")
    p.results[key] = (p.area, " ".join(ROUTES[n]), "I1", {"status": response.status, **fields})


def info(p, actor, item, n, label, *users, body=None):
    p.current = f"b{n}.x-profile-{label}"
    method, path = ROUTES[n]
    query = urlencode([("userId" if i == 0 else "UserId", user) for i, user in enumerate(users)])
    headers = {"Content-Type": "application/json"} if isinstance(body, bytes) else None
    # Keep the fixture below Bosh’s ten play starts per profile per second.
    if actor.bosh:
        time.sleep(0.11)
    response = actor.request(method, path.format(id=item) + ("?" + query if query else ""), body, headers)
    data = response.data or {}
    sources = data.get("MediaSources", [])
    fields = {"session": bool(data.get("PlaySessionId")), "sources": len(sources), **pick(data, "ErrorCode")}
    if sources:
        (source,) = sources
        if p.area == "live":
            fields.update(opened=bool(source.get("LiveStreamId")))
        else:
            fields.update(pick(source, "SupportsDirectPlay SupportsDirectStream SupportsTranscoding"))
            fields.update(url=bool(source.get("TranscodingUrl")))
    record(p, n, label, response, **fields)
    return data


def binding(p, c, other):
    for actor, role, target in ((other, "member", c.user), (c, "admin", other.user)):
        own = actor.user
        for n in (84, 85):
            for key, ids in [
                ("absent", ()), ("self", (own,)), ("other", (target,)), ("empty", ("",)), ("space", (" ",)),
                ("zero", (ZERO,)), ("bad", ("bad",)), ("unknown", (MISSING,)), ("self-first", (own, target)),
                ("other-first", (target, own)), ("empty-first", ("", target)), ("bad-first", ("bad", own)),
                ("bad-last", (own, "bad")), ("braces", ("{" + str(UUID(own)) + "}",)),
            ]:
                info(p, actor, c.alpha, n, f"{role}-{key}", *ids)
        for key, value in [
            ("self", own), ("other", target), ("null", None), ("empty", ""), ("space", " "), ("zero", ZERO),
            ("bad", "bad"), ("unknown", MISSING), ("number", 1), ("object", {}), ("array", []), ("bool", False),
        ]:
            info(p, actor, c.alpha, 85, f"{role}-body-{key}", body={"uSeRiD": value})
        for key, query, value in [
            ("self-other", own, target), ("other-self", target, own), ("empty-other", "", target),
            ("zero-other", ZERO, target), ("self-bad", own, "bad"), ("bad-self", "bad", own),
            ("self-number", own, 5),
        ]:
            info(p, actor, c.alpha, 85, f"{role}-{key}", query, body={"UserId": value})
        info(p, actor, c.alpha, 84, f"{role}-get-body", body={"UserId": target})
        for key, body in [
            ("last-self", {"userId": target, "UserId": own}), ("last-other", {"UserId": own, "userId": target}),
            ("bad-then-null", b'{"UserId":"bad","UserId":null}'), ("broken", b'{'), ("not-object", []),
        ]:
            info(p, actor, c.alpha, 85, f"{role}-{key}", body=body)


def ownership(p, c, other):
    c.setup("POST", "/Sessions/Capabilities?SupportsMediaControl=true&PlayableMediaTypes=Video")
    with connected(c):
        play = info(p, c, c.alpha, 85, "owner", body={"UserId": other.user})
        for n, ticks in ((79, 0), (80, 1230000000), (81, 1230000000)):
            body = {"ItemId": c.alpha, "PlaySessionId": play["PlaySessionId"], "PositionTicks": ticks}
            response = c.request(*ROUTES[n], body)
            record(p, n, "owner", response)
            if n == 79:
                rows = c.request(*ROUTES[119])
                playing = [row for row in rows.data if row.get("NowPlayingItem", {}).get("Id") == c.alpha]
                record(p, 119, "owner", rows, playing=len(playing), caller=[r["UserId"] == c.user for r in playing])
        for actor, role in ((c, "admin"), (other, "member")):
            response = actor.request("GET", f"/UserItems/{c.alpha}/UserData")
            record(p, 17, role, response, **state(response.data))


def limited(p, c, other):
    if c.bosh:
        c.setup("PUT", f"/api/v1/profiles/{other.profile}/limits", {"conversion": False})
    else:
        policy = c.setup("GET", f"/Users/{other.user}")["Policy"]
        policy.update(EnableVideoPlaybackTranscoding=False, EnableAudioPlaybackTranscoding=False,
                      EnablePlaybackRemuxing=False)
        c.setup("POST", f"/Users/{other.user}/Policy", policy)
    for n in (84, 85):
        info(p, c, c.alpha, n, "limited", other.user)
        info(p, other, c.alpha, n, "limited-self")
        info(p, c, c.alpha, n, "unlimited", c.user)
    convert = {"Type": "Video", "Protocol": "hls", "Container": "ts", "VideoCodec": "h264", "AudioCodec": "aac",
               "Context": "Streaming"}
    body = {"DeviceProfile": {"TranscodingProfiles": [convert]}, "EnableDirectPlay": False, "AllowVideoStreamCopy": False}
    info(p, c, c.alpha, 85, "convert", body=body | {"UserId": other.user})
    info(p, c, c.alpha, 85, "unknown-device", MISSING, body=body)
    restrict(c, other)
    for n in (84, 85):
        info(p, c, c.alpha, n, "hidden", other.user)
        info(p, other, c.alpha, n, "hidden-self")
    info(p, c, c.alpha, 85, "hidden-body", body={"UserId": other.user})
    info(p, c, c.alpha, 85, "hidden-query", other.user, body={"UserId": c.user})
    info(p, c, c.alpha, 85, "visible-query", c.user, body={"UserId": other.user})


def playback_users(p, owner):
    # Isolate watch state, permissions and playback rate limits from the other areas.
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        movies(root / "Movies")
        with server(root / "server", owner.bosh) as c:
            c.login()
            library(c, root / "Movies")
            other = member(c)
            binding(p, c, other)
            ownership(p, c, other)
            limited(p, c, other)


def live_users(p, c, other, channel, expect_feed):
    info(p, other, channel, 84, "live-other", c.user)
    info(p, other, channel, 85, "live-other", body={"UserId": c.user, "AutoOpenLiveStream": True})
    info(p, other, channel, 85, "live-invalid", "bad", body={"AutoOpenLiveStream": True})
    expect_feed(False)
    info(p, other, channel, 85, "live-query", other.user, body={"UserId": c.user})
    info(p, c, channel, 84, "live-admin", other.user)
    opened = info(p, c, channel, 85, "live-admin", body={"UserId": other.user, "AutoOpenLiveStream": True})
    expect_feed(True)
    query = urlencode({"LiveStreamId": opened["MediaSources"][0]["LiveStreamId"]})
    c.setup("POST", "/LiveStreams/Close?" + query)
    expect_feed(False)


def hidden_channel(p, c, other, channel):
    if c.bosh:
        c.setup("PUT", f"/api/v1/profiles/{other.profile}/limits", {"live_tv": {"watch": False, "record": False}})
    else:
        policy = c.setup("GET", f"/Users/{other.user}")["Policy"]
        policy.update(EnableLiveTvAccess=False)
        c.setup("POST", f"/Users/{other.user}/Policy", policy)
    for n in (84, 85):
        info(p, c, channel, n, "live-hidden", other.user)
