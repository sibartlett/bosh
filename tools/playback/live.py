"""Measure a synthetic Live TV group. Run from the root as for synchronized.py.

Build the web client and debug server first. Use Python Playwright, Chromium
and ffmpeg with libx264. No receiver discovery, provider or existing account.
"""

import argparse
import asyncio
import json
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory

from playwright.async_api import Error, async_playwright
from synchronized import SESSIONS, servers, summarize


class Provider(BaseHTTPRequestHandler):
    interrupt = threading.Event()
    requests = 0
    active = 0

    def log_message(self, *args):
        pass

    def do_GET(self):
        self.send_response(200)
        if self.path == "/list.m3u":
            self.send_header("Content-Type", "audio/x-mpegurl")
            self.end_headers()
            text = "#EXTM3U\n"
            for n, name in enumerate(("Meadow", "Coast", "Forest"), 1):
                text += f'#EXTINF:-1 tvg-chno="{n}" group-title="Local",{name}\n'
                text += f"http://127.0.0.1:{self.server.server_port}/{n}.ts\n"
            self.wfile.write(text.encode())
            return
        self.send_header("Content-Type", "video/mp2t")
        self.end_headers()
        Provider.requests += 1
        Provider.active += 1
        with subprocess.Popen(
            [
                "ffmpeg",
                "-hide_banner",
                "-loglevel",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=640x360:r=25",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-g",
                "25",
                "-sc_threshold",
                "0",
                "-c:a",
                "aac",
                "-f",
                "mpegts",
                "pipe:1",
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        ) as process:
            try:
                while data := process.stdout.read(188 * 32):
                    if Provider.interrupt.is_set():
                        Provider.interrupt.clear()
                        break
                    self.wfile.write(data)
            except OSError:
                pass
            finally:
                process.terminate()
                Provider.active -= 1


READ = """() => {
  const v = document.querySelector('video');
  return [performance.timeOrigin + performance.now(), (v?.currentTime ?? 0) * 1000,
          v?.playbackRate ?? 1, !!v && !v.paused && !v.seeking && v.readyState >= 3];
}"""


async def trial(browser, client, feed, steady):
    origin = f"http://127.0.0.1:{client.port}"
    api = client.setup
    api("PUT", "/api/v1/live/settings", {"buffer_minutes": 1})
    api(
        "POST",
        "/api/v1/live/providers",
        {
            "integration": "m3u",
            "name": "Sample",
            "connection_limit": 1,
            "settings": {"address": f"http://127.0.0.1:{feed.server_port}/list.m3u"},
        },
    )
    channels = servers.wait(
        "refresh", lambda: api("GET", "/api/v1/live/channels")["items"]
    )
    pages, ids, origins, windows = [], {}, {}, {}
    events = []
    last_plan = {}

    async def player(ctx=None):
        ctx = ctx or await browser.new_context(service_workers="block")
        name, value = client.cookie.split("=", 1)
        await ctx.add_cookies([{"name": name, "value": value, "url": origin}])
        page = await ctx.new_page()
        pages.append(page)
        windows[page] = {}

        def receive(data):
            msg = json.loads(data)
            if msg["type"] == "announced":
                ids[page] = msg["id"]
            if msg["type"] == "sync" and (live := msg["plan"].get("live")):
                windows[page][live["first"]] = live["origin_ms"]
                plan = msg["plan"]
                state = (plan["mode"], plan["revision"], plan["rate_per_mille"])
                if state != last_plan.get(page):
                    last_plan[page] = state
                    events.append((time.monotonic(), page, state))

        def load(request):
            # Only the actual load establishes zero. A later playlist
            # refresh at this URL must leave the old origin alone.
            name = request.url.rsplit("/", 1)[1]
            if (
                "/live/streams/" in request.url
                and name.startswith("g")
                and name.endswith(".m3u8")
            ):
                first = int(name.split("-")[0][1:])
                origins[page] = windows[page][first]

        page.on("websocket", lambda socket: socket.on("framereceived", receive))
        page.on("request", load)
        await page.goto(origin + "/live")
        async with asyncio.timeout(10):
            while page not in ids:
                await asyncio.sleep(0.05)

    for _ in range(3):
        await player()
    tune = time.monotonic()
    group = api(
        "POST",
        SESSIONS,
        {
            "members": [ids[p] for p in pages[:2]],
            "channel": channels[0]["id"],
        },
    )
    print("tune_s", round(time.monotonic() - tune, 3))
    path = SESSIONS + "/" + group["id"]

    async def control(action, **params):
        return await asyncio.to_thread(api, "POST", path, {"action": action, **params})

    async def sample(name, seconds, count=2, command=None):
        start = time.monotonic()
        action = asyncio.create_task(command) if command else None
        rows = []
        for i in range(seconds * 10):
            await asyncio.sleep(max(0, start + i / 10 - time.monotonic()))
            now = time.monotonic()
            row = await asyncio.gather(*(p.evaluate(READ) for p in pages[:count]))
            for p, reading in zip(pages, row):
                reading[1] += origins.get(p, 0)
            rows.append((now - start, (time.monotonic() - now) * 1000, row))
        if action:
            await action
        # Include readiness and the common release lead separately from
        # recovery once all media elements are actually advancing.
        changed = [
            (t, p, state) for t, p, state in events if t >= start and p in pages[:count]
        ]
        play = [t for t, _, (mode, _, _) in changed if mode == "play"]
        prepared = [t for t, _, (mode, _, _) in changed if mode == "prepare"]
        motion = next(
            (
                dt
                for dt, _, row in rows
                if all(x[3] for x in row)
                and (not prepared or (play and start + dt >= play[0]))
            ),
            None,
        )
        # Recovery starts after the new play plan. In particular, a
        # second in sync before the buffer drained is not a recovery.
        summary = summarize(rows, seconds)
        if prepared:
            released = [r for r in rows if play and start + r[0] >= play[0]]
            summary["recovered_s"] = (
                summarize(released, seconds)["recovered_s"] if released else None
            )
        summary["first_play_s"] = round(play[0] - start, 3) if play else None
        summary["moving_s"] = round(motion, 3) if motion is not None else None
        if motion is not None and summary["recovered_s"] is not None:
            summary["correction_s"] = round(max(0, summary["recovered_s"] - motion), 3)
        summary["holds"] = len(
            {revision for _, _, (mode, revision, _) in changed if mode == "prepare"}
        )
        summary["corrections"] = len(
            [1 for _, _, (mode, _, rate) in changed if mode == "play" and rate != 1000]
        )
        print(name, summary, flush=True)
        return summary

    await sample("start after tune", 8)
    await sample("steady", steady)
    await sample("pause", 3, command=control("pause"))
    await sample("resume", 6, command=control("resume"))
    await sample("seek", 7, command=control("seek", position_ms=5000))
    await sample("live", 7, command=control("live"))
    await sample("rolling", 16)
    await sample("join", 10, 3, control("join", target=ids[pages[2]]))
    print(
        "loaded origins",
        [origins.get(p) for p in pages],
        "source requests",
        Provider.requests,
    )
    assert Provider.requests == 1 and origins[pages[2]] > origins[pages[0]]
    await sample("earliest", 10, 3, control("seek", position_ms=0))
    await control("pause")
    held = api("GET", SESSIONS)[0]["position_ms"]
    await asyncio.sleep(9)
    slid = api("GET", SESSIONS)[0]
    assert slid["mode"] == "pause" and slid["position_ms"] > held
    assert all(
        await asyncio.gather(
            *(p.locator("video").first.evaluate("v=>v.paused") for p in pages)
        )
    )
    print("expired pause", held, slid["position_ms"])
    await sample("live", 6, 3, control("live"))
    await sample("three steady", 15, 3)
    previous = pages.pop()
    await previous.close()
    await sample("disconnect", 4)
    await player(previous.context)
    await sample("rejoin", 9, 3, control("join", target=ids[pages[2]]))

    async def stall():
        release = asyncio.Event()

        async def hold(route):
            await release.wait()
            try:
                await route.continue_()
            except Error as error:
                # The loader can time out and cancel a delayed request.
                if "already handled" not in str(error):
                    raise

        rule = "**/live/streams/**/*.ts"
        await pages[1].route(rule, hold)
        await asyncio.sleep(10)
        release.set()
        await pages[1].unroute(rule)

    stalled = await sample("stall", 19, 3, stall())
    assert stalled["holds"] and stalled["moving_s"] is not None
    Provider.interrupt.set()
    await sample("source restart", 12, 3)
    sessions = api("GET", SESSIONS)
    print(
        "source requests",
        Provider.requests,
        "remaining",
        [len(s["members"]) for s in sessions],
    )
    assert Provider.requests > 1
    if sessions:
        assert len(sessions) == 1 and len(sessions[0]["members"]) == 3
    else:
        # An interruption that breaks the shared output requires a
        # fresh start. No player should keep advancing independently.
        for p in pages:
            await p.locator("video").wait_for(state="detached", timeout=5000)
        print("group stopped after interruption, requesting a new session")
        group = api(
            "POST",
            SESSIONS,
            {
                "members": [ids[p] for p in pages],
                "channel": channels[0]["id"],
            },
        )
        path = SESSIONS + "/" + group["id"]
        await sample("fresh start", 8, 3)
    await sample("change", 14, 3, control("next"))
    assert api("GET", SESSIONS)[0]["work"] != group["work"]
    await control("stop")
    await asyncio.sleep(2)
    assert not api("GET", SESSIONS)
    print("active provider connections", Provider.active)
    assert not Provider.active
    # The same browser can now watch alone. A solo request gets its
    # usual route and never enrolls the other two players.
    await pages[0].goto(origin + f"/live/watch/{channels[0]['id']}?here")
    async with asyncio.timeout(25):
        solo = pages[0].locator("video").first
        while not await solo.evaluate("v=>!v.paused && v.currentTime > 0"):
            await asyncio.sleep(0.1)
    assert not api("GET", SESSIONS)
    print("solo playing", Provider.active)


async def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--chromium")
    parser.add_argument("--steady", type=int, default=30)
    args = parser.parse_args()
    if args.steady < 30:
        parser.error("Allow at least 30 seconds to roll the playlist.")
    with (
        ThreadingHTTPServer(("127.0.0.1", 0), Provider) as feed,
        TemporaryDirectory() as temp,
    ):
        threading.Thread(target=feed.serve_forever, daemon=True).start()
        async with async_playwright() as pw:
            browser = await pw.chromium.launch(
                executable_path=args.chromium,
                args=[
                    "--disable-background-networking",
                    "--disable-features=MediaRouter,MediaRouterDiscovery",
                    "--autoplay-policy=no-user-gesture-required",
                    "--mute-audio",
                    "--disable-component-update",
                    "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
                ],
            )
            print(browser.version)
            folder = Path(temp) / "server"
            with servers.server(folder, True) as client:
                servers.wait(
                    "transcoder",
                    lambda: "the transcoder is up" in (folder / "output").read_text(),
                )
                await trial(browser, client, feed, args.steady)
            await browser.close()
        feed.shutdown()


if __name__ == "__main__":
    asyncio.run(main())
