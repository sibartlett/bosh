"""Exercise the release's actual rating controls and collection drag handles."""

import asyncio
import re
from urllib.parse import urlsplit
from uuid import UUID

from clients import open_server, report
from item_queries import check
from moonbase_web import isolated


async def home(page):
    movie = page.get_by_role("button", name="Audit Alpha").first
    skip = page.get_by_role("button", name="Skip setup")
    await movie.or_(skip).first.wait_for(timeout=60000)
    if await skip.is_visible():
        await skip.click()
    await movie.wait_for()
    await button(page, "SEE ALL").wait_for()


async def connect(ctx, origin, actor, profile):
    page = await ctx.new_page()
    # The serializer can send API keys. Never let a settings upload through.
    await ctx.route(origin + "/Moonfin/Settings**", lambda r: r.continue_() if r.request.method == "GET" else r.abort())

    async def discover(route):
        auth = route.request.headers.get("authorization", "")
        check(auth.startswith("MediaBrowser ") and "Token=" in auth, "discovery authorization")
        await route.fulfill(json={"installed": True, "settingsSyncEnabled": True, "pushSupported": False})

    if actor.bosh:
        await ctx.route(origin + "/Moonfin/Ping", discover)
    code = (await (await open_server(page, origin)).json())["Code"]
    async with page.expect_response("**/Users/AuthenticateWithQuickConnect*") as signed:
        if actor.bosh:
            await asyncio.to_thread(actor.approve_pairing, code, str(UUID(profile)))
        else:
            await asyncio.to_thread(actor.setup, "POST", "/QuickConnect/Authorize?code=" + code)
    auth = await (await signed.value).json()
    check(auth["User"]["Id"] == profile, "paired profile")
    await home(page)
    # Desktop defaults to Frost, which has no Playlist tab. Select Modern
    # locally for this user. Never seed a rating or an order.
    server = await page.evaluate('JSON.parse(localStorage.getItem("flutter.pref_last_server_id"))')
    check(isinstance(server, str) and server, "local server scope")
    await page.evaluate(
        "key => localStorage.setItem(key, JSON.stringify('modern'))", f"flutter.pref_detail_screen_style_{server}_{profile}"
    )
    await reopen(page)
    return page, auth["SessionInfo"]


async def reopen(page):
    await page.reload(wait_until="commit")
    await page.locator("flt-semantics-placeholder").evaluate("e => e.click()")
    await home(page)


def button(page, name):
    return page.get_by_role("button", name=name, exact=True).first


async def rate(page, movie, action, thumb):
    # The unlabeled thumb is above the tabs in Modern at 1100 x 760.
    await button(page, "Collections").wait_for()
    tab = await button(page, "Collections").bounding_box()
    await page.mouse.click(thumb, tab["y"] + tab["height"] / 2 - 65)
    method = "DELETE" if action == "Clear rating" else "POST"
    async with page.expect_response(
        lambda r: r.request.method == method and urlsplit(r.url).path.lower().endswith(f"/{movie}/rating")
    ) as pending:
        await button(page, action).click()
    response = await pending.value
    check(response.ok, "rating change")
    data = await response.json()
    expected = {"Like": (10, True), "Dislike": (1, False), "Clear rating": (None, None)}
    check((data.get("Rating"), data.get("Likes")) == expected[action], "rating result")
    await page.get_by_role("alertdialog").wait_for(state="hidden")
    await page.wait_for_timeout(500)


async def grid(page, expected):
    from playwright.async_api import expect

    cards = page.get_by_role("button", name=re.compile("Audit (Alpha|Beta)"))
    await expect(cards).to_have_count(len(expected))
    for i, name in enumerate(expected):
        await expect(cards.nth(i)).to_have_accessible_name(re.compile("Audit " + name))


async def sort_filter(page, first, second):
    await button(page, "SEE ALL").click()
    await page.get_by_role("textbox", name="Search this library...").wait_for()
    # Sort & Filter is the second unnamed button in this Flutter release.
    sort = page.get_by_role("button").nth(1)
    await sort.click(force=True)
    await button(page, "Sort By Name").click()
    await page.get_by_role("button", name="My Rating", exact=True).nth(1).wait_for()
    async with page.expect_response("**/Moonfin/UserRatings/Mine*") as pending:
        await button(page, "My Rating").click()
    check((await pending.value).ok, "My Rating")
    await button(page, "Sort By My Rating").wait_for()
    await page.keyboard.press("Escape")
    await grid(page, [first, second])
    await sort.click(force=True)
    await button(page, "My Rating").click()
    await button(page, "Like").click()
    await button(page, "My Rating Like").wait_for()
    await page.keyboard.press("Escape")
    await grid(page, [second])


async def playlist(page, order, expected):
    await button(page, "Collections").click(force=True)
    async with page.expect_response("**/Moonfin/" + order) as pending:
        await button(page, "AUDIT Audit").click(force=True)
    response = await pending.value
    check(response.ok and await response.json() == expected, "reopened order")
    # The Movies tab appears ahead of Playlist when the members arrive.
    # Wait for the tab row to settle before selecting Playlist.
    await button(page, "Movies").wait_for()
    await button(page, "Playlist").click()
    names = ["Beta", "Alpha"] if expected else ["Alpha", "Beta"]
    for i, name in enumerate(names, 1):
        await page.get_by_role("group", name=f"{i} Audit {name} 10m", exact=True).wait_for()


async def drag(page, order, expected):
    await button(page, "Playlist Sort Options").click()
    await button(page, "Custom (Drag-and-Drop)").click()
    row = page.get_by_role("group", name="1 Audit Alpha 10m", exact=True)
    await page.get_by_role("group", name=re.compile("Sort: Custom")).wait_for()
    # The sort sheet fades out over the handle after the label changes.
    await button(page, "Custom (Drag-and-Drop)").wait_for(state="hidden")
    await page.wait_for_timeout(500)
    box = await row.bounding_box()
    x, y = box["x"] + box["width"] - 67, box["y"] + box["height"] / 2
    async with page.expect_response(
        lambda r: r.request.method == "POST" and urlsplit(r.url).path == "/Moonfin/" + order
    ) as saved:
        await page.mouse.move(x, y)
        await page.mouse.down()
        await page.wait_for_timeout(200)
        await page.mouse.move(x, y + box["height"] * 1.45, steps=30)
        await page.mouse.up()
    response = await saved.value
    check(response.status == 204 and response.request.post_data_json == expected, "drag save")
    await page.get_by_role("group", name="1 Audit Beta 10m", exact=True).wait_for()


async def exercise(owner, other, origin, order):
    from playwright.async_api import async_playwright

    report("Controlled Bosh Web" if owner.bosh else "Moonbase Web", "ratings and order")
    if owner.bosh:
        profile = owner.setup("POST", "/api/v1/account/profiles", {"name": "Reader"})["id"].replace("-", "")
        cases = [(owner, owner.user, 308, True), (owner, profile, 308, False)]
    else:
        # Watch Party and, for the administrator, subtitle management
        # precede the unlabeled thumb on the plugin.
        cases = [(owner, owner.user, 428, True), (other, other.user, 368, False)]
    async with async_playwright() as pw:
        browser = await pw.chromium.launch(
            channel="chrome",
            args=[
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            ],
        )
        try:
            for actor, user, thumb, liked in cases:
                alpha, beta = ("Like", "Dislike") if liked else ("Dislike", "Like")
                ascending = ("Beta", "Alpha") if liked else ("Alpha", "Beta")
                ctx = await isolated(browser, origin)
                page, session = await connect(ctx, origin, actor, user)
                report("Paired for drag")
                await page.get_by_role("button", name="Audit Alpha").first.click()
                for action in ("Like", "Dislike", "Clear rating", alpha):
                    await rate(page, owner.alpha, action, thumb)
                await playlist(page, order, [])
                expected = [owner.beta, owner.alpha]
                await drag(page, order, expected)
                await ctx.close()
                report("Drag saved")
                ctx = await isolated(browser, origin)
                page, again = await connect(ctx, origin, actor, user)
                check(all(again[k] != session[k] for k in ("Id", "DeviceId")), "new session and device")
                await page.get_by_role("button", name="Audit Beta").first.click()
                await rate(page, owner.beta, beta, thumb)
                await playlist(page, order, expected)
                await reopen(page)
                await sort_filter(page, *ascending)
                await ctx.close()
                report("Reopened, sorted and filtered")
        finally:
            await browser.close()
