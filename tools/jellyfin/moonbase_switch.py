"""Switch accounts in the running release. Use only disposable comparison accounts."""

import asyncio
import filecmp
import re
from datetime import UTC, datetime, timedelta
from urllib.parse import urlsplit

from clients import open_server, report
from item_queries import check
from moonbase_messages_avatars import order
from moonbase_ratings_order_web import button, home, reopen
from moonbase_web import authorize, label


async def inbox(page, count):
    # The collapsed toolbar exposes only the unread count until hovered.
    await page.get_by_role("button", name=re.compile(rf"^{count}( Messages)?$")).click()
    await page.get_by_role("button", name="Notice").wait_for()


async def expiry(page, owner):
    await inbox(page, 2)
    staff = page.get_by_role("button", name="Staff")
    await staff.wait_for()
    # Replace a seeded inbox message. No new message or push notification.
    end = datetime.now(UTC) + timedelta(seconds=8)
    update = {"Id": "future", "Title": "Temporary", "Delivery": "inbox", "EndUtc": end.isoformat()}
    async with page.expect_response("**/Moonfin/Messages"):
        await asyncio.to_thread(owner.setup, "POST", "/Moonfin/Admin/Messages", update)
    temporary = page.get_by_role("button", name="Temporary")
    await temporary.wait_for()
    check(datetime.now(UTC) < end, "cached before expiry")
    await asyncio.sleep((end - datetime.now(UTC)).total_seconds() + 1)
    fresh = await asyncio.to_thread(owner.setup, "GET", "/Moonfin/Messages")
    check([m["Id"] for m in fresh["items"]] == ["notice", "staff"], "expired server entry")
    check(await temporary.is_visible(), "release retained expired message")
    async with page.expect_response("**/Moonfin/Messages"):
        await asyncio.to_thread(order, owner, "staff", "notice")
    await temporary.wait_for(state="hidden")
    await staff.wait_for()
    await page.keyboard.press("Escape")
    report("Expired entry stayed visible until refresh")


async def change(page, actor, x):
    # Home merges the avatar and the clock into a single accessibility node.
    await page.get_by_role("dialog").wait_for(state="hidden")
    await page.wait_for_timeout(500)
    await page.mouse.click(52, 40)
    await button(page, "Sign Out All Users").wait_for()
    # Center the other saved account, then select it in the 1100 x 760 carousel.
    await page.mouse.click(x, 298)
    await page.get_by_role("group", name=re.compile("^" + actor.name + " ")).wait_for()
    await page.mouse.click(550, 298)


async def running(ctx, owner, other, origin, mode, folder):
    report("Running Web switch", mode)
    plugin = mode == "defaults"
    page = await ctx.new_page()
    calls = set()
    page.on("request", lambda r: calls.add(label(urlsplit(r.url).path)))
    first = await authorize(page, await open_server(page, origin), owner, owner.user)
    await home(page)
    if plugin:
        # Opt both users into the hidden toolbar button before starting the
        # switch. No navigation or restart between the account changes.
        await page.evaluate("""users => {
            const server = JSON.parse(localStorage.getItem('flutter.pref_last_server_id'));
            for (const user of users)
                localStorage.setItem('flutter.pref_show_server_messages_button_' + server + '_' + user, 'true');
        }""", [owner.user, other.user])
        await reopen(page)
        await expiry(page, owner)
    await page.get_by_role("button", name="Audit Alpha").first.click()
    await button(page, "Play").wait_for()
    # Frost's last unnamed movie action opens the overflow menu.
    detail = page.get_by_role("group", name=re.compile("^Audit Alpha "))
    await detail.get_by_role("button", name="", exact=True).last.click(force=True)
    await button(page, "Download").click()
    async with page.expect_download() as pending:
        await page.get_by_role("button", name="Original").click()
    download = await pending.value
    check(urlsplit(download.url).path.lower() == f"/items/{owner.alpha}/download", "original download path")
    original = folder / "Audit Alpha (2025).mp4"
    check(await asyncio.to_thread(filecmp.cmp, await download.path(), original, shallow=False), "download bytes")
    report("Web received the original", mode)
    await button(page, owner.name[0]).click(force=True)
    await button(page, "Add User").click()
    await page.get_by_role("button", name="Signed in on this device").wait_for()
    async with page.expect_response("**/QuickConnect/Initiate*") as initiated:
        await button(page, "Add User").click()
    second = await authorize(page, await initiated.value, other, other.user)
    check(first["DeviceId"] == second["DeviceId"] and first["Id"] != second["Id"], "same device")

    async def restricted():
        skip = button(page, "Skip setup")
        empty = button(page, "Retry Home Rows")
        await empty.or_(skip).first.wait_for()
        if await skip.is_visible():
            await skip.click()
        await empty.wait_for()
        check(not await page.get_by_role("button", name=re.compile("Audit (Alpha|Beta)")).count(), "stale movies")
        if plugin:
            await inbox(page, 1)
            check(not await page.get_by_role("button", name="Staff").count(), "stale administrator message")
            await page.keyboard.press("Escape")

    await restricted()
    await change(page, owner, 738)
    await home(page)
    if plugin:
        await inbox(page, 2)
        await page.get_by_role("button", name="Staff").wait_for()
        await page.keyboard.press("Escape")
    await change(page, other, 362)
    await restricted()
    if plugin:
        # Leave the original order for the independent sync-off control.
        await asyncio.to_thread(order, owner, "notice", "staff")
    else:
        check(calls.isdisjoint({"Messages", "Avatars", "Thumb", "Full"}), "switch gates")
        # The restricted Bosh account already saved an autoplay preference.
        check(("Settings/Stream" in calls) == owner.bosh, "switch settings stream")
    check("Transcodes/Mine" not in calls, "Web conversion poll")
    report("PASS running Web switch", mode)
