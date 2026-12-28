"""Focused picture checks on disposable servers. See docs/jellyfin-comparison.md."""

import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from catalog import make_poster, upload_picture
from item_queries import check
from list_cases import refresh
from probe import picture
from servers import Client, FixtureError, build, library, member, movies, restrict, server, wait


RESIZE = "maxHeight=280&quality=90"
ITEMS = ("item", "indexed")
PROFILES = ("profile", "legacy")

# Expected sizes in portrait, landscape and square order.
ORIGINAL = ((640, 960), (960, 640), (640, 640))
HEIGHT_280 = ((187, 280), (420, 280), (280, 280))
CASES = {
    "": ORIGINAL,
    "width=200": ((200, 300), (200, 133), (200, 200)),
    "height=280": HEIGHT_280,
    "width=240&height=240": ((160, 240), (240, 160), (240, 240)),
    RESIZE: HEIGHT_280,
    "maxWidth=480&maxHeight=280&quality=90": HEIGHT_280,
    "MaxWidth=500&format=jpg": ((500, 750), (500, 333), (500, 500)),
    "maxWidth=239": ((239, 359), (239, 159), (239, 239)),
    "maxWidth=240&format=png": ((240, 360), (240, 160), (240, 240)),
    "maxWidth=241": ((241, 362), (241, 161), (241, 241)),
}


def paths(c):
    item = f"/Items/{c.alpha}/Images/Primary"
    return {
        "item": item + "?", "indexed": item + "/0?",
        "profile": f"/UserImage?userId={c.user}&", "legacy": f"/Users/{c.user}/Images/Primary?",
    }


def dimensions(c, route, path, shape):
    for query, sizes in CASES.items():
        label = f"{route} {shape} {query}"
        response = c.request("GET", path + query)
        check(response.status == 200, label + " GET")
        image = picture(response)
        png = query.endswith("=png")
        check(response.mime == ("image/png" if png else "image/jpeg"), label + " type")
        check(response.body.startswith(b"\x89PNG\r\n\x1a\n") if png else image["jpeg"], label + " format")
        expected = sizes[shape]
        if not c.bosh:
            if route in PROFILES:
                expected = ORIGINAL[shape]
            elif query == "width=240&height=240":
                expected = (240, 240)
            elif query == "maxWidth=239" and shape == 0:
                expected = (239, 358)  # Jellyfin rounds 358.5 to even.
        check((image["width"], image["height"]) == expected, label + " size")
        control = "private, no-cache" if c.bosh else "public"
        check(response.headers.get("Cache-Control") == control and image["etag"] == c.bosh, label + " cache")


def cache(c, path, tag, previous):
    path += RESIZE + "&tag="
    url = path + tag
    current = c.request("GET", url)
    control = ("private" if c.bosh else "public") + ", max-age=31536000, immutable"
    etag = current.headers.get("ETag")
    check(current.status == 200 and etag and current.headers.get("Cache-Control") == control, "tagged GET")
    head = c.request("HEAD", url)
    check(head.status == 200 and not head.body, "tagged HEAD")
    for field in ("ETag", "Content-Type", "Cache-Control", "Content-Length"):
        check(head.headers.get(field) == current.headers.get(field), "HEAD " + field)
    check(int(head.headers["Content-Length"]) == len(current.body), "length")
    again = c.request("GET", url)
    check(again.status == 200 and again.body == current.body and again.headers.get("ETag") == etag, "repeat")
    for method in ("GET", "HEAD"):
        match = c.request(method, url, headers={"If-None-Match": etag})
        check(match.status == 304 and not match.body, "conditional " + method)
        check(match.headers.get("ETag") == etag and match.headers.get("Cache-Control") == control, "304 headers")
    if previous:
        old_tag, old_etag, old_body = previous
        check(tag != old_tag and current.body != old_body and etag != old_etag, "replacement")
        stale = c.request("GET", path + old_tag, headers={"If-None-Match": old_etag})
        if c.bosh:
            check(stale.status == 200 and stale.body == current.body and stale.headers.get("ETag") == etag, "new bytes")
            check(stale.headers.get("Cache-Control") == "private, no-cache", "stale tag")
        else:
            check(stale.status == 304 and stale.headers.get("ETag") == old_etag, "old tag")
    return tag, etag, current.body


def access(c, previous):
    other = member(c)
    routes = paths(c)
    for route, path in routes.items():
        profile = route in PROFILES
        missing = path.replace(c.user, other.user) if profile else path.replace(c.alpha, c.beta)
        for method in ("GET", "HEAD"):
            check(c.request(method, missing).status == 404, route + " missing")
        result = other.request("GET", path + RESIZE, headers={"If-None-Match": previous[route][1]})
        expected = (404 if profile else 304) if c.bosh else 200
        check(result.status == expected, route + " second account")

    def conditional(actor, route, expected):
        tag, etag, _ = previous[route]
        url = routes[route] + RESIZE + "&tag=" + tag
        for method in ("GET", "HEAD"):
            result = actor.request(method, url, headers={"If-None-Match": etag})
            check(result.status == expected, route + " conditional " + method)
            if expected == 404 and c.bosh:
                check("ETag" not in result.headers, route + " hidden validator")

    for route in ITEMS:
        conditional(other, route, 304)
    restrict(c, other)
    for route in ITEMS:
        conditional(other, route, 404)
    # A loader without a token uses the profile tag tied to this sign-in.
    guest = Client(c.port, c.bosh)
    for route in PROFILES:
        conditional(guest, route, 304)
    c.setup("POST", "/Sessions/Logout")
    for route in PROFILES:
        conditional(guest, route, 404 if c.bosh else 304)


def exercise(root, c):
    films = root / "Movies"
    movies(films)
    c.login()
    if c.bosh:
        wait("transcoder", lambda: c.setup("GET", "/api/v1/playback/settings").get("transcoder"))
    previous = {}
    for i, (width, height) in enumerate(ORIGINAL):
        poster = make_poster(films, width, height, i)
        if i == 0:
            library(c, films)
        elif c.bosh:
            c.setup("POST", f"/api/v1/libraries/{c.library}/scan")
        else:
            refresh(c)
        upload_picture(c, poster.read_bytes())

        def changed():
            tag = c.setup("GET", "/Items/" + c.alpha)["ImageTags"].get("Primary")
            return tag if tag and (not previous or tag != previous["item"][0]) else None

        item = wait("changed poster", changed)
        profile = c.setup("GET", "/Users/Me")["PrimaryImageTag"]
        for route, path in paths(c).items():
            dimensions(c, route, path, i)
            tag = item if route in ITEMS else profile
            previous[route] = cache(c, path, tag, previous.get(route))
    access(c, previous)


def main():
    build()
    for name in ("Bosh", "Jellyfin"):
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            with server(root / "server", name == "Bosh") as client:
                exercise(root, client)
                print(f"PASS {name} pictures", flush=True)


if __name__ == "__main__":
    try:
        main()
    except FixtureError as error:
        sys.exit(f"FIXTURE {error}")
    except Exception as error:
        sys.exit(f"INCOMPLETE pictures ({type(error).__name__})")
