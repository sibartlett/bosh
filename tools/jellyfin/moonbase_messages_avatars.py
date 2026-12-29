"""Messages and avatar controls on the disposable Moonbase plugin only."""

import asyncio
from urllib.parse import urlsplit

from clients import pair, report
from item_queries import check
from moonbase_web import isolated, label
from session_events import sign_in


def order(owner, *ids):
    # Only the isolated plugin has an editor. Reorder its seeded inbox entries
    # to trigger a real invalidation without creating a push notification.
    owner.setup("POST", "/Moonfin/Admin/Messages/Order", {"Ids": ids})


def messages(owner, peer, other, call, stream, updated):
    def feed(actor, expected, query=""):
        result = call(actor, "Messages" + query)
        check([item["Id"] for item in result["items"]] == expected, "message audience and order")

    feed(owner, ["notice", "staff"])
    feed(other, ["notice"])
    with stream(peer) as (events, _), stream(other) as (restricted, _):
        order(owner, "staff", "notice")
        for response in (events, restricted):
            updated(response, "messagesChanged")
        feed(peer, ["staff", "notice"])
        feed(other, ["notice"])

    # Change the feed while disconnected. Re-read with the current token,
    # including when another account reuses the same device name.
    order(owner, "notice", "staff")
    with stream(peer):
        feed(peer, ["notice", "staff"])
    switched = sign_in(other, peer.device)
    with stream(switched):
        feed(switched, ["notice"])
        feed(switched, ["notice"], "?userId=" + owner.user)


async def controls(owner, origin):
    from playwright.async_api import async_playwright

    async with async_playwright() as pw, await pw.chromium.launch(
        channel="chrome",
        args=[
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        ],
    ) as browser:
        for messages_only in (True, False):
            async with await isolated(browser, origin) as ctx:
                await exercise(ctx, owner, origin, messages_only)


async def exercise(ctx, owner, origin, messages_only):
    report("Controlled plugin Web", "messages only" if messages_only else "avatars only")
    ping = {
        "installed": True, "settingsSyncEnabled": True, "pushSupported": False,
        "messagesSupported": messages_only, "avatarsSupported": not messages_only,
    }
    await ctx.route(origin + "/Moonfin/Ping", lambda r: r.fulfill(json=ping))
    await ctx.route(origin + "/Moonfin/Settings**", lambda r: r.continue_() if r.request.method == "GET" else r.abort())
    page = await ctx.new_page()
    calls = set()
    page.on("request", lambda r: calls.add(label(urlsplit(r.url).path)))
    async with page.expect_response("**/Moonfin/Settings/Stream") as events:
        _, _, initial, _ = await pair(page, origin, owner)
    check((await events.value).ok, "controlled stream")
    await page.get_by_role("button", name="Audit Alpha").first.click()
    await page.get_by_role("button", name="Play", exact=True).first.wait_for()
    await page.get_by_role("button", name=initial, exact=True).first.click(force=True)
    await page.get_by_role("button", name="Change profile picture").first.click()
    await page.get_by_role("button", name="Change picture", exact=True).wait_for()
    choose = page.get_by_role("button", name="Choose an avatar", exact=True)
    if messages_only:
        check(not await choose.count() and "Messages" in calls, "messages without picker")
        check(calls.isdisjoint({"Avatars", "Full", "Thumb", "Base64"}), "avatar gate")
        # After initialization, local sync off skips the settings pull but
        # the release still listens for other events on the same stream.
        key = "flutter.pref_plugin_sync_enabled"
        check(await page.evaluate("k => localStorage.getItem(k)", key) == "true", "initialized sync")
        await page.evaluate("k => localStorage.setItem(k, 'false')", key)
        calls.clear()
        async with page.expect_response("**/Moonfin/Settings/Stream") as reopened:
            await page.reload(wait_until="commit")
        check((await reopened.value).ok and "Messages" in calls, "messages after reconnect")
        async with page.expect_response("**/Moonfin/Messages") as refreshed:
            await asyncio.to_thread(order, owner, "staff", "notice")
        result = await (await refreshed.value).json()
        check([item["Id"] for item in result["items"]] == ["staff", "notice"], "browser message refresh")
        check("Settings/Resolved/desktop" not in calls, "disabled local settings pull")
    else:
        async with page.expect_response("**/Moonfin/Avatars") as manifest:
            await choose.click()
        check((await manifest.value).ok and "Messages" not in calls, "picker without messages")
        await page.get_by_role("button", name="Black curls, round cheeks").wait_for()
