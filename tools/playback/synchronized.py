"""Run from the root after building bosh, bosh-transcoder and installing web dependencies.

Use Python Playwright with Chromium and keep network access restricted to
loopback. The fixture has its own library, account and ephemeral server.
"""

import argparse
import asyncio
import math
import statistics
import subprocess
import sys
import time
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from playwright.async_api import async_playwright

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "jellyfin"))
import servers

SESSIONS = "/api/v1/playback/synchronized-sessions"
READ = """() => {
    const v = document.querySelector("video");
    return [performance.timeOrigin + performance.now(), v.currentTime * 1000,
            v.playbackRate, !v.paused && !v.seeking && v.readyState >= 3, window.failed];
}"""


def summarize(samples, seconds, target=None):
    """Account for the whole window. Don't count a paused or missing pair as aligned."""
    gaps = []
    covered = outside = skew = longest = 0
    start = recovered = previous = None
    for i, (elapsed, _, row) in enumerate(samples):
        until = samples[i + 1][0] if i + 1 < len(samples) else seconds
        dt = max(0, min(seconds, until) - elapsed)
        longest = max(longest, dt)
        t = max(x[0] for x in row)
        skew = max(skew, t - min(x[0] for x in row))
        if not all(x[3] for x in row):
            start = previous = None
            continue
        positions = [x[1] + (t - x[0]) * x[2] for x in row]
        gap = max(positions) - min(positions)
        gaps.append(gap)
        covered += dt
        if gap > 20:
            outside += dt
        # Recovery needs a continuous second at the requested place.
        # A missed poll or a stationary playhead breaks the interval.
        if gap > 20 or (
            target is not None
            and any(
                p < target - 100 or p > target + elapsed * 1000 + 100 for p in positions
            )
        ):
            start = previous = None
            continue
        if previous is None or any(
            not 0 < x[0] - old[0] <= 200 or x[1] <= old[1]
            for x, old in zip(row, previous)
        ):
            start = elapsed, row
        previous = row
        if recovered is None and all(
            x[0] - first[0] >= 1000 for x, first in zip(row, start[1])
        ):
            recovered = round(start[0], 3)
    out = {
        "samples": len(gaps),
        "total": len(samples),
        "covered_s": covered,
        "recovered_s": recovered,
        "outside_s": outside,
        "max_skew_ms": skew,
        "max_read_ms": max(r[1] for r in samples),
        "max_interval_s": longest,
    }
    if covered:
        out.update(
            within_pct=100 * (1 - outside / covered),
            median_ms=statistics.median(gaps),
            p95_ms=sorted(gaps)[math.ceil(len(gaps) * 0.95) - 1],
            max_ms=max(gaps),
        )
    return {k: round(v, 4) if isinstance(v, float) else v for k, v in out.items()}


async def trial(browser, client, args):
    origin = f"http://127.0.0.1:{client.port}"
    work = str(uuid.UUID(client.alpha))
    source = await asyncio.to_thread(
        subprocess.check_output,
        ["bun", "build", str(HERE / "receiver.mjs"), "--target", "browser"],
        text=True,
    )

    async def player():
        context = await browser.new_context(service_workers="block")
        name, value = client.cookie.split("=", 1)
        await context.add_cookies([{"name": name, "value": value, "url": origin}])
        page = await context.new_page()
        await page.goto(origin + "/api/v1/time")
        await page.add_script_tag(
            content="import.meta.glob=()=>({});\n" + source, type="module"
        )
        options = {"work": work, "convert": args.hls or args.stall, "stall": args.stall}
        return page, await asyncio.wait_for(
            page.evaluate("opts=>window.openPlayer(opts)", options), 10
        )

    pages, ids = zip(*await asyncio.gather(*(player() for _ in range(3))))
    group = None

    async def counts():
        return await asyncio.gather(*(p.evaluate("window.counts()") for p in pages))

    async def phase(name, seconds, count=2, **params):
        nonlocal group
        samples = []
        start = time.monotonic()
        if name == "start":
            body = {"members": list(ids[:2]), "work": work, "start_ms": 65000}
            group = client.setup("POST", SESSIONS, body)["id"]
        elif name in ("resume", "pause", "seek", "join", "leave"):
            client.setup("POST", f"{SESSIONS}/{group}", dict(action=name, **params))
        for i in range(seconds * 10):
            await asyncio.sleep(max(0, start + i / 10 - time.monotonic()))
            now = time.monotonic()
            row = await asyncio.gather(*(p.evaluate(READ) for p in pages[:count]))
            if any(x[4] for x in row):
                raise RuntimeError("Receiver failed")
            samples.append((now - start, (time.monotonic() - now) * 1000, row))
        await asyncio.sleep(max(0, start + seconds - time.monotonic()))
        print(name, summarize(samples, seconds, params.get("position_ms")), flush=True)

    await phase("start", 6)
    print(
        "encoder counts", client.setup("GET", "/api/v1/activity/server")["transcoder"]
    )
    if args.stall:
        await pages[1].evaluate("window.drain()")
        await pages[1].wait_for_function("window.dry", timeout=90000)
        await phase("dry", 12)
        await pages[1].evaluate("window.refill()")
        await phase("restore", 15)
    else:
        if args.seconds:
            before = await counts()
            await phase("steady", args.seconds)
            print(
                "steady per screen",
                [
                    {k: end[k] - start[k] for k in start}
                    for start, end in zip(before, await counts())
                ],
            )
        for position in (128000, 58000, 202000):
            await phase("pause", 1)
            await phase("resume", 6)
            await phase("seek", 6, position_ms=position)
        await phase("join", 7, 3, target=ids[2])
        await phase("leave", 3, target=ids[2])
    print("total per screen", await counts())
    client.setup("POST", f"{SESSIONS}/{group}", {"action": "stop"})


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chromium", help="Path to a specific Chromium executable")
    parser.add_argument("--seconds", type=int, default=1800)
    parser.add_argument("--hls", action="store_true")
    parser.add_argument("--stall", action="store_true")
    args = parser.parse_args()
    if not 0 <= args.seconds <= 2300:
        parser.error("Use 0–2300 seconds to stay within the sample movie.")
    servers.FILMS = (
        ("Alpha", 2025, "black:s=320x180:r=24", 2400),
        ("Beta", 2026, "blue:s=192x128:r=2", 610),
    )
    with TemporaryDirectory() as temp:
        movies = Path(temp) / "Movies"
        servers.movies(movies)
        async with async_playwright() as pw:
            browser = await pw.chromium.launch(
                executable_path=args.chromium,
                args=[
                    "--disable-background-networking",
                    "--disable-features=MediaRouter,MediaRouterDiscovery",
                    "--autoplay-policy=no-user-gesture-required",
                    "--mute-audio",
                ],
            )
            print(browser.version)
            folder = Path(temp) / "server"
            with servers.server(folder, True) as client:
                client.login()
                servers.wait(
                    "transcoder",
                    lambda: "the transcoder is up" in (folder / "output").read_text(),
                )
                servers.library(client, movies)
                await trial(browser, client, args)
            await browser.close()


if __name__ == "__main__":
    asyncio.run(main())
