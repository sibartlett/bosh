"""Library ownership, navigation and playlist edits on the disposable servers."""

from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode

from servers import MISSING, FixtureError, member, restrict, scan_idle, server, wait


def owned(c, library):
    """Check the native library and managing app, which the Jellyfin DTO omits."""
    rows = c.setup("GET", f"/api/v1/libraries/{library}/collections")["items"]
    result = set()
    for row in rows:
        made = row["made"]
        if "builtin" in made:
            continue
        if row["library"].replace("-", "") != library.replace("-", "") or made.get("kept_by") != "Audit":
            raise FixtureError("wrong collection library or app")
        result.add(row["id"].replace("-", ""))
    return result


def collection_contents(p, c, label):
    p(26, "I2", label, "ParentId=" + c.collection)
    if c.bosh and owned(c, c.library) != {c.empty, c.collection}:
        raise FixtureError("unexpected collections in Movies")


def refresh(c):
    """Require a new completed scan, even if the task has not started yet."""
    if c.bosh:
        path = f"/api/v1/libraries/{c.library}/scan"
        c.setup("POST", path)
        wait("Movies scan", lambda: c.setup("GET", path)["queued"] is False)
        return

    def completed():
        tasks = c.setup("GET", "/ScheduledTasks")
        scan = next(t for t in tasks if t["Key"] == "RefreshLibrary")
        result = scan.get("LastExecutionResult") or {}
        if scan["State"] == "Idle" and result.get("Status") == "Completed":
            return result["EndTimeUtc"]
        return None

    previous = wait("previous scan", completed)
    c.setup("POST", "/Library/Refresh")
    wait("playlist scan", lambda: (end := completed()) and end != previous)


def playlist_edits(p, c):
    playlist = c.playlist
    p(57, "I2", "x-replace", id=playlist, body={"Ids": [c.beta, c.alpha, c.beta]})
    p(56, "I2", "x-replaced", id=playlist)
    entries = p(58, "I2", "x-duplicates", id=playlist)["Items"]
    p(60, "I2", "x-duplicate", "entryIds=" + entries[-1]["PlaylistItemId"], id=playlist)
    p(58, "I2", "x-without-duplicate", id=playlist)
    # Give the denied move two distinct entries on both servers.
    p(57, "I2", "x-pair", id=playlist, body={"Ids": [c.beta, c.alpha]})
    entries = p(58, "I2", "x-pair", id=playlist)["Items"]
    c.entry = entries[0]["PlaylistItemId"]


def navigation(p, c):
    for n in (20, 21, 22, 23, 25, 26, 27):
        p(n, "I1", "x-populated")
    p(20, "I1", "x-include-hidden", "IncludeHidden=true")
    root = p(26, "I1", "x-folders", "Fields=ParentId")["Items"]
    for kind in ("boxsets", "playlists"):
        folder = next(i["Id"] for i in root if i.get("CollectionType") == kind)
        p(26, "I2", "x-open-" + kind, f"ParentId={folder}&SortBy=SortName")
    for attr in ("alpha", "view", "collection", "playlist"):
        p(42, "B5", "x-populated-" + attr, id=getattr(c, attr))
    for n in (20, 22, 25, 26):
        p(n, "I1", "x-member-lists", actor=c.member)
    p(26, "I2", "x-member-playlists", "Recursive=true&IncludeItemTypes=Playlist", actor=c.member)
    p(42, "B5", "x-private", id=c.playlist, actor=c.member)
    # Editing Empty can leave the movie year on Jellyfin’s folder. Read the untouched folder first.
    p(52, "I2", "x-empty", "ids=" + c.beta, id=c.empty)
    p(26, "I2", "x-empty-added", "ParentId=" + c.empty)
    p(53, "I2", "x-empty", "ids=" + c.beta, id=c.empty)
    p(26, "I2", "x-empty-removed", "ParentId=" + c.empty)


def playlist_access(p, c):
    other = c.member
    playlist = c.playlist
    p(56, "I2", "x-member", id=playlist, actor=other)
    p(57, "I2", "x-member", id=playlist, actor=other, body={"Name": "Member", "Ids": [c.alpha]})
    p(59, "I2", "x-member", "ids=" + c.alpha, id=playlist, actor=other)
    p(61, "I2", "x-member", id=playlist, entry=c.entry, index=1, actor=other)
    p(60, "I2", "x-member", "entryIds=" + c.entry, id=playlist, actor=other)
    p(56, "I2", "x-owner", id=playlist)
    p(58, "I2", "x-owner", id=playlist)
    p(28, "I2", "x-owner-list", id=playlist)
    p(64, "I2", "x-share", id=playlist, user=c.other, body={"CanEdit": True})
    p(63, "I2", "x-share", id=playlist, user=c.other)
    for n in (56, 58):
        p(n, "I2", "x-after-share", id=playlist, actor=other)
    p(59, "I2", "x-after-share", "ids=" + c.alpha, id=playlist, actor=other)
    for n in (56, 62, 63):
        p(n, "I2", "x-still-owner", id=playlist)
    p(26, "I2", "x-after-share", "Recursive=true&IncludeItemTypes=Playlist", actor=other)
    p(65, "I2", "x-unshare", id=playlist, user=c.other)
    p(56, "I2", "x-after-unshare", id=playlist, actor=other)
    p(63, "I2", "x-after-unshare", id=playlist)
    p(58, "I2", "x-after-unshare", id=playlist)


def empty_library(c, folder, name="Shorts"):
    if c.bosh:
        c.setup("POST", "/api/v1/libraries", {"name": name, "kind": "movies", "locations": [{"root": folder}]})
    else:
        wait("initial scan", lambda: scan_idle(c))
        query = urlencode({"name": name, "collectionType": "movies", "paths": folder})
        c.setup("POST", "/Library/VirtualFolders?" + query, {"LibraryOptions": {"EnableRealtimeMonitor": False}})

    def added():
        views = c.setup("GET", "/UserViews")["Items"]
        return next((v["Id"] for v in views if v["Name"] == name), None)

    return wait("empty library", added)


def collection_libraries(p, owner):
    # Keep this server's empty libraries and extra collections out of the main fixture.
    with TemporaryDirectory() as tmp, server(Path(tmp).resolve() / "data", owner.bosh) as c:
        c.login()

        def add(name):
            folder = Path(tmp).resolve() / name
            folder.mkdir()
            return empty_library(c, str(folder), name)

        p(51, "I2", "x-none", "name=None", actor=c)
        movies = add("Movies")
        one = p(51, "I2", "x-one", "name=One", actor=c)["Id"]
        p(26, "I2", "x-one", "ParentId=" + one, actor=c)
        p(51, "I2", "x-bad-ids", "name=Bad&ids=invalid", actor=c)
        p(51, "I2", "x-blank-ids", "name=Blank&ids=", actor=c)
        p(51, "I2", "x-blank-parent", "name=BlankParent&parentId=", actor=c)
        p(51, "I2", "x-missing-parent", "name=Missing&parentId=" + MISSING, actor=c)
        other = member(c)
        p(51, "I2", "x-member-empty", "name=Member", actor=other)
        restrict(c, other)
        p(51, "I2", "x-hidden-empty", "name=Hidden", actor=other)
        if c.bosh and owned(c, movies) != {one}:
            raise FixtureError("unexpected collections with one library")
        parent = add("Shorts")
        p(51, "I2", "x-several", "name=Several", actor=c)
        p(51, "I2", "x-invalid-parent", "name=Invalid&parentId=" + MISSING, actor=c)
        made = p(51, "I2", "x-parent", "name=Explicit&parentId=" + parent, actor=c)["Id"]
        p(26, "I2", "x-explicit", "ParentId=" + made, actor=c)
        if c.bosh and (owned(c, movies) != {one} or owned(c, parent) != {made}):
            raise FixtureError("unexpected collections after explicit parent")
