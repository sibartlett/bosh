"""Released Moonfin Web observations. Keep raw browser traffic out of reports."""

import asyncio
from contextlib import asynccontextmanager
from urllib.parse import parse_qs, urlsplit
from uuid import UUID

from clients import home_movie, open_server, pair, report
from item_queries import check
from moonbase_similar_progress import controlled_similar, fallback
from servers import Client
from session_events import sign_in

# The post-shutdown scan checks this common prefix, including blocked
# browser uploads replayed by the direct client.
MARKER = "synthetic-moonbase-marker"
MARKER_BYTES = MARKER.encode()
WEB_KEYS = {"tmdbApiKey": MARKER + "-t", "mdblistApiKey": MARKER + "-m"}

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


def check_switches(profile, expected):
    # JSON numbers 0 and 1 compare equal to False and True in Python.
    check(profile.keys() == expected.keys() and all(profile[k] is v for k, v in expected.items()), "switches")


def settings_write(req):
    path = urlsplit(req.url).path.lower()
    return req.method not in ("GET", "HEAD") and (path == "/moonfin/settings" or path.startswith("/moonfin/settings/"))


def carries_marker(req):
    return (
        MARKER in req.url
        or any(MARKER in name or MARKER in value for name, value in req.headers.items())
        or MARKER_BYTES in (req.post_data_buffer or b"")
    )


def profile_save(req, target="desktop"):
    return req.method == "POST" and urlsplit(req.url).path == "/Moonfin/Settings/Profile/" + target.lower()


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


@asynccontextmanager
async def chrome():
    from playwright.async_api import async_playwright

    async with async_playwright() as pw, await pw.chromium.launch(
        channel="chrome",
        args=[
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        ],
    ) as browser:
        yield browser


async def authorize(page, pending, actor, profile):
    code = (await pending.json())["Code"]
    async with page.expect_response("**/Users/AuthenticateWithQuickConnect*") as signed:
        if actor.bosh:
            await asyncio.to_thread(actor.approve_pairing, code, str(UUID(profile)))
        else:
            await asyncio.to_thread(actor.setup, "POST", "/QuickConnect/Authorize?code=" + code)
    auth = await (await signed.value).json()
    check(auth["User"]["Id"] == profile, "paired profile")
    return auth["SessionInfo"]


async def isolated(browser, origin, *, allow_uploads=False):
    ctx = await browser.new_context(service_workers="block", locale="en-US", viewport={"width": 1100, "height": 760})
    # Only the clean plugin run can send settings. Match the server's
    # case-insensitive routing, including other device and envelope writes.
    async def forward(route):
        req = route.request
        if not req.url.startswith(origin + "/") or (not allow_uploads and settings_write(req)) or carries_marker(req):
            await route.abort()
        else:
            await route.continue_()

    async def socket(ws):
        if ws.url.startswith("ws" + origin[4:] + "/") and MARKER not in ws.url:
            ws.connect_to_server()
        else:
            await ws.close()

    await ctx.route("**/*", forward)
    await ctx.route_web_socket("**/*", socket)
    return ctx


async def exercise(browser, owner, origin, mode):
    ctx = await isolated(browser, origin, allow_uploads=mode == "defaults")
    if mode == "minimal":
        # Substitute only these reads. The shared guard blocks settings writes.
        await ctx.route(origin + "/Moonfin/Ping", lambda r: r.fulfill(json={"pushSupported": False}))
        await ctx.route(origin + "/Moonfin/Settings/Resolved/desktop", lambda r: r.fulfill(json={}))
    page = await ctx.new_page()
    calls = set()
    profiles = []
    query_shapes = []
    user = None  # Pairing can select a different profile on the same account.

    def outgoing(req):
        if settings_write(req):
            auth = req.headers.get("authorization", "")
            profiles.append(profile_save(req) and auth.startswith("MediaBrowser ") and "Token=" in auth
                            and profile_shape(req.post_data_json))

    page.on("request", outgoing)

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
            query_shapes.append(query.get("limit") == ["20"] and query.get("userId") == [user])

    page.on("response", capture)
    sid, user, initial, password = await pair(page, origin, owner)
    report("Paired", mode)

    def button(name):
        return page.get_by_role("button", name=name, exact=True).first

    try:
        movie = await home_movie(page)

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
            movie = await home_movie(page)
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
    expected = {"Ping": 404 if mode == "plain" else 200}
    if mode == "bosh":
        expected.update({"Settings/Resolved/desktop": 404, "Similar": 200})
    if active:
        expected.update({"Seerr/Config": 200, "Themes": 200, "Settings/Resolved/desktop": 200 if synced else 404})
    if synced:
        expected.update({"Settings/Stream": 200, "UserRatings/Mine": 200, "Order": 200})
    if mode in ("defaults", "fresh"):
        expected.update({"Messages": 200, "Similar": 200})
    if mode == "defaults":
        expected.update({"Settings/Profile/desktop": 200, "Avatars": 200, "Thumb": 200, "Full": 200})
    # A successful retry must not mask a different status, method or auth on the first request.
    selected = {
        "Ping", "Settings/Resolved/desktop", "Settings/Profile/desktop", "Settings/Stream", "Defaults", "Settings",
        "Messages", "Similar", "Avatars", "Transcodes/Mine", "Base64", "Full", "Thumb", "UserRatings/Mine", "Order",
    }
    required = {
        (route, "POST" if route == "Settings/Profile/desktop" else "GET", status, route not in ("Thumb", "Full"))
        for route, status in expected.items()
    }
    observed = {call for call in calls if call[0] in selected or call[0] in expected}
    check(observed == required, "browser requests")
    check(bool(profiles) == synced and all(profiles), "profile body")


async def controlled(browser, owner, origin, user, password):
    """Use real discovery with saved settings and block all browser writes to settings."""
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
        await authorize(page, await open_server(page, origin), owner, user)
        await home_movie(page)
        # Moonfin assigns its own server ID. Seed this account only, then
        # reopen so the running app actually reads the simulated keys.
        server = await page.evaluate('JSON.parse(localStorage.getItem("flutter.pref_last_server_id"))')
        check(isinstance(server, str) and server, "client server scope")
        scoped = {f"flutter.{key}_{server}_{user}": value for key, value in WEB_KEYS.items()}
        await page.evaluate(
            "obj => Object.entries(obj).forEach(([k,v]) => localStorage.setItem(k, JSON.stringify(v)))", scoped
        )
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
        async with page.expect_response(path) as reset:
            await asyncio.to_thread(peer.setup, "DELETE", "/Moonfin/Settings/Profile/desktop")
        check((await reset.value).ok, "controlled reset")
        await applied(True)
        async with page.expect_response(path) as cleared:
            await asyncio.to_thread(peer.setup, "DELETE", "/Moonfin/Settings")
        check((await cleared.value).status == 404, "full reset")
        await applied(True)
        report("Controlled full reset returned 404, local markers retained")
        async with page.expect_response(path) as restored:
            await asyncio.to_thread(peer.setup, "POST", "/Moonfin/Settings", {"settings": {"global": expected}})
        check((await restored.value).ok, "global settings restored")
        await controlled_similar(page, owner, user)
        await fallback(page, origin, owner)
        upload, automatic = await settings_panel(page, peer, expected)
    finally:
        await ctx.close()

    await asyncio.to_thread(replay, owner, peer, upload, automatic, expected)


def replay(owner, peer, upload, automatic, expected):
    """Replay the blocked Save after closing the browser. Verify it from a separate sign-in."""
    user = peer.user
    desktop = "/Moonfin/Settings/Profile/desktop"
    peer.setup("POST", desktop, upload)
    second = sign_in(peer, "verify")
    check(second.user == user, "verification profile")
    resolved = "/Moonfin/Settings/Resolved/desktop"
    answer = second.request("GET", resolved)
    check(answer.status == 200 and answer.headers["Cache-Control"] == "private, no-store", "private read")
    saved = answer.data
    check(WEB_KEYS.items() <= saved.items(), "personal key sync")
    raw = second.setup("GET", "/Moonfin/Settings")
    check(not WEB_KEYS.keys() & raw["desktop"].keys(), "raw settings omit keys")
    ping = second.setup("GET", "/Moonfin/Ping")
    defaults = second.setup("GET", "/Moonfin/Defaults")
    check(MARKER not in str((raw, ping, defaults)), "key outside resolved settings")
    # The comparison server has no metadata connection. A saved key
    # must neither enable discovery nor let the server call a provider.
    for flag in ("tmdbAvailable", "discoverChartsSupported", "mdblistAvailable", "tmdbDetailsSupported"):
        check(ping[flag] is False, "unexpected provider flag")
    for path in (
        "Tmdb/Details?type=movie&tmdbId=17",
        "CustomRows/Items?source=tmdb_chart&type=movie%2Fpopular&params=%7B%7D",
    ):
        check(second.request("GET", "/Moonfin/" + path).status == 503, "missing server connection")
    for key in ("visualTheme", "subtitlesTextColor", "mediaBarMode", "autoplayNextEpisode"):
        check(saved[key] == upload["profile"][key], "saved preference")
    check(len(saved) >= 390 and saved["homeSections"], "released profile projection")
    check(owner.request("GET", "/Moonfin/Settings").status == 404, "replay isolation")
    check(owner.request("GET", resolved + "?userId=" + user).status == 404, "other profile selector")
    second.setup("DELETE", desktop)
    check_switches(peer.setup("GET", resolved), expected)
    peer.setup("POST", desktop, upload)
    second.setup("DELETE", "/Moonfin/Settings")
    check(peer.request("GET", resolved).status == 404, "full reset removed both keys")
    peer.setup("POST", desktop, automatic)
    restored = second.setup("GET", resolved)
    check(WEB_KEYS.items() <= restored.items(), "later push restored local keys")
    second.setup("POST", "/Sessions/Logout")
    check(second.request("GET", resolved).status == 401, "revoked read")
    # Keep the keys in this disposable profile for the post-shutdown
    # plaintext scan. A final DELETE could erase evidence of a storage bug.
    check(WEB_KEYS.items() <= peer.setup("GET", resolved).items(), "remaining sign-in")
    report("Replayed released Save, checked both resets, later upload and logout")


async def toggle_sync(page, target):
    # In the pinned release enabling local sync forces a full push even
    # if nothing changed. Observe this separately from pressing Save.
    switch = page.get_by_role("switch")
    save = page.get_by_role("button", name="Save This device to server")
    await save.wait_for()
    writes = []

    def record(req):
        if settings_write(req):
            writes.append(req.method)

    page.on("request", record)
    await switch.click(force=True)
    await save.wait_for(state="hidden")
    await asyncio.sleep(2)  # Twice the release's preference debounce.
    page.remove_listener("request", record)
    check(not writes, "settings write with sync off")

    async with page.expect_event("requestfailed", predicate=lambda req: profile_save(req, target)) as blocked:
        await switch.click(force=True)
    body = (await blocked.value).post_data_json
    check(WEB_KEYS.items() <= body["profile"].items(), "keys on sync enable")
    report("Blocked automatic push with both keys after enabling sync", target)
    return body


async def settings_panel(page, peer, expected):
    await page.get_by_role("button", name="V", exact=True).first.click(force=True)
    await page.get_by_role("button", name="Settings", exact=True).first.click()
    await page.get_by_role("button", name="Settings Sync").click()
    automatic = await toggle_sync(page, "Desktop")
    # A failed save still looks successful in this release. Check the blocked
    # request and the other device's read separately from the confirmation.
    async with page.expect_event("requestfailed", predicate=profile_save) as attempted:
        await page.get_by_role("button", name="Save This device to server").click()
    upload = (await attempted.value).post_data_json
    profile = upload["profile"]
    check(WEB_KEYS.items() <= profile.items(), "blocked test keys")
    await page.get_by_text("Synced local settings to Desktop profile.", exact=False).first.wait_for()
    envelope = await asyncio.to_thread(peer.setup, "GET", "/Moonfin/Settings")
    check("desktop" not in envelope, "desktop stayed reset")
    check_switches(await asyncio.to_thread(peer.setup, "GET", "/Moonfin/Settings/Resolved/desktop"), expected)
    report("Controlled Web included both test keys and reported success on a blocked save")
    # Return an HTTP error locally, without sending the profile to Bosh.
    async def fail(route):
        await route.fulfill(status=503, body="")

    for target in ("Global", "Mobile", "TV"):
        subtitle = " Applies everywhere" if target == "Global" else " Overrides Global"
        await page.get_by_role("button", name=target + subtitle).click()
        await page.get_by_role("button", name="Reset " + target + " Profile").wait_for()
        async with page.expect_response("**/Moonfin/Settings/Resolved/" + target.lower()) as loaded:
            await page.get_by_role("button", name="Load Server to this device").click()
        response = await loaded.value
        check(response.ok, "global inheritance")
        check_switches(await response.json(), expected)
        await toggle_sync(page, target)
        endpoint = f"**/Moonfin/Settings/Profile/{target.lower()}"
        await page.route(endpoint, fail)
        async with page.expect_response(endpoint) as rejected:
            await page.get_by_role("button", name="Save This device to server").click()
        response = await rejected.value
        check(response.status == 503 and response.request.method == "POST", "simulated refusal")
        profile = response.request.post_data_json["profile"]
        check(WEB_KEYS.items() <= profile.items(), "keys after failed save")
        await page.get_by_text(f"Synced local settings to {target} profile.", exact=False).first.wait_for()
        await page.unroute(endpoint, fail)
        check(await asyncio.to_thread(peer.setup, "GET", "/Moonfin/Settings") == envelope, "failed save changed server")
        resolved = await asyncio.to_thread(peer.setup, "GET", "/Moonfin/Settings/Resolved/" + target.lower())
        check_switches(resolved, expected)
        report("Controlled Web included both test keys and reported success after HTTP 503", target)

    def tv_reset(req):
        return req.method == "DELETE" and urlsplit(req.url).path == "/Moonfin/Settings/Profile/tv"

    async with page.expect_event("requestfailed", predicate=tv_reset):
        await page.get_by_role("button", name="Reset TV Profile").click()
        await page.get_by_role("button", name="Reset", exact=True).click()
    await page.get_by_text("Failed to reset TV profile.", exact=False).first.wait_for()
    report("Controlled Web loaded mobile and TV and explained a blocked reset")
    return upload, automatic
