"""Released Moonfin Web observations. Keep raw browser traffic out of reports."""

import asyncio
from urllib.parse import parse_qs, urlsplit
from uuid import UUID

from clients import open_server, pair, report
from item_queries import check
from moonbase_similar_progress import controlled_similar
from servers import Client

# Only fixed labels leave the browser harness. Never print a path supplied by a client.
ROUTES = {
    "Ping", "Seerr/Config", "Seerr/Status", "Themes", "Messages", "Settings/Resolved/desktop",
    "Settings/Profile/desktop", "Settings/Stream", "UserRatings/Mine", "Avatars", "Transcodes/Mine",
    "Notifications/History", "Notifications/Prefs", "Pin", "WatchParty/Config", "WatchParty/Rooms",
    "Games/Libraries", "AnimeMarkers/Items", "PosterBadges/Items", "LiveTv/Recordings/Incomplete",
    "LiveTv/Owners/Lookup", "Defaults", "Settings",
}


def label(path):
    if not path.startswith("/Moonfin/"):
        return None
    route = path.removeprefix("/Moonfin/")
    if route in ROUTES:
        return route
    parts = route.split("/")
    if len(parts) == 3:
        if parts[0] == "Collections" and parts[2] == "Order":
            return "Order"
        if parts[0] == "Items" and parts[2] == "Similar":
            return "Similar"
        if parts[0] == "Avatars" and parts[2] in ("Thumb", "Base64"):
            return parts[2]
    if len(parts) == 2 and parts[0] == "Avatars":
        return "Full"
    return None


def profile_shape(body):
    profile = body["profile"]
    return (
        set(body) == {"profile", "clientId"}
        and body["clientId"] == "moonfin-flutter"
        and {"use24HourClock", "autoplayNextEpisode", "homeSections", "seerrRows"} <= profile.keys()
        and type(profile["use24HourClock"]) is bool
        and type(profile["autoplayNextEpisode"]) is bool
        and not {"tmdbApiKey", "mdblistApiKey", "seerrApiKey"} & profile.keys()
    )


async def observe(owner, origin, mode):
    from playwright.async_api import async_playwright

    async with async_playwright() as pw:
        browser = await pw.chromium.launch(
            channel="chrome",
            args=[
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            ],
        )
        try:
            user, password = await exercise(browser, owner, origin, mode)
            if mode == "bosh":
                await controlled(browser, owner, origin, user, password)
            if mode == "defaults":
                # Restore the initial instead of a photo on the account button.
                await asyncio.to_thread(owner.setup, "DELETE", "/UserImage")
                await asyncio.to_thread(owner.setup, "DELETE", "/Moonfin/Settings")
                await exercise(browser, owner, origin, "minimal")
        finally:
            await browser.close()


async def isolated(browser, origin):
    ctx = await browser.new_context(service_workers="block", locale="en-US", viewport={"width": 1100, "height": 760})
    await ctx.route("**/*", lambda r: r.continue_() if r.request.url.startswith(origin + "/") else r.abort())
    await ctx.route_web_socket(
        "**/*", lambda ws: ws.connect_to_server() if ws.url.startswith("ws" + origin[4:] + "/") else ws.close()
    )
    return ctx


async def exercise(browser, owner, origin, mode):
    ctx = await isolated(browser, origin)
    if mode == "minimal":
        # Two controlled responses on the plugin. All subsequent feature requests are real.
        await ctx.route(origin + "/Moonfin/Ping", lambda r: r.fulfill(json={"pushSupported": False}))
        await ctx.route(origin + "/Moonfin/Settings/Resolved/desktop", lambda r: r.fulfill(json={}))
    page = await ctx.new_page()
    calls = set()
    profiles = []
    query_shapes = []

    def capture(response):
        url = urlsplit(response.url)
        route = label(url.path)
        if route is None:
            return
        req = response.request
        auth = req.headers.get("authorization", "")
        method = req.method if req.method in ("GET", "POST", "DELETE", "HEAD") else "other"
        calls.add((route, method, response.status, auth.startswith("MediaBrowser ") and "Token=" in auth))
        if route == "Ping":
            query_shapes.append(not url.query)
        elif route == "Similar":
            query = parse_qs(url.query)
            query_shapes.append(query.get("limit") == ["20"] and query.get("userId") == [owner.user])
        elif route == "Settings/Profile/desktop" and req.method == "POST":
            profiles.append(profile_shape(req.post_data_json))

    page.on("response", capture)
    sid, user, initial, password = await pair(page, origin, owner)
    report("Paired", mode)

    def button(name):
        return page.get_by_role("button", name=name, exact=True).first

    try:
        if mode in ("bosh", "plain", "disabled"):
            await button("Skip setup").click(timeout=60000)
        movie = page.get_by_role("button", name="Audit Alpha").first
        await movie.wait_for()

        if mode in ("defaults", "minimal"):
            await button("SEE ALL").click()
            await page.get_by_role("textbox", name="Search this library...").wait_for()
            # Sort & Filter is the second unnamed button in the released Flutter grid.
            await page.get_by_role("button").nth(1).click(force=True)
            await button("Sort By Name").click()
            await page.get_by_role("button", name="My Rating", exact=True).nth(1).wait_for()
            async with page.expect_response("**/Moonfin/UserRatings/Mine*"):
                await button("My Rating").click()
            await page.goto(origin + "/Moonfin/Web/", wait_until="commit")
            await page.locator("flt-semantics-placeholder").evaluate("e => e.click()")
            await movie.or_(button("Skip setup")).first.wait_for()
            if await button("Skip setup").is_visible():
                await button("Skip setup").click()
        await movie.click()
        await button("Play").wait_for()
        if mode in ("defaults", "minimal"):
            await button("Collections").click(force=True)
            await button("Audit").click(force=True)
            await button("Movies").wait_for()
        await button(initial).click(force=True)
        if mode == "defaults":
            await page.get_by_role("button", name="Change profile picture").first.click()
            await button("Choose an avatar").click()
            await button("Black curls, round cheeks").click(force=True)
            async with page.expect_response(
                lambda r: r.request.method == "POST" and urlsplit(r.url).path == f"/Users/{user}/Images/Primary"
            ) as pending:
                await button("Use this avatar").click()
            upload = await pending.value
            headers = upload.request.headers
            check(upload.status == 204 and "authorization" in headers, "avatar upload")
            check(headers.get("content-type", "").startswith("image/"), "avatar upload type")
            # The dialog refuses to close until the client refreshes the picture tag.
            await page.get_by_text("Profile picture updated", exact=False).wait_for(timeout=10000)
            await button("Close").click(force=True)
        async with page.expect_response("**/Sessions/Logout*") as logout:
            await button("Sign Out").click()
        check((await logout.value).ok, "logout")
        sessions = await asyncio.to_thread(owner.setup, "GET", "/Sessions")
        check(all(row["Id"] != sid for row in sessions), "session retained")
    finally:
        report("Web", mode, sorted(calls))
        await ctx.close()
    check(all(query_shapes), "browser queries")
    verify(mode, calls, profiles)
    return user, password


def verify(mode, calls, profiles):
    active = mode in ("fresh", "defaults", "minimal")
    synced = mode in ("defaults", "minimal")
    absent = mode in ("bosh", "plain")
    expected = {"Ping": 404 if absent else 200}
    if active:
        expected.update({"Seerr/Config": 200, "Themes": 200, "Settings/Resolved/desktop": 200 if synced else 404})
    if synced:
        expected.update({"Settings/Stream": 200, "Settings/Profile/desktop": 200, "UserRatings/Mine": 200, "Order": 200})
    if mode in ("defaults", "fresh"):
        expected.update({"Messages": 200, "Similar": 200})
    if mode == "defaults":
        expected.update({"Avatars": 200, "Thumb": 200, "Full": 200})
    # A successful retry must not mask a different status, method or auth on the first request.
    selected = {
        "Ping", "Settings/Resolved/desktop", "Settings/Profile/desktop", "Settings/Stream", "Defaults", "Settings",
        "Messages", "Similar", "Avatars", "Transcodes/Mine", "Base64", "Full", "Thumb",
    }
    required = {
        (route, "POST" if route == "Settings/Profile/desktop" else "GET", status, route not in ("Thumb", "Full"))
        for route, status in expected.items()
    }
    observed = {call for call in calls if call[0] in selected or call[0] in expected}
    check(observed == required, "browser requests")
    check(bool(profiles) == synced and all(profiles), "profile body")


async def controlled(browser, owner, origin, user, password):
    """A fresh browser context with a local Ping substitution."""
    report("Controlled Bosh Web")
    peer = Client(owner.port, True, owner.name)
    peer.password = password
    peer.device = "controlled"
    peer.login()
    check(peer.user == user and user != owner.user, "controlled profile")
    expected = {"use24HourClock": True, "autoplayNextEpisode": False}
    peer.setup("POST", "/Moonfin/Settings", {"settings": {"global": expected}})
    check(owner.request("GET", "/Moonfin/Settings").status == 404, "other profile")
    ctx = await isolated(browser, origin)
    page = await ctx.new_page()

    async def discover(route):
        auth = route.request.headers.get("authorization", "")
        if not (auth.startswith("MediaBrowser ") and "Token=" in auth):
            await route.abort()
            return
        await route.fulfill(json={
            "installed": True, "settingsSyncEnabled": True, "pushSupported": False, "recommendationsSupported": True,
        })

    # Refuse all writes from this client. Its full serializer can include
    # personal keys. Make changes on the synthetic second device instead.
    await ctx.route(origin + "/Moonfin/Settings**", lambda r: r.continue_() if r.request.method == "GET" else r.abort())

    async def applied(clock):
        local = scoped | {
            f"flutter.pref_use_24_hour_clock_{server}_{user}": clock,
            f"flutter.pref_autoplay_next_episode_{server}_{user}": False,
        }
        await page.wait_for_function(
            "obj => Object.entries(obj).every(([k,v]) => localStorage.getItem(k) === JSON.stringify(v))",
            arg=local,
        )

    try:
        pending = await open_server(page, origin)
        code = (await pending.json())["Code"]
        await asyncio.to_thread(owner.approve_pairing, code, str(UUID(user)))
        await page.get_by_role("button", name="Skip setup").click(timeout=60000)
        await page.get_by_role("button", name="Audit Alpha").first.wait_for()
        # Moonfin assigns its own server ID. Seed this account only, then
        # reopen so the running app actually reads the simulated keys.
        server = await page.evaluate('JSON.parse(localStorage.getItem("flutter.pref_last_server_id"))')
        check(isinstance(server, str) and server, "client server scope")
        markers = {"tmdbApiKey": "example-t", "mdblistApiKey": "example-m"}
        scoped = {f"flutter.{key}_{server}_{user}": value for key, value in markers.items()}
        await page.evaluate(
            "obj => Object.entries(obj).forEach(([k,v]) => localStorage.setItem(k, JSON.stringify(v)))", scoped
        )
        await ctx.route(origin + "/Moonfin/Ping", discover)
        path = "**/Moonfin/Settings/Resolved/desktop"
        async with page.expect_response(path) as resolved, page.expect_response("**/Moonfin/Settings/Stream") as events:
            await page.reload(wait_until="commit")
        check((await resolved.value).ok and (await events.value).ok, "controlled sync")
        await applied(True)
        report("Controlled switches applied")
        async with page.expect_response(path) as refreshed:
            await asyncio.to_thread(
                peer.setup, "POST", "/Moonfin/Settings/Profile/desktop", {"profile": {"use24HourClock": False}}
            )
        check((await refreshed.value).ok, "controlled refresh")
        await applied(False)
        check(owner.request("GET", "/Moonfin/Settings").status == 404, "controlled isolation")
        report("Controlled second-device change applied, local markers retained")
        await controlled_similar(page, owner, user)
    finally:
        await ctx.close()
