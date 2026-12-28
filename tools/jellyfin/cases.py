"""b numbers are stable references to docs/jellyfin-endpoints.md. Additional inputs start with v or x."""

from servers import MISSING, MOVIES, member, packages, restrict, scan_idle, wait


def browse(p, c):
    for n in range(8):
        p(n, "I3" if n >= 6 else "B2")
    for n in range(20, 51):
        p(n, "I1" if n <= 34 else "B5" if n <= 42 else "U1", id=MISSING if n == 29 else c.alpha)
    for n in range(131, 136):
        p(n, "U1", id=MISSING)
    for n in (35, 37, 39, 40, 42):
        p(n, "B5", "x-missing", id=MISSING)
    p(28, "B3", "x-invalid", id="invalid")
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
        p(26, "B2", "x-" + option, MOVIES + "&" + option)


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
    for label, body in writes:
        p(16, "B4", "v-" + label, body=body)
        p(17, "B4", "x-" + label)
    p(166, "B4", "v-reset")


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


def media(p, c):
    p(78, "D2", query=f"deviceId={c.device}&playSessionId={MISSING}")
    p(78, "D2", "x-no-params")
    p(82, "B6")
    p(83, "U1")
    for n in (84, 85):
        p(n, "U1", query="userId=" + c.user, body={} if n == 85 else None)
    p(86, "D3")
    for size in (0, 100, 9999999, 10000001):
        p(86, "D3", ("v-" if size <= 100 else "x-") + str(size), f"size={size}")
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


def system(p, c):
    p(158, "I1", response=c.auth)
    for n in range(138, 147):
        p(n, "B6" if n <= 142 else "I3")
    with packages(c):
        p(147, "I3")
    for n in range(148, 155):
        p(n, "I3" if n < 151 else "I1", id=c.user)
    p(161, "I1", query="userId=" + c.user)
    p(162, "I1", id=c.user)


def settings(p, c):
    query = f"userId={c.user}&client=audit"
    p(156, "I3", query=query, id="audit")
    p(
        157,
        "I3",
        query=query,
        id="audit",
        body={"Id": "audit", "SortBy": "DateCreated", "SortOrder": "Descending", "CustomPrefs": {"audit": "value"}},
    )
    p(156, "I3", "v-saved", query, id="audit")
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


def lists(p, c):
    # The first collection creates a virtual folder and schedules a library scan.
    p(51, "I2", "x-empty", "name=Empty")
    if not c.bosh:
        wait("collections library", lambda: scan_idle(c))
    c.collection = p(51, "I2", query="name=Pair&ids=" + c.alpha)["Id"]
    if c.bosh:
        owned = c.setup("GET", f"/api/v1/libraries/{c.library}/collections")["items"]
        if not any(row["id"].replace("-", "") == c.collection and row["library"] == c.library for row in owned):
            raise ValueError("collection in wrong library")
    else:
        # Let the first queued metadata refresh finish before another write can race it.
        wait("collection metadata", lambda: c.setup("GET", "/Items/" + c.collection).get("ProductionYear"))
    p(52, "I2", id=c.collection, query="ids=" + c.beta)
    p(54, "I2")
    p(54, "I2", "x-added", id=c.beta)
    p(53, "I2", id=c.collection, query="ids=" + c.beta)
    p(54, "I2", "x-removed", id=c.beta)
    private = {"Name": "Private", "UserId": c.user, "Ids": [c.alpha], "IsPublic": False}
    c.playlist = p(55, "I2", body=private)["Id"]
    p(55, "I2", "x-public", body=private | {"Name": "Public", "IsPublic": True})
    p(56, "I2", id=c.playlist)
    p(57, "I2", id=c.playlist, body={"Name": "Renamed", "Ids": [c.alpha]})
    p(28, "I2", "x-renamed", id=c.playlist)
    p(59, "I2", id=c.playlist, query=f"ids={c.beta}&userId={c.user}")
    entries = p(58, "I2", id=c.playlist)["Items"]
    first = entries[0]["PlaylistItemId"]
    p(61, "I2", id=c.playlist, entry=first, index=1)
    p(58, "I2", "x-moved", id=c.playlist)
    p(60, "I2", id=c.playlist, query="entryIds=" + first)
    p(56, "I2", "v-edited", id=c.playlist)
    p(58, "I2", "x-remaining", id=c.playlist)
    p(62, "I2", id=c.playlist)
    p(63, "I2", id=c.playlist)
    p(64, "I2", id=c.playlist, user=MISSING, body={"CanEdit": True})
    p(65, "I2", id=c.playlist, user=MISSING)


def access(p, c):
    other = member(c)
    c.other = other.user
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
    p(56, "I2", "x-member", id=c.playlist, actor=other)
    p(59, "I2", "x-member", "ids=" + c.alpha, id=c.playlist, actor=other)
    p(56, "I2", "x-owner", id=c.playlist)
    p(64, "I2", "x-share", id=c.playlist, user=c.other, body={"CanEdit": True})
    p(63, "I2", "x-share", id=c.playlist, user=c.other)
    p(58, "I2", "x-after-share", id=c.playlist, actor=other)
    p(65, "I2", "x-unshare", id=c.playlist, user=c.other)
    p(51, "I2", "x-member", "name=Member&ids=" + c.alpha, actor=other)
    p(52, "I2", "x-member", "ids=" + c.beta, id=c.collection, actor=other)
    p(54, "I2", "x-after-member", id=c.beta)
    p(53, "I2", "x-member", "ids=" + c.alpha, id=c.collection, actor=other)
    p(54, "I2", "x-owned")
    restrict(c, other)
    p(26, "I1", "x-hidden", MOVIES, actor=other)
    p(28, "I1", "x-hidden", actor=other)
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
        request = c.setup("POST", "/api/v1/quick-connect/lookup", {"code": code})
        c.setup("POST", "/api/v1/quick-connect/approve", {"code": code, "profile": c.profile, "request": request["id"]})
    p(99, "I1", "x-approved", query)


def account(p, c):
    p(158, "I1", "x-fresh", response=c.login())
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
    sorting,
    settings,
    lists,
    access,
    pairing,
    account,
]
