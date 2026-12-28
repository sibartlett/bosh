"""Populated library and profile checks, separate from the audit's bare movies."""

import base64
import os
import secrets
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode

from item_queries import check, episodes, fixtures, populated
from probe import Probe, pick
from servers import MOVIES, Client, library, member, restrict, run, server, wait
from session_events import sign_in


def make_poster(films, width=640, height=960, revision=0):
    poster = films / "Audit Alpha (2025)-poster.jpg"
    run("ffmpeg", "-nostdin", "-y", "-f", "lavfi", "-i", f"testsrc2=size={width}x{height}", "-frames:v", "1", poster)
    # Each replacement needs a distinct modification time, past the scanner's settling period.
    os.utime(poster, (1700000000 + 86400 * revision,) * 2)
    return poster


def upload_picture(c, poster):
    if c.bosh:
        upload = c.request("PUT", f"/api/v1/profiles/{c.profile}/picture", poster, {"Content-Type": "image/jpeg"})
    else:
        upload = c.request("POST", "/UserImage", base64.b64encode(poster), {"Content-Type": "image/jpeg"})
    check(upload.status in (200, 204), f"profile picture HTTP {upload.status}")


def artwork(p, c, poster):
    upload_picture(c, poster)
    for n, label, query in (
        (43, "poster", ""),
        (43, "bounded", "maxWidth=320"),
        (44, "bounded", "maxWidth=320"),
        (45, "height", "maxHeight=360"),
        (46, "height", "maxHeight=360"),
        (43, "rounded", "maxWidth=200"),
        (43, "moonfin", "maxHeight=280&quality=90"),
        (43, "moonfin-box", "maxWidth=480&maxHeight=280&quality=90"),
        (43, "home-assistant", "MaxWidth=500&format=jpg"),
        (43, "square", "width=240&height=240"),
        (161, "portrait", "userId=" + c.user + "&maxWidth=160"),
        (162, "portrait", "maxWidth=160"),
    ):
        p(n, "U1", "x-" + label, query, id=c.user if n == 162 else c.alpha)


def metadata(p, c, shows):
    # Keep all the positive and negative filter controls in the standalone check.
    populated(c)
    for n in (0, 1):
        p(n, "B2", "x-nfo", "ParentId=" + c.view)
    p(1, "B2", "x-nfo-movies", "IncludeItemTypes=Movie")
    movie = p(28, "B2", "x-nfo")
    p.results[p.current][-1].update(
        plot=movie.get("Overview") == "Plot",
        actor=any(row.get("Name") == "Sample Actor" for row in movie.get("People", [])),
        imdb=movie.get("ProviderIds", {}).get("Imdb") == "tt1234567",
        tmdb=movie.get("ProviderIds", {}).get("Tmdb") == "12345",
        **pick(movie, "OfficialRating Genres Tags"),
    )
    for n in (26, 27):
        p(n, "B2", "x-actor", MOVIES + "&Person=Sample%20Actor")
        p(n, "B2", "x-tag", MOVIES + "&Tags=Sample")
    first = episodes(c, shows)
    p.folders[first["SeasonId"]] = "season"
    p.folders[first["Id"]] = "first"
    for n in (134, 135):
        p(n, "B2", "x-show", id=first["SeriesId"])
    episode = p(28, "B2", "x-episode", id=first["Id"])
    p.results[p.current][-1].update(pick(episode, "OfficialRating"))
    return first["Id"]


def pair_viewer(p, c):
    app = Client(c.port, c.bosh, "Viewer")
    # Jellyfin's closest equivalent to a second profile is an independent user.
    if c.bosh:
        app.profile = c.setup("POST", "/api/v1/account/profiles", {"name": app.name})["id"]
        c.viewer = app.profile.replace("-", "")
        approver = c
    else:
        c.viewer = c.setup("POST", "/Users/New", {"Name": app.name, "Password": app.password})["Id"]
        approver = sign_in(app, "approver")
    pending = p(97, "I1", "x-viewer", actor=app)
    query = urlencode({"secret": pending["Secret"]})
    p(99, "I1", "x-waiting", query, actor=app)
    code = pending["Code"]
    p(100, "I1", "x-viewer", "code=" + code, actor=approver)
    if c.bosh:
        c.approve_pairing(code, app.profile)
    ready = p(99, "I1", "x-ready", query, actor=app)
    check(ready["Secret"] == pending["Secret"], "poll changed pairing secret")
    signed = p(101, "I1", "x-viewer", actor=app, body={"Secret": pending["Secret"]})
    check(signed["User"]["Id"] == c.viewer, "wrong paired profile")
    app.user = c.viewer
    app.token = signed["AccessToken"]
    p(152, "I1", "x-paired", actor=app)
    p(99, "I1", "x-used", query, actor=app)
    return app


def roles(p, c, episode):
    other = member(c)
    c.other = other.user
    p(158, "I1", "x-member", response=other.auth)
    viewer = pair_viewer(p, c)
    p(154, "I1", "x-main", actor=viewer, id=c.user)
    p(16, "I1", "x-sibling", "userId=" + c.user, actor=viewer, body={"PlayCount": 13})
    p(17, "I1", "x-main-after-sibling")
    p(154, "I1", "x-viewer", id=c.viewer)
    p(162, "I1", "x-family", actor=viewer, id=c.user)
    p(162, "I1", "x-outsider", actor=other, id=c.user)
    p(28, "I1", "x-before-limits", actor=viewer, id=episode)
    restrict(c, viewer, [c.library])
    p(20, "I1", "x-movies-only", actor=viewer)
    p(26, "I1", "x-movies-only", MOVIES, actor=viewer)
    p(28, "I1", "x-restricted", actor=viewer, id=episode)
    p(28, "I1", "x-unrestricted", actor=other, id=episode)
    p(43, "I1", "x-visible", "maxWidth=160", actor=viewer)
    restrict(c, viewer)
    p(43, "I1", "x-restricted", "maxWidth=160", actor=viewer)
    p(28, "I1", "x-restricted-movie", actor=viewer)
    p(155, "I1", "x-paired", actor=viewer)
    p(152, "I1", "x-ended", actor=viewer)
    p(152, "I1", "x-main")
    second = sign_in(c, "second")
    p(152, "I1", "x-second", actor=second)
    password = secrets.token_urlsafe(24)
    p(160, "I1", "x-change", id=c.user, body={"CurrentPw": c.password, "NewPw": password})
    for label, actor in (("caller", c), ("old-token", second), ("independent", other)):
        p(152, "I1", "x-" + label, actor=actor)
    c.password = password
    p(158, "I1", "x-changed", response=c.login())


def audio(p, c):
    other = member(c)
    restrict(c, other)
    for label, parent, actor in (
        ("mixed", "&ParentId=" + c.view, c),
        ("hidden", "&ParentId=" + c.view, other),
        ("restricted", "", other),
    ):
        reason = "B2" if actor is c else "I1"
        filters = p(1, reason, "x-audio-" + label, "IncludeItemTypes=Movie" + parent, actor=actor)
        if actor is c:
            check([row["Value"] for row in filters["AudioLanguages"]] == ["eng", "und"], "mixed audio choices")
        for code in ("und", "eng"):
            p(26, reason, f"x-{code}-{label}", MOVIES + parent + "&AudioLanguages=" + code, actor=actor)


def catalog(parent, owner):
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        films = fixtures(root)
        poster = make_poster(films)
        for name in ("server", "mixed"):
            parent.current = "setup"
            # Keep the original two untagged movies and NFO cases intact on the first server.
            if name == "mixed":
                alpha = films / "Audit Alpha (2025).mp4"
                original = alpha.rename(root / "original.mp4")
                run("ffmpeg", "-nostdin", "-i", original, "-c", "copy", "-metadata:s:a:0", "language=eng", alpha)
                os.utime(alpha, (1700000000,) * 2)
            with server(root / name, owner.bosh) as c:
                c.login()
                if name == "mixed" and c.bosh:
                    wait("transcoder", lambda: c.setup("GET", "/api/v1/playback/settings").get("transcoder"))
                library(c, films)
                p = Probe(c)
                p.area = parent.area
                p.results = parent.results
                try:
                    if name == "mixed":
                        audio(p, c)
                    else:
                        episode = metadata(p, c, root / "Shows")
                        artwork(p, c, poster.read_bytes())
                        roles(p, c, episode)
                finally:
                    # The runner reports failures on the outer probe.
                    parent.current = p.current or "setup"
