import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chromium } from "../../site/node_modules/playwright-core/index.mjs";
import { withFixture } from "./fixture.mjs";
import { measure, seedResume, stopMovie } from "./trial.mjs";

// On the tighter link, play through the first boundary without a seek.
const startup = process.argv[2] === "--startup";
const revisit = process.argv[2] === "--revisit";
const buffering = revisit || process.argv[2] === "--buffering";
if (process.argv.length !== (startup || buffering ? 3 : 2))
  throw Error("Usage: node tools/playback/constrained.mjs [--startup|--buffering|--revisit]");

// Browser-local only. Record deliveries including unfinished ranges and aborted segments.
// Keep neither stream addresses nor request headers in the results.
async function network(page, link) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Network.enable");
  if (startup || buffering) await cdp.send("Network.clearBrowserCache");
  if (buffering) await cdp.send("Performance.enable");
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
  cdp.on("Network.loadingFailed", ({ requestId, canceled }) => {
    const record = requests.get(requestId);
    if (record && canceled) record.canceled = true;
  });
  // Bosh counts an unnamed forwarding peer as away. It ignores the header's address.
  if (!link.home) await page.setExtraHTTPHeaders({ "X-Forwarded-For": "192.0.2.1" });
  return {
    transfers,
    async metrics() {
      const { metrics } = await cdp.send("Performance.getMetrics");
      return Object.fromEntries(metrics.map(({ name, value }) => [name, value]));
    },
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

function observe({ seek, target, watch, buffering }) {
  addEventListener(
    seek ? "pointerup" : "click",
    () => {
      const start = performance.now();
      const state = (window.playing = { stalls_ms: [], watch_ms: watch });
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
          if (buffering && state.playing_ms === undefined) {
            v.requestVideoFrameCallback(function frame(_, info) {
              if (signal.aborted) return;
              state.last_frame_ms = Math.round(info.mediaTime * 1000);
              if (state.last_frame_ms >= target + 250)
                state.motion_frame_ms ??= Math.round(info.expectedDisplayTime - start);
              v.requestVideoFrameCallback(frame);
            });
          }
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
          state.moving_ms ??= Math.round(now - start);
          state.size ??= [v.videoWidth, v.videoHeight];
          state.ahead_ms ??= ahead(v, v.currentTime);
          if (v.readyState >= 3 && v.currentTime * 1000 >= target + watch) {
            state.elapsed_ms = Math.round(now - start);
            return;
          }
        }
        if (!signal.aborted) requestAnimationFrame(check);
      });
    },
    { capture: true, once: true },
  );
}

const resumes = {
  Return: { method: "direct", at: 68_000 },
  Continue: { method: "remux", at: 73_500 },
};

async function run({ context, api, works }, link, title, cancel = false) {
  const page = await context.newPage();
  // This Chromium also plays HLS natively. Exercise Bosh's Media Source path.
  await page.addInitScript(() => {
    const native = HTMLMediaElement.prototype.canPlayType;
    HTMLMediaElement.prototype.canPlayType = function (type) {
      return type === "application/vnd.apple.mpegurl" ? "" : native.call(this, type);
    };
  });
  const work = works[title];
  const resume = resumes[title];
  const method = resume?.method ?? title.toLowerCase();
  if (resume) await seedResume(api, work, resume.at);
  const { transfers, limit, metrics } = await network(page, link);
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
  if (cancel) {
    const [response, segment] = await Promise.all([
      page.waitForResponse((r) => r.url().endsWith("/api/v1/play")),
      page.waitForRequest((r) => r.url().endsWith("/0.ts")),
      button.click(),
    ]);
    const { session, method, url } = await response.json();
    assert.equal(method, "remux");
    await page.waitForTimeout(500);
    await stopMovie(page, session, null, page.getByRole("button", { name: /^Cancel/ }));
    await page.waitForTimeout(500);
    assert.equal(segment.failure()?.errorText, "net::ERR_ABORTED");
    assert.equal((await context.request.get(url)).status(), 410);
    assert.equal(await page.locator('video, link[rel="preload"][as="fetch"]').count(), 0);
    assert.deepEqual(errors, []);
    assert.equal(plays, 1);
    assert.ok(transfers.some((t) => t.segment === "0" && t.bytes && t.canceled));
    await page.close();
    return { link, title, cancel, events, transfers };
  }
  const before = buffering && (await metrics());
  const action = async (name, target, color, watch) => {
    const seek = name === "forward" || name === "back";
    if (seek) await page.mouse.move(200, 200);
    const control = seek ? page.locator(".p-bar") : button;
    const box = seek ? await control.boundingBox() : null;
    if (seek) assert.ok(box);
    await page.evaluate(observe, { seek, target, watch, buffering });
    const result = await measure(page, events, control, {
      action: seek ? "seek" : resume ? "resume" : "beforeSeek",
      name,
      target,
      color,
      method,
      expected: work,
      position: box ? { x: (box.width * target) / 90000, y: box.height / 2 } : undefined,
    });
    await page.waitForFunction(() => window.playing.elapsed_ms !== undefined);
    Object.assign(
      result.event,
      await page.evaluate(() => {
        window.observer.abort();
        return window.playing;
      }),
    );
    if (seek && !link.home && !(revisit && name === "back")) assert.equal(result.event.was_buffered_ms, 0);
    if (buffering) {
      assert.ok(result.event.motion_frame_ms > 0);
      assert.ok(Math.abs(result.event.last_frame_ms - target - watch) < 250);
    }
    return result;
  };
  const through = startup || (buffering && !link.home && link.mbps <= 3);
  const watch = buffering ? 10000 : 6000;
  const { answer, event } = resume
    ? await action("resume", resume.at, "blue", 500)
    : await action("start", 0, "red", through ? watch : 750);
  const { chosen, playing, server_choice } = answer.quality;
  assert.equal(chosen, "auto");
  assert.equal(playing, "original");
  if (!resume && !through) {
    await action("forward", 45000, "green", 750);
    await action("back", revisit ? 500 : 22500, "red", watch);
  }
  const after = buffering && (await metrics());
  if (!resume) await page.mouse.move(300, 300);
  await stopMovie(page, answer.session, resume ? { api, work, event } : null);
  assert.deepEqual(errors, []);
  await page.close();
  assert.equal(plays, 1);
  assert.ok(events.every((e) => e.errors.length === 0));
  assert.ok(transfers.some((t) => ["mp4", "ts", "m4s"].includes(t.type) && t.bytes));
  return {
    link,
    title,
    chosen,
    playing,
    server_choice,
    adaptive: answer.adaptive,
    output: answer.output,
    ...(buffering && {
      task_ms: Math.round(1000 * (after.TaskDuration - before.TaskDuration)),
      heap_bytes: after.JSHeapUsedSize,
    }),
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
      const play = async (mbps, title = "Remux", cancel = false) => {
        const link = { home: !mbps, latency_ms: mbps === 8 ? 150 : mbps ? 100 : 0, mbps };
        const sample = await run(setup, link, title, cancel);
        console.error(
          mbps,
          title,
          sample.events.map((e) => [e.moving_ms, e.stalls_ms]),
        );
        samples.push(sample);
      };
      if (revisit) {
        for (let i = 0; i < 3; i++) await play(4);
      } else if (buffering) {
        await play(3, "Remux", true);
        for (let i = 0; i < 3; i++) {
          await play(3);
          await play(4);
          await play(3, "Continue");
        }
        await play(8);
        await play(null);
        await play(3, "Transcode");
        await play(4, "Transcode");
        await play(4, "Direct");
        await play(4, "Return");
        for (let i = 0; i < 3; i++) await play(2.5);
      } else {
        const titles = startup ? ["Remux", "Transcode", "Continue"] : ["Remux", "Transcode", "Direct", "Return"];
        for (const mbps of startup ? [3] : [4, 8, null])
          for (let i = 0; i < 3; i++) for (const title of titles) await play(mbps, title);
      }
    },
    { constrained: true },
  );
  console.log(JSON.stringify({ revision, browser: browser.version(), samples }, null, 2));
} finally {
  await browser.close();
}
