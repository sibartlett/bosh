import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chromium } from "../../site/node_modules/playwright-core/index.mjs";
import { withFixture } from "./fixture.mjs";
import { measure, seedResume, stopMovie } from "./trial.mjs";

// On the tighter link, play through the first boundary without a seek.
const startup = process.argv[2] === "--startup";
if (process.argv.length !== (startup ? 3 : 2)) throw Error("Usage: node tools/playback/constrained.mjs [--startup]");

// Browser-local only. Record deliveries including unfinished ranges and aborted segments.
// Keep neither stream addresses nor request headers in the results.
async function network(page, link) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Network.enable");
  if (startup) await cdp.send("Network.clearBrowserCache");
  const requests = new Map();
  const transfers = [];
  let start;
  const ms = (at) => Math.round((at - start) * 1000);
  cdp.on("Network.requestWillBeSent", ({ requestId, request, timestamp }) => {
    const path = new URL(request.url).pathname;
    if (path === "/api/v1/play") {
      start ??= timestamp;
      assert.equal(!!request.headers["X-Forwarded-For"], !link.home);
    }
    if (!start || !(/\/streams\/.*\.(mp4|ts|m4s|m3u8)$/.test(path) || /\/hls-.*\.js$/.test(path))) return;
    const record = { type: path.split(".").pop(), start: ms(timestamp), bytes: 0 };
    const segment = path.match(/\/((?:v\d+-)?\d+)\.(?:ts|m4s)$/);
    if (segment) record.segment = segment[1];
    requests.set(requestId, record);
    transfers.push(record);
  });
  cdp.on("Network.responseReceived", ({ requestId, timestamp }) => {
    const record = requests.get(requestId);
    if (record) record.headers = ms(timestamp);
  });
  cdp.on("Network.dataReceived", ({ requestId, dataLength, timestamp }) => {
    const record = requests.get(requestId);
    if (!record || !dataLength) return;
    record.first ??= ms(timestamp);
    record.last = ms(timestamp);
    record.bytes += dataLength;
  });
  // Bosh counts an unnamed forwarding peer as away. It ignores the header's address.
  if (!link.home) await page.setExtraHTTPHeaders({ "X-Forwarded-For": "192.0.2.1" });
  return {
    transfers,
    async limit() {
      if (link.mbps)
        await cdp.send("Network.emulateNetworkConditions", {
          offline: false,
          latency: link.latency_ms,
          downloadThroughput: link.mbps * 125000,
          uploadThroughput: -1,
        });
    },
  };
}

function observe({ seek, target }) {
  addEventListener(
    seek ? "pointerup" : "click",
    () => {
      const start = performance.now();
      const state = (window.playing = { stalls_ms: [] });
      const signal = (window.observer = new AbortController()).signal;
      let waiting;
      const ahead = (v, time) => {
        const ranges = v.buffered;
        for (let i = 0; i < ranges.length; i++) {
          if (ranges.start(i) <= time && time < ranges.end(i)) return Math.round(1000 * (ranges.end(i) - time));
        }
        return 0;
      };
      if (seek) state.was_buffered_ms = ahead(document.querySelector("video"), target / 1000);
      document.addEventListener(
        "playing",
        ({ target: v }) => {
          if (!(v instanceof HTMLVideoElement)) return;
          const now = performance.now();
          state.playing_ms ??= Math.round(now - start);
          state.buffer_ms ??= ahead(v, v.currentTime);
          if (waiting !== undefined) state.stalls_ms.push(Math.round(now - waiting));
          waiting = undefined;
        },
        { capture: true, signal },
      );
      document.addEventListener(
        "waiting",
        ({ target: v }) => {
          if (v instanceof HTMLVideoElement && state.playing_ms !== undefined && !v.seeking && !v.paused)
            waiting ??= performance.now();
        },
        { capture: true, signal },
      );
      requestAnimationFrame(function check(now) {
        const v = document.querySelector("video");
        if (v && state.playing_ms !== undefined && !v.paused && !v.seeking && v.currentTime * 1000 >= target + 250) {
          state.moving_ms = Math.round(now - start);
          state.size = [v.videoWidth, v.videoHeight];
          state.ahead_ms = ahead(v, v.currentTime);
          return;
        }
        if (!signal.aborted) requestAnimationFrame(check);
      });
    },
    { capture: true, once: true },
  );
}

async function run({ context, api, works }, link, title) {
  const page = await context.newPage();
  // This Chromium also plays HLS natively. Exercise Bosh's Media Source path.
  await page.addInitScript(() => {
    const native = HTMLMediaElement.prototype.canPlayType;
    HTMLMediaElement.prototype.canPlayType = function (type) {
      return type === "application/vnd.apple.mpegurl" ? "" : native.call(this, type);
    };
  });
  const work = works[title];
  const resume = title === "Return" || title === "Continue";
  const method = title === "Continue" ? "remux" : title === "Return" ? "direct" : title.toLowerCase();
  const resumeAt = title === "Continue" ? 73_500 : 68_000;
  if (resume) await seedResume(api, work, resumeAt);
  const { transfers, limit } = await network(page, link);
  const me = page.waitForResponse((r) => r.url().endsWith("/api/v1/me"));
  await page.goto("/works/" + work.id);
  assert.equal((await (await me).json()).server.home, link.home);
  const button = page.getByRole("button", { name: resume ? "Resume" : "Play", exact: true });
  await button.waitFor();
  await page.waitForTimeout(500);
  await limit();
  const events = [];
  const errors = [];
  page.on("pageerror", () => errors.push("page"));
  page.on("requestfailed", (r) => {
    if (r.failure()?.errorText !== "net::ERR_ABORTED") errors.push("network");
  });
  page.on("response", (r) => {
    if (r.status() >= 400) errors.push(r.status());
  });
  let plays = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/play")) plays++;
  });
  const action = async (name, target, color, watch) => {
    const seek = name === "forward" || name === "back";
    if (seek) await page.mouse.move(200, 200);
    const control = seek ? page.locator(".p-bar") : button;
    const box = seek ? await control.boundingBox() : null;
    if (seek) assert.ok(box);
    await page.evaluate(observe, { seek, target });
    const result = await measure(page, events, control, {
      action: seek ? "seek" : resume ? "resume" : "beforeSeek",
      name,
      target,
      color,
      method,
      expected: work,
      position: box ? { x: (box.width * target) / 90000, y: box.height / 2 } : undefined,
    });
    await page.waitForFunction((end) => {
      const v = document.querySelector("video");
      return (
        window.playing.moving_ms !== undefined &&
        !v.seeking &&
        !v.paused &&
        v.readyState >= 3 &&
        v.currentTime * 1000 >= end
      );
    }, target + watch);
    Object.assign(
      result.event,
      await page.evaluate(() => {
        window.observer.abort();
        return window.playing;
      }),
    );
    return result;
  };
  const { answer, event } = resume
    ? await action("resume", resumeAt, "blue", 500)
    : await action("start", 0, "red", startup ? 6000 : 750);
  const { chosen, playing, server_choice } = answer.quality;
  assert.equal(chosen, "auto");
  assert.equal(playing, "original");
  if (!resume && !startup) {
    await action("forward", 45000, "green", 750);
    await action("back", 22500, "red", 6000);
  }
  if (!resume) await page.mouse.move(300, 300);
  await stopMovie(page, answer.session, resume ? { api, work, event } : null);
  assert.deepEqual(errors, []);
  await page.close();
  assert.equal(plays, 1);
  assert.ok(events.every((e) => e.errors.length === 0));
  if (!link.home && !resume) assert.ok(events.slice(1).every((e) => e.was_buffered_ms === 0));
  assert.ok(transfers.some((t) => ["mp4", "ts", "m4s"].includes(t.type) && t.bytes));
  return {
    link,
    title,
    chosen,
    playing,
    server_choice,
    adaptive: answer.adaptive,
    output: answer.output,
    events,
    transfers,
  };
}

const revision = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
const browser = await chromium.launch();
const samples = [];
try {
  await withFixture(
    browser,
    async (setup) => {
      const titles = startup ? ["Remux", "Transcode", "Continue"] : ["Remux", "Transcode", "Direct", "Return"];
      const links = startup
        ? [{ home: false, latency_ms: 100, mbps: 3 }]
        : [
            { home: false, latency_ms: 100, mbps: 4 },
            { home: false, latency_ms: 150, mbps: 8 },
            { home: true, latency_ms: 0, mbps: null },
          ];
      for (const link of links) {
        for (let i = 0; i < 3; i++)
          for (const title of titles) {
            const sample = await run(setup, link, title);
            console.error(
              link.mbps,
              title,
              sample.events.map((e) => e.moving_ms),
            );
            samples.push(sample);
          }
      }
    },
    { constrained: true },
  );
  console.log(JSON.stringify({ revision, browser: browser.version(), samples }, null, 2));
} finally {
  await browser.close();
}
