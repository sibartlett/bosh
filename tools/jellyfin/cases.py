"""b numbers are stable references to docs/jellyfin-endpoints.md. Additional inputs start with v or x."""

from pathlib import Path
from tempfile import TemporaryDirectory

from catalog import catalog
from delivery import delivery
from list_cases import (
    collection_contents, collection_libraries, empty_library, navigation, owned, playlist_access, playlist_edits, refresh,
)
from live import configured
from playback_users import playback_users
from servers import LOCAL, MISSING, MOVIES, member, packages, restrict, scan_idle, server, wait
from session_events import session_events
from watch_history import watch_history


def browse(p, c):
    for n in range(8):
        p(n, "I3" if n >= 6 else "B2")
    for n in range(20, 51):
        p(n, "I1" if n <= 34 else "B5" if n <= 42 else "U1", id=MISSING if n == 29 else c.alpha)
    p(42, "B5", "x-library", id=c.view)
    for n in range(131, 136):
        p(n, "U1", id=MISSING)
    for n in (28, 30, *range(35, 43)):
        p(n, "B5", "x-missing", id=MISSING)
        p(n, "B3", "x-invalid", id="invalid")
    p(2, "B3", "x-invalid", id="invalid")
    for n in (26, 27, 33, 34):
        p(n, "B3", "x-blank", "limit=")
        p(n, "B3", "x-played", MOVIES + "&IsPlayed=false&Unknown=bad")
        p(n, "B3", "x-both", MOVIES + "&IsPlayed=maybe&LiMiT=2147483648")
    for n in (26, 27):
        for option in (
            "EnableUserData=false",
            "EnableTotalRecordCount=false&Limit=1",
            "Fields=Path",
            "IsPlayed=maybe",
            "SortBy=Nonexistent",
            "Years=2025",
            "MinCommunityRating=9",
            "StartIndex=-1",
            "HasSubtitles=true",
            "IsFavorite=true",
            "VideoTypes=Dvd",
            "SearchTerm=Alpha",
            "NameStartsWith=B",
            "IsHD=true",
        ):
            reason = "I1" if option == "Fields=Path" else "B3" if option == "IsPlayed=maybe" else "B2"
            p(n, reason, "v-" + option, MOVIES + "&" + option)
    for option in (
        "EnableImages=false",
        "MinWidth=192",
        "MinHeight=128",
        "LocationTypes=FileSystem",
        "MinWidth=9999",
        "MinHeight=9999",
        "HasOverview=true",
        "HasTmdbId=true",
        "HasImdbId=true",
        "HasOfficialRating=true",
        "LocationTypes=Virtual",
        "Person=Unknown",
        "IsLocked=true",
    ):
        for n in (26, 27):
            p(n, "B2", "x-" + option, MOVIES + "&" + option)
    for n in (0, 1):
        p(n, "B2", "x-library", "ParentId=" + c.view)
        p(n, "B2", "x-movies", "IncludeItemTypes=Movie")
        p(n, "B2", "x-no-series", f"ParentId={c.view}&IncludeItemTypes=Series")
    for n in (26, 27):
        for start in (-1, 0, 1, 9):
            p(n, "B2", f"x-offset-{start}", MOVIES + f"&Limit=1&StartIndex={start}")
        p(n, "B2", "x-und", MOVIES + f"&ParentId={c.view}&AudioLanguages=und")
        p(n, "B2", "x-past", MOVIES + "&EnableTotalRecordCount=false&Limit=1&StartIndex=2")
        p(n, "B2", "x-root", "EnableTotalRecordCount=false&Limit=1&StartIndex=1")
    for n in (6, 7, 26, 27):
        prefix = MOVIES + "&" if n in (26, 27) else ""
        p(n, "B3", "x-overflow", prefix + "StartIndex=2147483648")


def query_variants(p, c):
    for n in (2, 3, 4, 5, 6, 7, 26, 27, 31, 32, 33, 34, 68, 70, 113, 131, 132, 28, 30, 20, 133, 102, 108, 119):
        for label, query in (
            ("zero", "limit=0"),
            ("bad", "limit=bad"),
            ("unknown", "userId=" + MISSING),
            ("page", "limit=1&startIndex=1"),
        ):
            p(n, "I1" if label == "unknown" else "B3", "v-" + label, query)


def history(p, c):
    for n in range(8, 16):
        p(n, "B4", query="likes=true" if n in (12, 14) else "")
        p(17, "B4", f"x-after-{n}")
    data = {
        "Played": True,
        "PlayCount": 3,
        "PlaybackPositionTicks": 1500000000,
        "LastPlayedDate": "2024-05-01T00:00:00.1234567Z",
        "Rating": 6.5,
    }
    p(16, "B4", body=data)
    p(17, "B4")
    # Make discarding the second write observable even when both bodies are identical.
    p(166, "B4", "x-between")
    p(17, "B4", "x-between")
    p(18, "B4", body=data)
    p(19, "B4")
    for n in (165, 167, 166, 168):
        p(n, "B4", query="datePlayed=2025-02-03T10:11:12Z" if n in (165, 167) else "")
        p(17, "B4", f"x-after-{n}")
    writes = [
        ("position", {"Played": True, "PlaybackPositionTicks": 1234567}),
        ("unplayed", {"Played": False}),
        ("zero", {"Rating": 0}),
        ("before-epoch", {"LastPlayedDate": "1969-12-31T23:59:59.9999999Z"}),
        ("string", {"Played": "true"}),
        ("compact", {"LastPlayedDate": "20240506123456"}),
        ("negative-count", {"PlayCount": -1}),
        ("negative-position", {"PlaybackPositionTicks": -1}),
        ("null", {"LastPlayedDate": None}),
        ("bad-rating", {"IsFavorite": True, "Rating": 11}),
    ]
    for write, read, mark, reset in ((16, 17, 165, 166), (18, 19, 167, 168)):
        p(mark, "B4", "x-compact", "datePlayed=20240506123456")
        p(read, "B4", "x-mark")
        p(reset, "B4", "x-clear")
        for label, body in [
            ("maximum", {"Rating": 10, "PlayCount": "4", "PlaybackPositionTicks": "9"}),
            ("zeroes", {"PlayCount": 0, "PlaybackPositionTicks": 0}),
            *writes,
            ("low-rating", {"Played": True, "Rating": -1}),
            ("favorite", {"IsFavorite": "false", "PlayCount": 17}),
            ("likes", {"Likes": "true", "PlayCount": 17}),
            ("bad-date", {"LastPlayedDate": "20240506123456", "PlayCount": 17}),
            ("duplicate", {"Played": True, "played": "false", "PlayCount": 17}),
            ("bad-count", {"PlayCount": 2147483648, "IsFavorite": True}),
            ("cancelled", {"PlayCount": 6, "playCount": None, "Rating": 11, "rating": None, "Key": True, "ItemId": 4}),
            ("key", {"PlayCount": 6, "Key": {}}),
            ("item-id", {"PlayCount": 6, "ItemId": []}),
            ("nulls", {"Played": None, "IsFavorite": None, "Rating": None, "PlaybackPositionTicks": None}),
        ]:
            prefix = "v-" if write == 16 and (label, body) in writes else "x-"
            p(write, "B4", prefix + label, body=body)
            p(read, "B4", "x-" + label)
        p(reset, "B4", "v-reset" if reset == 166 else "x-reset")
        p(write, "B3", "x-invalid", id="invalid", body={"PlayCount": 9})
        p(read, "B3", "x-invalid", id="invalid")
        p(read, "B4", "x-after-invalid")


def sorting(p, c):
    for name, count, year in (("alpha", 4, 2025), ("beta", 2, 2024)):
        movie = getattr(c, name)
        p(166, "B1", "x-clear-" + name, id=movie)
        p(16, "B1", "x-date-" + name, id=movie, body={"PlayCount": count, "LastPlayedDate": f"{year}-01-01T00:00:00Z"})
    for key in ("DatePlayed", "PlayCount"):
        for order in ("Ascending", "Descending"):
            q = f"{MOVIES}&SortBy={key}&SortOrder={order}"
            p(26, "B1", f"x-{key}-{order}", q)
            p(26, "B1", f"x-{key}-{order}-first", q + "&Limit=1")
            p(27, "B1", f"x-{key}-{order}-next", q + "&Limit=1&StartIndex=1&EnableUserData=false")
    for label, writes in (
        ("large", (("alpha", 1000002, 2023), ("beta", 1000001, 2024))),
        ("tie", (("alpha", 2, 2024), ("beta", 2, 2024))),
    ):
        for name, count, year in writes:
            body = {"PlayCount": count, "LastPlayedDate": f"{year}-01-01T00:00:00Z"}
            p(16, "B1", f"x-{label}-{name}", id=getattr(c, name), body=body)
        for key in ("PlayCount", "DatePlayed"):
            for order in ("Ascending", "Descending"):
                p(26, "B1", f"x-{label}-{key}-{order}", f"{MOVIES}&SortBy={key}&SortOrder={order}&Limit=1")
    # Keep the following playback cases independent of these extra writes.
    p(16, "B1", "x-restore", body={"PlayCount": 4, "LastPlayedDate": "2025-01-01T00:00:00Z"})


def live(p, c):
    for n in (*range(66, 78), *range(102, 119)):
        body = {71: {}, 74: {"OpenToken": MISSING}, 103: {}, 106: {}, 109: {}, 111: {}}.get(n)
        p(
            n,
            "B7" if n in (104, 105, 110) else "U1",
            id=MISSING,
            query="liveStreamId=" + MISSING if n == 75 else "",
            body=body,
        )

    for label, program in (("blank", ""), ("unknown", MISSING), ("invalid", "bad"), ("nil", "0" * 32)):
        p(104, "B7", "x-" + label, "ProgramId=" + program)
    for n in (105, 110):
        p(n, "B7", "x-invalid", id="bad")
    for n in (103, 109):
        p(n, "U1", "x-nil", body={"ProgramId": "0" * 32})
    configured(p, c.bosh)


def bitrate(p):
    p(86, "D3")
    for size in (0, 100, 9999999, 10000000, 10000001):
        p(86, "D3", ("v-" if size in (0, 100) else "x-") + str(size), f"size={size}")
    for label, value in (
        ("blank", ""), ("negative", "-1"), ("text", "bad"), ("fraction", "1.5"),
        ("range", "100000001"), ("overflow", "2147483648"), ("first", "1&size=0"),
    ):
        p(86, "D3", "x-" + label, "size=" + value)


def media(p, c):
    # Keep the primary PlaybackInfo and its later play reports close together.
    delivery(p, c.bosh)

    p(78, "D2", query=f"deviceId={c.device}&playSessionId={MISSING}")
    p(78, "D2", "x-no-params")
    p(82, "B6")
    p(83, "U1")
    for n in (84, 85):
        p(n, "U1", query="userId=" + c.user, body={} if n == 85 else None)
    bitrate(p)
    p(87, "U1", file="0.ts")
    for n in (88, 89, 94, 95):
        p(n, "I3" if n == 95 else "U1", query="static=true", file="stream.mp4", headers={"Range": "bytes=0-15"})
    for n in (90, 91, 92, 93):
        p(n, "I3" if n % 2 else "U1", file="Stream.srt", index=99)
    p(137, "U1", file="tiles.m3u8")


def playback(p, c):
    for seconds in (None, 45, 120, 540, 545):
        if seconds:
            # Each threshold starts without the previous token's PlaybackInfo or counted viewing.
            c.device = f"threshold-{seconds}"
            p(158, "D1", f"x-login-{seconds}", response=c.login())
            p(166, "D1", f"x-reset-{seconds}")
        for n in (79, 80, 81):
            ticks = (0 if seconds and n == 79 else seconds or 120) * 10000000
            p(n, "D1", f"x-{seconds}" if seconds else "", body={"ItemId": c.alpha, "PositionTicks": ticks})
            p(17, "D1", "v-playback" if not seconds and n == 81 else f"x-{seconds or 'primary'}-{n}")


def sessions(p, c):
    p(119, "U1")
    p(120, "D2", query="SupportsMediaControl=true")
    p(119, "D2", "x-query")
    p(121, "D2", body={"SupportsMediaControl": True})
    p(119, "D2", "x-full")
    p(136, "U1")
    for n in range(122, 131):
        p(
            n,
            "D2",
            id=MISSING,
            command={123: "Pause", 125: "DisplayHome"}.get(n, "Unknown"),
            query={122: "playCommand=PlayNow&itemIds=" + c.alpha, 127: "itemId=" + c.alpha}.get(n, ""),
            body={124: {"Name": "DisplayHome"}, 126: {"Text": "Test"}}.get(n),
        )

    session_events(p, c.bosh)


def system(p, c):
    p(158, "I1", response=c.auth)
    for n in range(138, 147):
        p(n, "B6" if n <= 142 else "I3")
    for n in (140, 141):
        for label, accept in (
            ("any", "*/*"), ("json", "application/json"), ("plain", "text/plain"),
            ("xml", "application/xml"), ("weighted", "text/plain, application/json;q=0.2"),
        ):
            p(n, "B6", "x-" + label, headers={"Accept": accept})
    p(142, "B6", "x-untrusted", headers={"X-Forwarded-For": "203.0.113.9"})
    with TemporaryDirectory() as tmp, server(Path(tmp).resolve() / "proxy", c.bosh, proxy=True) as proxy:
        proxy.login()
        p(142, "B6", "x-no-client", actor=proxy)
        for label, ip in (
            ("same", LOCAL), ("loopback", "127.0.0.2"), ("lan", "192.168.1.5"),
            ("remote", "203.0.113.9"), ("chain", f"{LOCAL}, 203.0.113.9"),
        ):
            p(142, "B6", "x-" + label, actor=proxy, headers={"X-Forwarded-For": ip})
    with packages(c):
        p(147, "I3")
    for n in range(148, 155):
        p(n, "I3" if n < 151 else "I1", id=c.user)
    p(161, "I1", query="userId=" + c.user)
    p(162, "I1", id=c.user)
    p(169, "I3")
    p(170, "I3", id=MISSING)
    # No player socket. Rejected commands must never create a group.
    for n in range(171, 183):
        p(n, "I3", body={"GroupId": MISSING, "PlaylistItemId": MISSING, "PositionTicks": 0,
                         "When": "2026-01-01T00:00:00Z", "IsPlaying": False, "Ping": 20, "IgnoreWait": True})
    p(148, "I3", "x-after-denial")


def display_preferences(p, c):
    # Change one dimension at a time.
    cases = [
        (c, f"userId={c.user}&client=audit", "audit", "value"),
        (c, f"userId={c.user}&client=emby", "audit", "client"),
        (c, f"userId={c.user}&client=emby", "usersettings", "home"),
        (c.member, f"userId={c.other}&client=emby", "usersettings", "member"),
    ]
    for actor, query, key, value in cases:
        label = "" if value == "value" else f"x-{value}"
        p(156, "I3", label, query, actor=actor, id=key)
        body = {"Id": key, "SortBy": "DateCreated", "SortOrder": "Descending", "CustomPrefs": {"audit": value}}
        if key == "usersettings":
            body["CustomPrefs"]["homesection0"] = "resume"
        p(157, "I3", label, query, actor=actor, id=key, body=body)
        p(156, "I3", label + "-saved" if label else "v-saved", query, actor=actor, id=key)
    # Later writes must leave each earlier combination alone.
    for actor, query, key, value in cases[:-1]:
        p(156, "I3", f"x-check-{value}", query, actor=actor, id=key)

    query = f"userId={c.user}&client=emby"
    p(157, "I3", "x-replace", query, id="usersettings", body={
        "SortBy": "SortName", "SortOrder": "Descending", "CustomPrefs": {"audit": "client"},
    })
    p(156, "I3", "x-replaced", query, id="usersettings")
    for label, fields in (
        ("order", {"SortOrder": "invalid"}),
        ("nested", {"CustomPrefs": {"audit": {}}}),
        ("large", {"CustomPrefs": {"audit": "x" * 4097}}),
    ):
        p(157, "I3", f"x-{label}", query, id="audit", body={"SortBy": "SortName", **fields})
        p(156, "I3", f"x-after-{label}", query, id="audit")
    p(156, "I1", "x-other-profile", query, id="usersettings", actor=c.member)
    body = {"CustomPrefs": {"audit": "member"}}
    p(157, "I1", "x-other-profile", query, id="usersettings", actor=c.member, body=body)
    p(156, "I1", "x-own-profile", query, id="usersettings")


def settings(p, c):
    c.member = member(c)
    c.other = c.member.user
    display_preferences(p, c)
    config = c.setup("GET", "/Users/Me")["Configuration"]
    p(163, "I3", body=config | {"EnableNextEpisodeAutoPlay": False})
    config = p(152, "I3", "x-current")["Configuration"]
    p(163, "I3", "x-reset", body=config | {"EnableNextEpisodeAutoPlay": True})
    p(152, "I3", "x-reset")
    p(164, "I3", id=c.user, body=config | {"EnableNextEpisodeAutoPlay": False})
    config = p(152, "I3", "v-legacy")["Configuration"]

    config.update(PlayDefaultAudioTrack=True, MyMediaExcludes=[c.view])
    p(163, "I3", "x-ignored", body=config)
    p(152, "I3", "x-ignored")


def configuration(p, c, config):
    # Every POST changes just one field in what the previous sign-in returned.
    for n, changes in (
        (163, {
            "EnableNextEpisodeAutoPlay": True,
            "AudioLanguagePreference": "fre",
            "SubtitleLanguagePreference": "ger",
            "SubtitleMode": "Always",
            "OrderedViews": [c.shorts, c.view],
        }),
        (164, {
            "EnableNextEpisodeAutoPlay": False,
            "AudioLanguagePreference": "OriginalLanguage",
            "SubtitleLanguagePreference": "spa",
            "SubtitleMode": "OnlyForced",
            "OrderedViews": [c.view, c.shorts],
        }),
    ):
        for field, value in changes.items():
            label = f"x-{n}-{field}"
            p(n, "I3", label, id=c.user, body=config | {field: value})
            c.device = label
            config = p(158, "I3", label, response=c.login())["User"]["Configuration"]
        c.member.device = f"member-{n}"
        p(158, "I3", f"x-{n}-member", response=c.member.login())
    p(156, "I3", "x-member-login", f"userId={c.other}&client=emby", actor=c.member, id="usersettings")


def lists(p, c):
    # The first collection creates a virtual folder and schedules a library scan.
    c.empty = p(51, "I2", "x-empty", "name=Empty")["Id"]
    if not c.bosh:
        wait("collections library", lambda: scan_idle(c))
    p(26, "I2", "x-empty-created", "ParentId=" + c.empty)
    c.collection = p(51, "I2", query="name=Pair&ids=" + c.alpha)["Id"]
    collection_contents(p, c, "x-initial")
    if not c.bosh:
        # Let the first queued metadata refresh finish before another write can race it.
        wait("collection metadata", lambda: c.setup("GET", "/Items/" + c.collection).get("ProductionYear"))
    p(52, "I2", id=c.collection, query="ids=" + c.beta)
    collection_contents(p, c, "x-added")
    p(54, "I2")
    p(54, "I2", "x-added", id=c.beta)
    p(53, "I2", id=c.collection, query="ids=" + c.beta)
    p(54, "I2", "x-removed", id=c.beta)
    collection_contents(p, c, "x-removed")
    private = {"Name": "Private", "UserId": c.user, "Ids": [c.alpha], "IsPublic": False}
    c.playlist = p(55, "I2", body=private)["Id"]
    public = p(55, "I2", "x-public", body=private | {"Name": "Public", "IsPublic": True})
    if not c.bosh:
        c.public = public["Id"]
        wait("initial playlist metadata", lambda: c.setup("GET", "/Items/" + c.playlist).get("RunTimeTicks"))
    p(56, "I2", id=c.playlist)
    p(57, "I2", id=c.playlist, body={"Name": "Renamed", "Ids": [c.alpha]})
    # Record the first reads before the scan. Never poll for a matching name or order.
    for label in ("x-renamed", "x-refreshed"):
        if label == "x-refreshed":
            refresh(c)
        for n in (28, 58, 56, 63):
            p(n, "I2", label, id=c.playlist)
    p(59, "I2", id=c.playlist, query=f"ids={c.beta}&userId={c.user}")
    entries = p(58, "I2", id=c.playlist)["Items"]
    first = entries[0]["PlaylistItemId"]
    p(61, "I2", id=c.playlist, entry=first, index=1)
    p(58, "I2", "x-moved", id=c.playlist)
    p(60, "I2", id=c.playlist, query="entryIds=" + first)
    p(56, "I2", "v-edited", id=c.playlist)
    p(58, "I2", "x-remaining", id=c.playlist)
    playlist_edits(p, c)
    p(62, "I2", id=c.playlist)
    p(63, "I2", id=c.playlist)
    p(64, "I2", id=c.playlist, user=MISSING, body={"CanEdit": True})
    p(65, "I2", id=c.playlist, user=MISSING)


def access(p, c):
    other = c.member
    p(153, "I1", "x-two")
    p(154, "I1", "x-other", id=c.other)
    for n in (21, 27, 30, 32, 34):
        p(n, "I1", "x-other", user=c.other)
    p(131, "I1", "x-other", "userId=" + c.other)
    p(16, "I1", "x-admin", "userId=" + c.other, body={"PlayCount": 17})
    p(19, "I1", "x-target", user=c.other)
    p(17, "I1", "x-self")
    p(17, "I1", "x-member", actor=other)
    p(152, "I1", "x-member", actor=other)
    p(154, "I1", "x-owner", actor=other, id=c.user)
    p(19, "I1", "x-denied", actor=other, user=c.user)
    p(164, "I1", "x-denied", actor=other, id=c.user, body={"EnableNextEpisodeAutoPlay": True})
    p(152, "I1", "x-owner")
    p(16, "I1", "x-denied", "userId=" + c.user, actor=other, body={"PlayCount": 88})
    p(17, "I1", "x-unchanged")
    p(24, "I1", "x-member", actor=other)
    p(28, "I1", "x-member", actor=other)
    for n, option in ((8, ""), (12, "&likes=true"), (165, "&datePlayed=2025-02-03T10:11:12Z")):
        p(n, "I1", "x-admin", "userId=" + c.other + option)
        p(17, "I1", f"x-other-{n}", actor=other)
        p(n, "I1", "x-denied", "userId=" + c.user + option, actor=other)
        p(17, "I1", f"x-owner-{n}")
    playlist_access(p, c)
    p(51, "I2", "x-member", "name=Member&ids=" + c.alpha, actor=other)
    collection_contents(p, c, "x-denied-create")
    p(52, "I2", "x-member", "ids=" + c.beta, id=c.collection, actor=other)
    p(54, "I2", "x-after-member", id=c.beta)
    collection_contents(p, c, "x-denied-add")
    p(53, "I2", "x-member", "ids=" + c.alpha, id=c.collection, actor=other)
    p(54, "I2", "x-owned")
    collection_contents(p, c, "x-denied-remove")
    p(51, "I2", "x-wrong-parent", f"name=Wrong&parentId={MISSING}&ids={c.beta}")
    if c.bosh and owned(c, c.library) != {c.empty, c.collection}:
        raise ValueError("invalid parent fell back to first work")
    reverse = p(51, "I2", "x-reverse", f"name=Reverse&parentId={c.view}&ids={c.beta},{c.alpha}")["Id"]
    p(26, "I2", "x-reverse", "ParentId=" + reverse)
    if c.bosh and owned(c, c.library) != {c.empty, c.collection, reverse}:
        raise ValueError("explicit collection in wrong library")
    restrict(c, other)
    for n in (20, 22, 25, 26):
        p(n, "I1", "x-hidden-lists", actor=other)
    p(42, "B5", "x-hidden-list", id=c.collection, actor=other)
    p(26, "I1", "x-hidden", MOVIES, actor=other)
    for n in (28, 30, *range(35, 43)):
        p(n, "B5", "x-hidden", actor=other, user=c.other)
    p(94, "I1", "x-hidden", actor=other, headers={"Range": "bytes=0-15"})
    p(16, "I1", "x-hidden", "userId=" + c.other, body={"PlayCount": 99})
    p(28, "I2", "x-hidden-collection", id=c.collection, actor=other)
    p(29, "I1", "x-hidden", actor=other)
    p(29, "I1", "x-visible", id=c.beta)
    p(28, "I1", "x-after-delete", id=c.beta)


def pairing(p, c):
    p(96, "I3")
    pending = p(97, "I1")
    p(98, "I3")
    p(99, "I1", query="secret=" + MISSING)
    p(100, "I1", query="code=" + ("000001" if pending["Code"] == "000000" else "000000"))
    p(101, "I1", body={"Secret": MISSING})
    code = pending["Code"]
    p(100, "I1", "x-valid", "code=" + code)
    query = "secret=" + pending["Secret"]
    p(99, "I1", "x-app", query)
    if c.bosh:
        c.approve_pairing(code, c.profile)
    p(99, "I1", "x-approved", query)


def account(p, c):
    # Quick Connect approval can replace the device's token before the library setup.
    fresh = p(158, "I1", "x-fresh", response=c.login())
    p(156, "I3", "x-login", f"userId={c.user}&client=emby", id="usersettings")
    p(156, "I3", "x-login-original", f"userId={c.user}&client=audit", id="audit")
    with TemporaryDirectory() as folder:
        c.shorts = empty_library(c, folder)
        configuration(p, c, fresh["User"]["Configuration"])
        for n in (159, 160):
            p(n, "I1", id=c.user, body={"CurrentPw": c.password, "NewPw": c.password})
            p(158, "I1", f"x-after-{n}", response=c.login())
    p(155, "I1")
    p(152, "I1", "x-logged-out")


AREAS = [
    system,
    browse,
    live,
    query_variants,
    sessions,
    media,
    history,
    playback,
    watch_history,
    playback_users,
    sorting,
    settings,
    lists,
    navigation,
    access,
    collection_libraries,
    pairing,
    account,
    catalog,
]
