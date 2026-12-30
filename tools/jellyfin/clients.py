"""Run released Moonfin Web and Home Assistant Core. See docs/jellyfin-clients.md."""

import argparse
import asyncio
import hashlib
import json
import logging
import os
import signal
import socket
import subprocess
import sys
import tarfile
import traceback
from contextlib import asynccontextmanager, contextmanager, redirect_stderr, redirect_stdout
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from urllib.parse import parse_qs, urlsplit

from item_queries import check
from probe import picture
from servers import (
    LOCAL,
    MOVIES,
    FixtureError,
    library,
    member,
    movies,
    restrict,
    run,
    scan_idle,
    server,
    wait,
)

MOONFIN = "f652b9040986968b5180289c60165c26fe5e4fb8883ce228e428236046b65261"


def report(*fields):
    # Never print an exception, browser log, request URL, identifier or config entry.
    print(*fields, file=sys.__stdout__, flush=True)


def port():
    with socket.socket() as sock:
        sock.bind((LOCAL, 0))
        return sock.getsockname()[1]


def prepare(root, owner):
    films = root / "Movies"
    movies(films)
    poster = films / "Audit Alpha (2025)-poster.jpg"
    run("ffmpeg", "-nostdin", "-f", "lavfi", "-i", "testsrc2=size=640x960", "-frames:v", "1", poster)
    os.utime(poster, (1700000000,) * 2)
    owner.login()
    if owner.bosh:
        wait("transcoder", lambda: owner.setup("GET", "/api/v1/playback/settings").get("transcoder"))
    else:
        # Jellyfin's comparison fixture verifies both original tracks before the subtitle is added.
        library(owner, films)
    sub = films / "Audit Alpha (2025).eng.srt"
    sub.write_text("1\n00:00:00,000 --> 00:09:59,000\nSample caption\n")
    os.utime(sub, (1700000000,) * 2)
    if owner.bosh:
        owner.setup(
            "POST",
            "/api/v1/libraries",
            {
                "name": "Movies",
                "kind": "movies",
                "locations": [{"root": str(films)}],
            },
        )

        def alpha():
            items = owner.setup("GET", "/Items?" + MOVIES)["Items"]
            return next((row["Id"] for row in items if row["Name"] == "Audit Alpha"), None)

        owner.alpha = wait("Alpha scan", alpha)
    else:
        wait("movies scan", lambda: scan_idle(owner))
        owner.setup("POST", "/Library/Refresh")
    wait(
        "subtitle",
        lambda: any(
            t["Type"] == "Subtitle" for t in (owner.setup("GET", "/Items/" + owner.alpha).get("MediaStreams") or [])
        ),
    )
    other = member(owner)
    restrict(owner, other)
    check(not other.setup("GET", "/Items?" + MOVIES)["Items"], "restricted library")
    return other


def unpack(root, archive):
    with archive.open("rb") as stream:
        check(hashlib.file_digest(stream, "sha256").hexdigest() == MOONFIN, "Moonfin Web 3.2.0 checksum")
        stream.seek(0)
        with tarfile.open(fileobj=stream) as bundle:
            bundle.extractall(root / "moon", filter="data")
    config = root / "moon/config.json"
    config.write_text(json.dumps(json.loads(config.read_text()) | {"enableWebRtcScan": False}))


@contextmanager
def proxy(root, owner):
    listener = port()
    origin = f"http://{LOCAL}:{listener}"
    # Use the release's plugin layout. Keep both the app and API on one origin.
    (root / "Caddyfile").write_text(f"""{{
    admin off
    persist_config off
    auto_https off
}}
{origin} {{
    bind {LOCAL}
    handle_path /Moonfin/Web/* {{
        root * moon
        file_server
    }}
    handle {{
        reverse_proxy {LOCAL}:{owner.port}
    }}
}}
""")
    with subprocess.Popen(
        ["caddy", "run", "--config", "Caddyfile"],
        cwd=root,
        env={"PATH": os.environ["PATH"], "HOME": str(root)},
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    ) as process:
        try:

            def ready():
                check(process.poll() is None, "Caddy exited")
                with socket.create_connection((LOCAL, listener), timeout=1):
                    return True

            wait("Caddy", ready)
            yield origin
        finally:
            process.terminate()


async def configure(hass, user, password):
    return await hass.config_entries.flow.async_init(
        "jellyfin",
        context={"source": "user"},
        data={
            "url": f"http://{LOCAL}:{user.port}",
            "username": user.name,
            "password": password,
        },
    )


async def assistant(hass, owner, other, password, sid, user, page):
    from homeassistant.components.media_player import DATA_COMPONENT
    from homeassistant.helpers import entity_registry

    result = await configure(hass, owner, password)
    check(result["type"] == "create_entry", "Home Assistant config flow")
    entry = result["result"]
    await hass.async_block_till_done()
    check(entry.state.value == "loaded", "Home Assistant setup")
    registry = entity_registry.async_get(hass)
    server_id = entry.runtime_data.server_id
    entity = registry.async_get_entity_id("media_player", "jellyfin", f"{server_id}-{sid}")
    check(entity, "Moonfin player discovery")
    report("Home Assistant loaded, Moonfin player discovered")

    async def state(expected):
        # Home Assistant sets an optimistic state on command. Read a fresh poll and the actual video.
        async with asyncio.timeout(25):
            while True:
                await entry.runtime_data.async_refresh()
                current = hass.states.get(entity)
                session = entry.runtime_data.data.get(sid, {})
                if (
                    entry.runtime_data.last_update_success
                    and current
                    and current.state == expected
                    and current.attributes.get("media_title") == "Audit Alpha"
                    and session.get("PlayState", {}).get("IsPaused") == (expected == "paused")
                ):
                    return
                await asyncio.sleep(1)

    async def command(name, **data):
        await hass.services.async_call("media_player", name, {"entity_id": entity, **data}, blocking=True)

    await state("playing")
    player = hass.data[DATA_COMPONENT].get_entity(entity)
    sensor = registry.async_get_entity_id("sensor", "jellyfin", f"{server_id}-watching")
    check(sensor and hass.states.is_state(sensor, "1"), "watching sensor")
    root = await player.async_browse_media()
    folder = next(item for item in root.children if item.title == "Movies")
    films = await player.async_browse_media(media_content_id=folder.media_content_id)
    check(any(item.title == "Audit Alpha" and item.can_play for item in films.children), "media browser")
    report("One viewer, playable Alpha in Home Assistant")
    body, mime = await player.async_get_media_image()
    check(body and mime == "image/jpeg", "Home Assistant poster")
    await asyncio.to_thread(dimensions, "Home Assistant", body)
    await command("media_pause")
    await video(page, "v.paused")
    await state("paused")
    report("Pause observed in video and poll")
    await command("volume_set", volume_level=0.35)
    await video(page, "v.volume === 0.35")
    await command("volume_mute", is_volume_muted=True)
    await video(page, "v.volume === 0 || v.muted")
    await command("volume_mute", is_volume_muted=False)
    await video(page, "v.volume === 0.35 && !v.muted")
    report("Volume, mute and unmute observed")
    await command("media_seek", seek_position=120)
    await video(page, "Math.abs(v.currentTime - 120) < 2")
    await command("media_play")
    await video(page, "!v.paused && v.currentTime > 121")
    await state("playing")
    report("Seek and play observed")
    check(await hass.config_entries.async_reload(entry.entry_id), "Home Assistant reload")
    await state("playing")
    await command("media_stop")
    await page.locator("video").wait_for(state="detached")
    report("Home Assistant reconnected and stopped Moonfin")

    async def account():
        await entry.runtime_data.async_refresh()
        check(entry.runtime_data.last_update_success, "account session poll")
        actual = await hass.async_add_executor_job(entry.runtime_data.api_client.jellyfin.get_user)
        return actual["Id"], sid in entry.runtime_data.data

    check(await account() == (user, True), "original user and player before second login")
    second = await configure(hass, other, other.password)
    check(second.get("reason") == "already_configured", "second account result changed")
    identity, listed = await account()
    report("Second account returned already_configured. Moonfin still listed", listed)
    report("Integration now uses the second identity", identity == other.user)
    check((identity, listed) == (other.user, False), "second account effect changed")
    check(await hass.config_entries.async_reload(entry.entry_id), "Home Assistant recovery")
    check(await account() == (user, True), "original user and player after recovery")
    report("Original player back after reload")


def dimensions(label, body):
    fields = picture(SimpleNamespace(body=body, headers={}))
    report(label, "poster", fields["width"], "x", fields["height"], len(body), "bytes")


async def video(page, condition):
    await page.wait_for_function(
        f"() => {{const v = document.querySelector('video'); return v && ({condition})}}"
    )


async def open_server(page, origin):
    await page.goto(origin + "/Moonfin/Web/")
    await page.locator("flt-semantics-placeholder").evaluate("e => e.click()")
    async with page.expect_response("**/QuickConnect/Initiate*") as pending:
        await page.get_by_role("button", name=origin).first.click()
    return await pending.value


async def disabled(page, origin, owner):
    settings = "/api/v1/other-apps/settings"
    await asyncio.to_thread(owner.setup, "PATCH", settings, {"quick_connect": False})
    check((await open_server(page, origin)).status == 401, "disabled Quick Connect")
    await page.get_by_role("textbox", name="Username").wait_for()
    await page.get_by_role("button", name="Quick Connect").click()
    await page.get_by_text("QuickConnect is disabled", exact=False).wait_for()
    report("Quick Connect disabled, Moonfin explained the refusal")
    await page.close()
    await asyncio.to_thread(owner.setup, "PATCH", settings, {"quick_connect": True})


def numeric_options(url):
    # The same query can contain a token or an image tag. Emit only observed numeric options.
    query = {k.lower(): v[0] for k, v in parse_qs(urlsplit(url).query).items()}
    keys = ("maxWidth", "maxHeight", "quality", "Limit", "StartIndex")
    return " ".join(f"{key}={int(query[key.lower()])}" for key in keys if key.lower() in query)


def approve(owner, code):
    if not owner.bosh:
        owner.setup("POST", "/QuickConnect/Authorize?code=" + code)
        return owner.user, owner.password
    profile = owner.setup("POST", "/api/v1/account/profiles", {"name": "Viewer"})["id"]
    owner.approve_pairing(code, profile)
    owner.setup("POST", "/api/v1/auth/switch", {"profile": profile})
    password = owner.setup("POST", "/api/v1/account/app-passwords", {"name": "Home Assistant"})["password"]
    return profile.replace("-", ""), password


async def pair(page, origin, owner):
    pending = await open_server(page, origin)
    check(pending.ok, f"Quick Connect initiation HTTP {pending.status}")
    code = (await pending.json())["Code"]
    async with page.expect_response("**/Users/AuthenticateWithQuickConnect*") as signed:
        user, password = await asyncio.to_thread(approve, owner, code)
    response = await signed.value
    check(response.ok, f"Quick Connect exchange HTTP {response.status}")
    auth = await response.json()
    check(auth["User"]["Id"] == user, "paired profile")
    return auth["SessionInfo"]["Id"], user, auth["User"]["Name"][0], password


async def home_movie(page):
    movie = page.get_by_role("button", name="Audit Alpha").first
    skip = page.get_by_role("button", name="Skip setup")
    await movie.or_(skip).first.wait_for(timeout=60000)
    if await skip.is_visible():
        await skip.click()
    await movie.wait_for()
    return movie


def isolation(owner, other, sid):
    check(any(r["Id"] == sid for r in owner.setup("GET", "/Sessions")), "Moonfin missing from device list")
    check(all(r["Id"] != sid for r in other.setup("GET", "/Sessions")), "other account sees Moonfin")
    check(other.request("POST", f"/Sessions/{sid}/Playing/Pause").status == 404, "other account control")
    check(owner.request("POST", f"/Sessions/{sid}/Playing/Pause").status == 403, "cross-profile control")


async def exercise(page, origin, owner, other, hass):
    images = []
    pages = set()

    def capture(response):
        path = urlsplit(response.url).path
        if response.status == 200 and path == f"/Items/{owner.alpha}/Images/Primary":
            images.append(response)
        elif path == "/Items":
            pages.add(numeric_options(response.url))
        elif "/Subtitles/" in path:
            report("Subtitle response", response.status)

    page.on("response", capture)
    sid, user, initial, password = await pair(page, origin, owner)
    report("Quick Connect authenticated chosen user")
    movie = await home_movie(page)
    # Responses from the old page can still arrive while navigation is pending.
    # Chrome discards their bodies when it commits the new document.
    await page.reload(wait_until="commit")
    images.clear()
    await page.locator("flt-semantics-placeholder").evaluate("e => e.click()")
    await movie.click()
    report("Moonfin reopened")
    play = page.get_by_role("button", name="Play", exact=True)
    await play.wait_for()
    if owner.bosh:
        await asyncio.to_thread(isolation, owner, other, sid)
        report("Other account isolated, cross-profile command refused")
    await play.click(force=True)
    await video(page, "!v.paused && v.currentTime > 1")
    report("Moonfin playing")
    await page.mouse.move(525, 675)
    await page.get_by_role("button", name="Subtitles", exact=True).click(force=True)
    await page.get_by_role("button", name="External").first.click(force=True)
    await video(
        page,
        """Array.from(v.textTracks).some(t => t.mode === 'showing' &&
        Array.from(t.activeCues || []).some(c => c.text.includes('Sample caption')))""",
    )
    report("External subtitle active")
    for options in sorted(pages):
        report("Moonfin /Items", options or "no paging options")
    check(images, "no Moonfin poster requests")
    for response in images:
        await asyncio.to_thread(dimensions, "Moonfin " + numeric_options(response.url), await response.body())
    await assistant(hass, owner, other, password, sid, user, page)
    resume = page.get_by_role("button", name="Resume from")
    await resume.click(force=True)
    await video(page, "!v.paused && v.currentTime >= 120 && v.currentTime < 140")
    report("Moonfin resumed")
    await page.keyboard.press("Escape")
    await page.locator("video").wait_for(state="detached")
    await resume.wait_for()
    await page.get_by_role("button", name=initial, exact=True).click(force=True)
    async with page.expect_response("**/Sessions/Logout*") as logout:
        await page.get_by_role("button", name="Sign Out").click()
    check((await logout.value).ok, "logout")
    sessions = await asyncio.to_thread(owner.setup, "GET", "/Sessions")
    check(all(r["Id"] != sid for r in sessions), "logged-out session")
    report("Moonfin signed out, session gone")


@asynccontextmanager
async def home_assistant(root):
    from homeassistant import bootstrap, core, loader

    hass = core.HomeAssistant(str(root))
    loader.async_setup(hass)
    hass.config.skip_pip = True
    config = {
        "homeassistant": {
            "name": "Audit",
            "time_zone": "UTC",
            "country": "US",
            "language": "en",
            "latitude": 0,
            "longitude": 0,
            "elevation": 0,
        },
        "http": {"server_host": LOCAL, "server_port": port()},
    }
    try:
        check(await bootstrap.async_from_config_dict(config, hass), "Home Assistant boot")
        await hass.async_start()
        yield hass
    finally:
        await hass.async_stop(force=True)


async def clients(root, origin, owner, other):
    from playwright.async_api import async_playwright

    async with home_assistant(root) as hass:
        async with async_playwright() as pw:
            browser = await pw.chromium.launch(
                channel="chrome",
                args=[
                    "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
                    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
                ],
            )

            async def fresh_page():
                page = await browser.new_page(
                    locale="en-US", service_workers="block", viewport={"width": 1100, "height": 760}
                )
                await page.route(
                    "**/*",
                    lambda route: (
                        route.continue_() if route.request.url.startswith(origin + "/") else route.abort()
                    ),
                )
                return page

            report("Chrome", browser.version)
            if owner.bosh:
                await disabled(await fresh_page(), origin, owner)
            await exercise(await fresh_page(), origin, owner, other, hass)


def main(args):
    logging.disable(logging.CRITICAL)
    with TemporaryDirectory() as tmp:
        os.environ.update(HOME=tmp, NO_PROXY=LOCAL, no_proxy=LOCAL)
        root = Path(tmp).resolve()
        unpack(root, args.archive)
        with server(root / "server", not args.jellyfin) as owner:
            other = prepare(root, owner)
            report("Prepared", "Bosh" if owner.bosh else "Jellyfin")
            with proxy(root, owner) as origin:
                asyncio.run(clients(root, origin, owner, other))
    report("COMPLETE")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="Moonfin Web 3.2.0 tar.gz")
    parser.add_argument("--jellyfin", action="store_true", help="run against pinned Jellyfin")
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        with open(os.devnull, "w") as quiet, redirect_stderr(quiet), redirect_stdout(quiet):
            main(args)
    except FixtureError as error:
        sys.exit(f"FIXTURE {error}")
    except Exception as error:  # noqa: BLE001 - client exceptions can include URLs or credentials.
        line = [f.lineno for f in traceback.extract_tb(error.__traceback__) if f.filename == __file__][-1]
        sys.exit(f"INCOMPLETE clients.py line {line} ({type(error).__name__})")
