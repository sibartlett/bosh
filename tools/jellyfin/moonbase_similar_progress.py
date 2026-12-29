"""Moonfin's similar titles and download polling. Only use the disposable comparison servers."""

import os
from contextlib import closing
from http.client import HTTPConnection
from urllib.parse import parse_qs, urlencode, urlsplit
from uuid import UUID, uuid4

from clients import report
from item_queries import check
from servers import LOCAL, MISSING, run, wait

MINE = "/Moonfin/Transcodes/Mine"


def longer_encode(root):
    # At one frame per second the plugin can finish before the first poll.
    alpha = root / "Movies" / "Audit Alpha (2025).mp4"
    output = root / "more-frames.mp4"
    run("ffmpeg", "-nostdin", "-i", alpha, "-vf", "fps=24,scale=640:480", "-preset", "ultrafast",
        "-c:a", "copy", output)
    output.replace(alpha)
    os.utime(alpha, (1700000600,) * 2)


def check_similar(page, beta):
    check(page["TotalRecordCount"] == 1 and [item["Id"] for item in page["Items"]] == [beta], "similar")


def check_progress(owner, peer, play):
    def running():
        jobs = owner.setup("GET", MINE)
        return next((j for j in jobs if j["PlaySessionId"] == play and j.get("CompletionPercentage")), None)

    job = wait("matching progressive job", running)
    check(job.keys() == {"PlaySessionId", "CompletionPercentage", "PositionTicks", "RuntimeTicks", "StartTime"},
          "progress fields")
    check(0 < job["CompletionPercentage"] < 100 and job["StartTime"]
          and 0 < job["PositionTicks"] < job["RuntimeTicks"] == 6_000_000_000, "encode clock")
    check(peer.setup("GET", MINE) == [], "other device")


def direct(owner, peer, other, folder):
    report("Direct similar and conversion checks")
    path = f"/Moonfin/Items/{owner.alpha}/Similar"
    check(owner.request("GET", f"/Moonfin/Items/{MISSING}/Similar").status == 404, "missing source")
    for limit in (0, -1, 1, 200):
        check_similar(peer.setup("GET", f"{path}?limit={limit}&userId={peer.user}"), owner.beta)
    check(peer.request("GET", path + "?limit=bad").status == 400, "bad limit")
    empty = {"Items": [], "TotalRecordCount": 0}
    check(peer.setup("GET", path + "?excludeItemIds=" + owner.beta) == empty, "excluded result")
    restricted = other.request("GET", path + "?limit=1")
    if owner.bosh:
        check(restricted.status == 404, "hidden source")
        check(owner.request("GET", path + "?userId=" + other.user).status == 404, "wrong user")
    else:
        check(restricted.status == 200 and restricted.data == empty, "restricted similar")
    for client in (owner, peer, other):
        check(client.setup("GET", MINE) == [], "idle conversions")

    # Direct protocol replay of the native request. Web never starts this poll.
    play = str(uuid4())
    query = urlencode({
        "Static": "false", "MediaSourceId": owner.source, "DeviceId": owner.device, "PlaySessionId": play,
        "container": "mp4", "videoCodec": "h264", "audioCodec": "aac", "maxWidth": 480,
        "videoBitRate": 100000, "audioBitRate": 64000,
    })
    with closing(HTTPConnection(LOCAL, owner.port, timeout=60)) as conn:
        conn.request("GET", f"/Videos/{owner.alpha}/stream?{query}", headers={"Authorization": owner.authorization()})
        if not owner.bosh:
            # Poll before waiting for response headers. The server buffers the first part of the encode.
            check_progress(owner, peer, play)
        with conn.getresponse() as response:
            check(response.status == 200, "stream status")
            if owner.bosh:
                check(owner.setup("GET", MINE) == [], "original stream has no progressive job")
            data = response.read()
            original = (folder / "Audit Alpha (2025).mp4").read_bytes()
            check(data == original if owner.bosh else data and data != original, "original on Bosh, converted on plugin")
    wait("finished job", lambda: owner.setup("GET", MINE) == [])
    if owner.bosh:
        browser_conversion(owner, peer, other)
    else:
        report("Plugin progressive job matched, progress and clock present")


def browser_conversion(owner, peer, other):
    device = str(uuid4())
    owner.setup("PUT", "/api/v1/devices/" + device, {"name": "Test", "keeps_downloads": True})
    path = "/api/v1/conversions"
    alpha, beta = str(UUID(owner.alpha)), str(UUID(owner.beta))
    ask = {"works": [alpha, beta], "device": device, "from": device, "size": "360p"}
    jobs = {row["work"]: row["id"] for row in owner.setup("POST", path, ask)["downloads"]}
    job = jobs[alpha]

    def states():
        return {row["id"]: row["state"] for row in owner.setup("GET", path)["downloads"]}

    owner.setup("DELETE", path + "/" + jobs[beta] + "?coming=true")
    check(jobs[beta] not in states() and owner.setup("GET", MINE) == [], "canceled download")
    wait("browser conversion", lambda: states()[job] == "converting")
    for client in (owner, peer, other):
        check(client.setup("GET", MINE) == [], "browser conversion isolation")
    check(peer.setup("GET", f"{MINE}?DeviceId={device}&PlaySessionId={job}") == [], "claimed job")
    wait("browser conversion ready", lambda: states()[job] == "ready")
    check(owner.setup("GET", MINE) == [], "completed conversion")
    owner.setup("PUT", f"/api/v1/devices/{device}/downloads/{job}", {"state": "failed"})
    check(states()[job] == "failed" and owner.setup("GET", MINE) == [], "failed collection")
    owner.setup("DELETE", path + "/" + job)
    report("Bosh original served, browser conversion stayed private")


async def controlled_similar(page, owner, user):
    await page.locator("flt-semantics-placeholder").evaluate("e => e.click()")
    async with page.expect_response(f"**/Moonfin/Items/{owner.alpha}/Similar?*") as pending:
        await page.get_by_role("button", name="Audit Alpha").first.click()
    response = await pending.value
    query = parse_qs(urlsplit(response.url).query)
    auth = response.request.headers.get("authorization", "")
    check(auth.startswith("MediaBrowser ") and "Token=" in auth, "controlled authentication")
    check(response.ok and query.get("userId") == [user] and query.get("limit") == ["20"], "controlled query")
    check_similar(await response.json(), owner.beta)
    await page.get_by_role("button", name="Play", exact=True).first.wait_for()
    await page.get_by_role("button", name="More Like This", exact=True).first.click(force=True)
    await page.get_by_role("button", name="Audit Beta").first.wait_for()
    report("Controlled Bosh Web showed Beta under More Like This")


async def fallback(page, origin, owner):
    """Force a miss, then an error. Observe the release gathering local candidates."""
    def candidates(response):
        url = urlsplit(response.url)
        params = {k.lower(): v for k, v in parse_qs(url.query).items()}
        return url.path.lower() == "/items" and params.get("sortby") == ["ProductionYear,SortName"]

    path = f"{origin}/Moonfin/Items/{owner.alpha}/Similar?*"
    for status in (200, 404):
        async def substitute(route):
            await route.fulfill(status=status, json={"Items": [], "TotalRecordCount": 0} if status == 200 else {})

        # Also intercept retries. A subsequent real result would make the
        # local fallback indistinguishable from a successful second read.
        await page.route(path, substitute)
        await page.reload(wait_until="commit")
        await page.locator("flt-semantics-placeholder").evaluate("e => e.click()")
        async with page.expect_response(path) as miss, page.expect_response(candidates) as listing:
            await page.get_by_role("button", name="Audit Alpha").first.click()
        response = await miss.value
        check(response.status == status and not (await response.json()).get("Items"), "controlled miss")
        items = (await (await listing.value).json())["Items"]
        check(any(item["Id"] == owner.beta for item in items), "local candidate")
        await page.get_by_role("button", name="More Like This", exact=True).first.click(force=True)
        await page.get_by_role("button", name="Audit Beta").first.wait_for()
        await page.unroute(path, substitute)
        report("Controlled local fallback", status)
