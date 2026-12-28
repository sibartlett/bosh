"""Playback reports and explicit history writes on an isolated movie and two episodes."""

import time
from pathlib import Path
from tempfile import TemporaryDirectory

from item_queries import check, make_show, scan_episodes
from probe import ROUTES, pick, played_date
from servers import library, movies, server

POSITIONS_MS = (29999, 30000, 30001, 45000, 59999, 60000, 60001, 120000, 539999, 540000, 540001, 545000)


def state(data):
    fields = pick(data, "Played PlayCount PlaybackPositionTicks")
    if "LastPlayedDate" in data:
        fields["LastPlayedDate"] = played_date(data["LastPlayedDate"], generated=True)
    return fields


def record(p, n, label, status, **fields):
    key = f"b{n}.x-{label}"
    if key in p.results:
        raise ValueError("duplicate history case")
    reason = "D1" if n in (79, 80, 81, 82) else "U1"
    p.results[key] = (p.area, " ".join(ROUTES[n]), reason, {"status": status, **fields})


def data(c, method, path, body=None):
    response = c.request(method, path, body)
    check(response.status == 200, f"history {method} HTTP {response.status}")
    return response.data


def direct(c, item):
    return state(data(c, "GET", f"/UserItems/{item}/UserData"))


def resume(c, item):
    return any(row["Id"] == item for row in data(c, "GET", "/UserItems/Resume")["Items"])


def snapshot(p, c, ids, label):
    p.current = label
    for name, item in ids.items():
        record(p, 17, f"{label}-{name}", 200, **direct(c, item))
    names = {item: name for name, item in ids.items()}
    for n, path in (
        (26, "/Items?Recursive=true&IncludeItemTypes=Episode"),
        (135, "/Shows/" + ids["series"] + "/Episodes"),
        (131, "/Shows/NextUp"),
        (31, "/UserItems/Resume"),
    ):
        rows = data(c, "GET", path)["Items"]
        items = [{"item": names[row["Id"]], **state(row["UserData"])} for row in rows]
        if n == 31:
            # Season and series have the same last play date. Compare membership.
            items.sort(key=lambda row: row["item"])
        record(p, n, label, 200, items=items)


def write(p, c, item, label, n, body=None, query=""):
    p.current = label
    method, path = ROUTES[n]
    result = data(c, method, path.format(id=item) + query, body)
    record(p, n, label, 200, answer=state(result), read=direct(c, item), resume=resume(c, item))


DATE = "?datePlayed=20240203101112"


def series_marks(p, c, ids):
    for label, name, n, body, query in (
        ("import", "series", 16, {"Played": True, "PlayCount": 7}, ""),
        ("first", "one", 165, None, ""),
        ("series", "series", 165, None, DATE),
        ("series-retry", "series", 165, None, DATE),
        ("season", "season", 165, None, DATE),
        ("season-retry", "season", 165, None, DATE),
        ("series-clear", "series", 166, None, ""),
    ):
        write(p, c, ids[name], label, n, body, query)
        snapshot(p, c, ids, label)


def patches(p, c, ids):
    for name, item in ids.items():
        for label, n, body, query in (
            ("reset", 166, None, ""),
            ("count", 16, {"PlayCount": 7}, ""),
            ("date", 16, {"LastPlayedDate": "2020-05-06T01:02:03.1234567Z"}, ""),
            ("short", 16, {"PlaybackPositionTicks": 450000001}, ""),
            ("played", 16, {"Played": True}, ""),
            ("near-end", 16, {"PlaybackPositionTicks": 545000002}, ""),
            ("undated", 165, None, ""),
            ("undated-retry", 165, None, ""),
            ("dated", 165, None, DATE),
            ("dated-retry", 165, None, DATE),
            ("delete", 166, None, ""),
            ("delete-retry", 166, None, ""),
        ):
            write(p, c, item, f"{name}-{label}", n, body, query)


def report(p, c, item, play, n, label, ms):
    p.current = label
    method, path = ROUTES[n]
    body = {"ItemId": item, "PositionTicks": ms * 10000}
    if n == 82:
        body = None
        if play:
            path += "?PlaySessionId=" + play
    elif play:
        body["PlaySessionId"] = play
    response = c.request(method, path, body)
    record(p, n, label, response.status, read=direct(c, item), resume=resume(c, item))


def new_play(c, item):
    info = c.setup("POST", f"/Items/{item}/PlaybackInfo?UserId={c.user}", {})
    check(info.get("PlaySessionId"), "missing play session")
    return info["PlaySessionId"]


def thresholds(p, c, movie):
    # No PlaybackInfo under this sign-in until every sessionless case has run.
    for named in (False, True):
        for ms in POSITIONS_MS:
            label = ("named-" if named else "bare-") + str(ms)
            data(c, "DELETE", "/UserPlayedItems/" + movie)
            play = new_play(c, movie) if named else None
            report(p, c, movie, play, 79, label, 0)
            # Live sessions coalesce playing reports within one second.
            if named:
                time.sleep(1.05)
            report(p, c, movie, play, 80, label, ms)
            report(p, c, movie, play, 82, label, ms)
            report(p, c, movie, play, 81, label, ms)
            report(p, c, movie, play, 81, label + "-retry", ms)
            report(p, c, movie, play, 80, label + "-late", 120000)
            report(p, c, movie, play, 81, label + "-late", ms)

        label = "named-retry" if named else "bare-retry"
        data(c, "DELETE", "/UserPlayedItems/" + movie)
        play = new_play(c, movie) if named else None
        for attempt in ("first", "again"):
            report(p, c, movie, play, 79, f"{label}-{attempt}", 0)
        if named:
            time.sleep(1.05)
        for attempt in ("first", "again"):
            report(p, c, movie, play, 80, f"{label}-{attempt}", 120000)
        report(p, c, movie, play, 81, label, 545000)


def rapid_seek(p, c, movie):
    data(c, "DELETE", "/UserPlayedItems/" + movie)
    play = new_play(c, movie)
    start = time.monotonic()
    report(p, c, movie, play, 79, "rapid", 0)
    report(p, c, movie, play, 80, "within-second", 120000)
    check(time.monotonic() - start < 1, "missed first second")
    time.sleep(1.05)
    report(p, c, movie, play, 80, "after-second", 180000)
    report(p, c, movie, play, 81, "rapid", 180000)


def rewatch(p, c, ids):
    item = ids["one"]
    for name in ("one", "two"):
        write(p, c, ids[name], "seen-" + name, 165, query=DATE)
    for label, ms in (("rewatch", 120000), ("finish", 545000)):
        play = new_play(c, item)
        report(p, c, item, play, 79, label, 0)
        report(p, c, item, play, 81, label, ms)
        report(p, c, item, play, 81, label + "-retry", ms)
        snapshot(p, c, ids, label)
    names = {item: name for name, item in ids.items()}
    for flag in ("true", "false"):
        rows = data(c, "GET", "/Shows/NextUp?EnableRewatching=" + flag)["Items"]
        record(p, 131, f"finish-{flag}", 200, items=[names[row["Id"]] for row in rows])


def watch_history(p, owner):
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        films = root / "Movies"
        movies(films)
        make_show(root, films)
        folder = root / "server"
        with server(folder, owner.bosh) as c:
            c.login()
            library(c, films)
            one, two = sorted(scan_episodes(c, root / "Shows"), key=lambda row: row["IndexNumber"])
            check([one["IndexNumber"], two["IndexNumber"]] == [1, 2], "episode numbers")
            ids = {"one": one["Id"], "two": two["Id"], "series": one["SeriesId"], "season": one["SeasonId"]}
            series_marks(p, c, ids)
            imported = {
                "PlayCount": 9,
                "LastPlayedDate": "2021-02-03T04:05:06.1234567Z",
                "PlaybackPositionTicks": 450000001,
            }
            write(p, c, c.alpha, "before-restart", 16, imported)
        p.current = "restart"
        with server(folder, owner.bosh, restart=c) as fresh:
            fresh.login()
            record(p, 17, "restart-movie", 200, read=direct(fresh, c.alpha), resume=resume(fresh, c.alpha))
            data(fresh, "DELETE", "/UserPlayedItems/" + c.alpha)
            snapshot(p, fresh, ids, "restart")
            patches(p, fresh, {"movie": c.alpha, **ids})
            thresholds(p, fresh, c.alpha)
            rapid_seek(p, fresh, c.alpha)
            data(fresh, "DELETE", "/UserPlayedItems/" + c.alpha)
            rewatch(p, fresh, ids)
