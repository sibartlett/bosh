"""Disposable Moonbase comparison. Run as described in docs/moonbase.md."""

import asyncio
import base64
import hashlib
import json
import os
import secrets
import select
import signal
import sys
import traceback
import zipfile
from contextlib import closing, contextmanager, redirect_stderr, redirect_stdout
from http.client import HTTPConnection
from pathlib import Path
from tempfile import TemporaryDirectory

from clients import proxy, report, unpack
from item_queries import check
from moonbase_messages_avatars import controls, messages
from moonbase_ratings_order import compare as ratings_order
import moonbase_similar_progress as similar_progress
from moonbase_switch import running
from moonbase_web import MARKER, MARKER_BYTES, check_switches, chrome, controlled, exercise, isolated
from servers import LOCAL, MISSING, MOVIES, Client, library, member, movies, restrict, server, wait
from session_events import sign_in

PLUGIN = "1483801e320b1bcbe91420e92cb2e903591856329a1c3df8a5f169c554fc712d"
CONFIG = {
    "fresh": "",
    "disabled": "<EnableSettingsSync>false</EnableSettingsSync>",
    "defaults": """
<DefaultUserSettings><Use24HourClock>true</Use24HourClock></DefaultUserSettings>
<DefaultDeviceSettings><Desktop><AutoplayNextEpisode>false</AutoplayNextEpisode></Desktop></DefaultDeviceSettings>
<Messages>
  <ServerMessage><Id>notice</Id><Title>Notice</Title><Body>Example</Body></ServerMessage>
  <ServerMessage><Id>staff</Id><Title>Staff</Title><Audience>admins</Audience></ServerMessage>
  <ServerMessage><Id>future</Id><StartUtc>2100-01-01T00:00:00Z</StartUtc></ServerMessage>
  <ServerMessage><Id>expired</Id><EndUtc>2000-01-01T00:00:00Z</EndUtc></ServerMessage>
</Messages>""",
}


def install(folder, archive, mode):
    plugins = folder / "plugins"
    with archive.open("rb") as stream:
        check(hashlib.file_digest(stream, "sha256").hexdigest() == PLUGIN, "plugin checksum")
        stream.seek(0)
        with zipfile.ZipFile(stream) as bundle:
            bundle.extractall(plugins / "Moonbase_3.2.0.0")
    if CONFIG[mode]:
        path = plugins / "configurations"
        path.mkdir()
        (path / "Moonfin.Server.xml").write_text(f"<PluginConfiguration>{CONFIG[mode]}</PluginConfiguration>")


def call(client, path, status=200, method="GET", body=None):
    if path == "Settings/Stream":
        with stream(client, status):
            return
    response = client.request(method, "/Moonfin/" + path, body)
    # Paths, JSON, exception text and headers can all carry private values.
    check(response.status == status, f"{method} HTTP {response.status}, expected {status}")
    return response.data


def absent_features(owner, order):
    call(owner, "Avatars", 404)
    if not owner.bosh:
        call(owner, f"Items/{owner.alpha}/Similar", 404)
        call(owner, "Transcodes/Mine", 404)
        call(owner, "UserRatings/Mine", 404)
        call(owner, order, 404)
        call(owner, order, 404, "POST", [owner.beta, owner.alpha])


def unavailable(owner, mode, order):
    missing = mode not in CONFIG
    for method, path, body in (
        ("GET", "Settings", None),
        ("HEAD", "Settings", None),
        ("POST", "Settings", {"settings": {"global": {}}}),
        ("DELETE", "Settings", None),
        ("GET", "Settings/Resolved/desktop", None),
        ("POST", "Settings/Profile/desktop", {"profile": {"use24HourClock": True}}),
        ("DELETE", "Settings/Profile/desktop", None),
        ("GET", "Settings/Stream", None),
        ("GET", "Messages", None),
    ):
        call(owner, path, 404 if missing else 503, method, body)
    if missing:
        call(owner, "Defaults", 404)
        absent_features(owner, order)
    else:
        check(call(owner, "Defaults") == {}, "disabled defaults")


@contextmanager
def stream(client, status=200):
    with closing(HTTPConnection(LOCAL, client.port, timeout=5)) as conn:
        conn.request("GET", "/Moonfin/Settings/Stream", headers={"Authorization": client.authorization()})
        with conn.getresponse() as response:
            # A regression can turn a refusal into an endless stream. Check status before reading.
            check(response.status == status, "stream status")
            if status == 200:
                check(response.headers.get_content_type() == "text/event-stream", "stream type")
                check(response.readline(128) == b":connected\n" and response.readline(2) == b"\n", "stream greeting")
            yield response, conn.sock


def updated(response, kind="settingsUpdated"):
    line = response.readline(1024)
    check(line.startswith(b"data: ") and json.loads(line[6:]) == {"type": kind}, "event")
    check(response.readline(2) == b"\n", "event boundary")


def save(client, values, mode="merge"):
    return call(client, "Settings", method="POST", body={"settings": {"global": values}, "mergeMode": mode})


def settings(owner, peer, other):
    call(owner, "Settings", 404)
    call(owner, "Settings", 404, "HEAD")
    call(owner, "Settings/Resolved/desktop", 404)
    call(owner, "Settings/Resolved/unknown", 400)
    call(owner, "Settings", 400, "POST", {})
    call(owner, "Settings/Profile/global", 400, "DELETE")
    check(call(owner, "Defaults") == {}, "no defaults")
    with stream(peer) as (events, _), stream(other) as (_, outsider):
        check(save(owner, {"use24HourClock": True})["Created"] is True, "create")
        updated(events)
        check(not select.select([outsider], [], [], 0.5)[0], "cross-account event")
    call(peer, "Settings", 200, "HEAD")
    call(other, "Settings", 404)
    check(save(peer, {"autoplayNextEpisode": False})["Created"] is False, "merge")
    merged = {"use24HourClock": True, "autoplayNextEpisode": False}
    envelope = call(owner, "Settings")
    check(envelope["schemaVersion"] == 2, "schema")
    check_switches(envelope["global"], merged)
    body = {"profile": {"use24HourClock": False}, "clientId": "moonfin-flutter"}
    call(owner, "Settings/Profile/desktop", method="POST", body=body)
    devices = ("desktop", "mobile", "tv")
    for device in ("global", *devices):
        values = call(peer, "Settings/Resolved/" + device)
        check_switches(values, merged | {"use24HourClock": device != "desktop"})
    call(peer, "Settings/Profile/desktop", method="DELETE")
    check_switches(call(owner, "Settings/Resolved/desktop"), merged)
    # Keep all three overrides live at once. Clearing one must not erase
    # the others, even when a different sign-in performs the reset.
    for device in devices:
        call(owner, "Settings/Profile/" + device, method="POST", body=body)
    for i, device in enumerate(devices):
        for target in devices:
            resolved = call(peer, "Settings/Resolved/" + target)
            check_switches(resolved, merged | {"use24HourClock": target in devices[:i]})
        call(peer, "Settings/Profile/" + device, method="DELETE")
        check_switches(call(owner, "Settings/Resolved/" + device), merged)
    save(peer, {"use24HourClock": False}, "replace")
    check_switches(call(owner, "Settings")["global"], {"use24HourClock": False})
    # Never let a browser see even these disposable stand-ins.
    keys = dict.fromkeys(("tmdbApiKey", "mdblistApiKey", "seerrApiKey"), MARKER)
    call(owner, "Settings/Profile/mobile", method="POST", body={"clientId": MARKER, "profile": keys | {"autoplayNextEpisode": True}})
    resolved = call(peer, "Settings/Resolved/mobile")
    if owner.bosh:
        for field in ("tmdbApiKey", "mdblistApiKey"):
            check(resolved.pop(field, None) == MARKER, "personal key sync")
        check_switches(resolved, {"use24HourClock": False, "autoplayNextEpisode": True})
        check_switches(call(peer, "Settings")["mobile"], {"autoplayNextEpisode": True})
    else:
        check(all(resolved.get(key) == value for key, value in keys.items()), "plugin returns personal keys")
    call(other, "Settings/Resolved/mobile", 404)
    call(owner, "Settings", method="DELETE")
    call(peer, "Settings", 404)
    call(peer, "Settings", 404, "HEAD")
    for device in devices:
        call(peer, "Settings/Resolved/" + device, 404)


def rating_scores(rows):
    for row in rows:
        check(type(row["Rating"]) in (int, float) and type(row["Likes"]) is bool, "rating shape")
    return {row["ItemId"]: (row["Rating"], row["Likes"]) for row in rows}


def catalog(owner, peer, other, order):
    ratings = "UserRatings/Mine"
    for item, likes in ((owner.alpha, "true"), (owner.beta, "false")):
        owner.setup("POST", f"/UserItems/{item}/Rating?likes={likes}")
    rows = call(peer, ratings)["Items"]
    expected = {owner.alpha: (10, True), owner.beta: (1, False)}
    check(len(rows) == 2 and rating_scores(rows) == expected, "personal ratings")
    check(call(other, ratings)["Items"] == [], "other ratings")
    owner.setup("DELETE", f"/UserItems/{owner.beta}/Rating")
    check([r["ItemId"] for r in call(peer, ratings)["Items"]] == [owner.alpha], "clear rating")
    check(call(owner, "Collections/" + MISSING + "/Order") == [], "missing collection")
    call(owner, order, 204, "POST", [owner.alpha, "", owner.alpha, MISSING])
    check(call(peer, order) == [owner.alpha, MISSING], "plugin normalizes without checking membership")
    for ids in ([owner.beta, owner.alpha], []):
        call(owner, order, 204, "POST", ids)
        check(call(peer, order) == ids and call(other, order) == [], "personal order")


def avatars(owner, anonymous):
    manifest = call(owner, "Avatars")
    check(manifest["version"] == "1" and len(manifest["avatars"]) == 185, "avatar list")
    path = "/Moonfin/Avatars/" + manifest["avatars"][0]["id"]
    images = []
    for suffix, mime in (("", "image/webp"), ("/Thumb", "image/png"), ("/Base64", "text/plain")):
        result = anonymous.request("GET", path + suffix)
        check(result.status == 200 and result.mime == mime, "avatar type")
        check(result.headers["Cache-Control"] == "public, max-age=31536000, immutable", "avatar cache")
        images.append(result.body)
        call(anonymous, "Avatars/missing" + suffix, 404)
    full, thumb, encoded = images
    check(full[8:12] == b"WEBP" and thumb.startswith(b"\x89PNG") and base64.b64decode(encoded) == full, "avatar")


def sessions(owner, peer, mode):
    logged_out = sign_in(owner, "sign-out")
    if owner.bosh:
        with stream(logged_out) as (events, _):
            logged_out.setup("POST", "/Sessions/Logout")
            save(owner, {"use24HourClock": True})
            check(events.readline(128) == b"", "delivery after logout")
    elif mode == "fresh":
        with stream(logged_out) as (events, _):
            logged_out.setup("POST", "/Sessions/Logout")
            call(logged_out, "Settings/Stream", 401)
            # The upstream subscription survives logout. Never copy this behavior.
            save(owner, {"use24HourClock": True}, "replace")
            updated(events)
    else:
        logged_out.setup("POST", "/Sessions/Logout")
    check(logged_out.request("GET", "/Users/Me").status == 401, "sign-out")
    change = {"CurrentPw": owner.password, "NewPw": secrets.token_urlsafe(24)}
    if owner.bosh:
        with stream(peer) as (events, _):
            owner.setup("POST", "/Users/Password", change)
            save(owner, {"use24HourClock": False})
            check(events.readline(128) == b"", "delivery after password change")
    else:
        owner.setup("POST", "/Users/Password", change)
    for client in (logged_out, peer):
        check(client.request("GET", "/Users/Me").status == 401, "expired session")
        for path in ("Ping", "Settings", "Settings/Stream", "UserRatings/Mine", "Transcodes/Mine", "Messages", "Avatars"):
            mounted = mode in CONFIG or (owner.bosh and path not in ("Messages", "Avatars"))
            call(client, path, 401 if mounted else 404)


async def observe(owner, other, origin, mode, folder):
    async with chrome() as browser:
        if mode in ("defaults", "bosh", "plain"):
            async with await isolated(browser, origin) as ctx:
                await running(ctx, owner, other, origin, mode, folder)
        user, password = await exercise(browser, owner, origin, mode)
        if mode == "bosh":
            await controlled(browser, owner, origin, user, password)
        if mode == "defaults":
            # Restore the initial instead of a photo on the account button.
            await asyncio.to_thread(owner.setup, "DELETE", "/UserImage")
            await asyncio.to_thread(owner.setup, "DELETE", "/Moonfin/Settings")
            await exercise(browser, owner, origin, "minimal")


def compare(root, mode, plugin):
    report("Starting", mode)
    installed = mode in CONFIG
    prepare = (lambda folder: install(folder, plugin, mode)) if installed else None
    with server(root / mode, mode == "bosh", prepare=prepare) as owner:
        owner.login()
        if owner.bosh:
            # Scanning before the transcoder starts can leave both films unprobed.
            wait("transcoder", lambda: owner.setup("GET", "/api/v1/playback/settings").get("transcoder"))
        library(owner, root / "Movies")
        other = member(owner)
        restrict(owner, other)
        check(not other.setup("GET", "/Items?" + MOVIES)["Items"], "restricted library")
        peer = sign_in(owner, "second")
        check(peer.user == owner.user and peer.token != owner.token, "second device")
        collection = owner.setup("POST", f"/Collections?name=Audit&ids={owner.alpha},{owner.beta}")["Id"]
        order = "Collections/" + collection + "/Order"
        anonymous = Client(owner.port, owner.bosh)
        discovered = installed or owner.bosh
        call(anonymous, "Ping", 401 if discovered else 404)
        ping = call(peer, "Ping?profile=desktop", 200 if discovered else 404)
        if installed:
            check(ping["version"] == "3.2.0.0" and ping["installed"] is True, "plugin version")
            check(ping["settingsSyncEnabled"] is (mode != "disabled"), "sync switch")
            check(ping["messagesSupported"] is True and ping["avatarsSupported"] is True, "plugin flags")
            for path in ("Settings", "Settings/Stream", "UserRatings/Mine", order, "Transcodes/Mine",
                         "Messages", "Avatars", f"Items/{owner.alpha}/Similar"):
                call(anonymous, path, 401)
        if mode == "defaults":
            defaults = ping["defaultSettings"]
            check(defaults["use24HourClock"] is True and defaults["autoplayNextEpisode"] is False, "device defaults")
            messages(owner, peer, other, call, stream, updated)
        elif owner.bosh:
            check(ping["installed"] is True and ping["settingsSyncEnabled"] is True, "Bosh discovery")
            check(ping["recommendationsSupported"] is True and "defaultSettings" not in ping, "Bosh features")
            for flag in ("pushSupported", "messagesSupported", "avatarsSupported"):
                check(ping[flag] is False, flag)
            for path in ("Defaults", "Settings", "Settings/Stream", "Settings/Resolved/desktop",
                         "Transcodes/Mine", f"Items/{owner.alpha}/Similar"):
                call(anonymous, path, 401)
            call(owner, "Messages", 404)
            absent_features(owner, order)
            report("Direct Bosh settings")
            settings(owner, peer, other)
            switched = sign_in(other, "second")
            call(switched, "Settings", 404)
            with stream(switched) as (events, _), stream(peer) as (_, previous):
                save(other, {"autoplayNextEpisode": False})
                updated(events)
                check(not select.select([previous], [], [], 0.5)[0], "switched account")
            call(peer, "Settings", 404)
        elif mode == "fresh":
            check(call(owner, "Messages") == {"items": []}, "empty plugin feed")
            report("Settings")
            settings(owner, peer, other)
            report("Catalog")
            catalog(owner, peer, other, order)
            avatars(owner, anonymous)
        else:
            unavailable(owner, mode, order)
        if mode in ("fresh", "bosh"):
            similar_progress.direct(owner, peer, other, root / "Movies")
        if mode == "plain":
            similar_progress.converted(owner, peer, root / "Movies", plugin=False)
        with proxy(root, owner) as origin:
            if mode in ("defaults", "bosh"):
                ratings_order(owner, peer, other, origin, collection)
            asyncio.run(observe(owner, other, origin, mode, root / "Movies"))
            if mode == "defaults":
                asyncio.run(controls(owner, origin))
        sessions(owner, peer, mode)
    if mode == "bosh":
        # Check after shutdown, including flushed logs. Only the outcome is reported.
        folder = root / mode
        check((folder / "bosh.db").is_file(), "settings database")
        for file in [folder / "output", *folder.rglob("*.log"), *folder.glob("bosh.db*")]:
            check(MARKER_BYTES not in file.read_bytes(), "marker retained")
    report("PASS", mode)


def run(plugin, web):
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        # Only the films and static web assets are shared between the five servers.
        unpack(root, web)
        movies(root / "Movies")
        similar_progress.longer_encode(root)
        for mode in ("fresh", "defaults", "disabled", "plain", "bosh"):
            compare(root, mode, plugin)


def main():
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        with open(os.devnull, "w") as quiet, redirect_stdout(quiet), redirect_stderr(quiet):
            run(*map(Path, sys.argv[1:]))
    except Exception as error:
        # Playwright and server exceptions can include credentials and addresses.
        frames = [f for f in traceback.extract_tb(error.__traceback__) if Path(f.filename).stem in
                  ("moonbase", "moonbase_web", "moonbase_messages_avatars", "moonbase_similar_progress",
                   "moonbase_ratings_order", "moonbase_ratings_order_web", "moonbase_switch")]
        report("INCOMPLETE", *(f"{Path(f.filename).stem}:{f.lineno}" for f in frames))
        sys.exit(1)
    report("COMPLETE")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("Usage: python tools/jellyfin/moonbase.py plugin.zip web.tar.gz")
    # Contain the plugin as well as the browser. Proxy settings alone don't block all clients.
    sandbox = "/usr/bin/sandbox-exec"
    if not Path(sandbox).exists():
        sys.exit("Requires the macOS sandbox")
    policy = """(version 1)
(allow default)
(deny network-outbound (remote ip "*:*"))
(allow network-outbound (remote ip "localhost:*"))"""
    archives = [str(Path(arg).resolve()) for arg in sys.argv[1:]]
    os.chdir(Path(__file__).parent)
    with open(os.devnull, "w") as quiet:
        os.dup2(quiet.fileno(), 2)
    os.execv(sandbox, [sandbox, "-p", policy, sys.executable, "-c", "from moonbase import main; main()", *archives])
