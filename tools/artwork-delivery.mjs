// Run with a production client and a loopback server. See the artwork delivery report.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "../site/node_modules/playwright-core/index.mjs";
import { addMovies, until, withServer } from "./benchmark-server.mjs";

const count = 12;

async function scan(folder, api) {
  const root = join(folder, "movies");
  mkdirSync(root);
  const generate = (filter, frames, file) =>
    execFileSync("ffmpeg", ["-nostdin", "-v", "error", "-f", "lavfi", "-i", filter, "-frames:v", String(frames), file]);
  generate("testsrc2=size=160x90", 1, join(folder, "clip.mp4"));
  generate("testsrc2=size=1000x1500,hue=h=n*23", count, join(root, "Film%03d-poster.jpg"));
  // Number the free box so that every clip has a different fingerprint.
  const clip = Buffer.concat([readFileSync(join(folder, "clip.mp4")), Buffer.from("0000000c6672656500000000", "hex")]);
  for (let i = 1; i <= count; i++) {
    clip.writeUInt32BE(i, clip.length - 4);
    writeFileSync(join(root, "Film" + String(i).padStart(3, "0") + ".mp4"), clip);
  }
  const { id } = await addMovies(api, "Movies", root);
  const path = "libraries/" + id;
  const cards = await until(async () => {
    const { items } = await api(path + "/works");
    if (items.length === count && items.every((item) => item.poster)) return items.map((item) => item.poster);
  });
  assert.equal(new Set(cards.map((c) => c.hash)).size, count);
  for (const card of cards) {
    assert.match(card.hash, /^[a-f0-9]{64}$/);
    assert.deepEqual([card.width, card.height], [1000, 1500]);
    card.url = card.address + "&width=480";
    card.file = join(folder, "data", "cache", "pictures", card.hash.slice(0, 2), card.hash + "-w480-q90-b0-a");
  }
  await until(() => cards.every((card) => existsSync(card.file)));
  const digest = createHash("sha256");
  for (const card of cards) {
    card.reference = readFileSync(card.file);
    digest.update(card.reference);
  }
  console.error("Prepared JPEGs", digest.digest("hex"));
  return { path: "/" + path, cards };
}

function usage(pid) {
  const [time, rss] = execFileSync("ps", ["-p", String(pid), "-o", "time=,rss="], { encoding: "utf8" })
    .trim()
    .split(/\s+/);
  const seconds = time.split(":").reduce((total, part) => total * 60 + Number(part), 0);
  assert.ok(seconds >= 0 && Number(rss) > 0);
  return { cpu: Math.round(seconds * 1000), rss: Number(rss) };
}

// Observe the actual image paint without requesting a decode or disabling HTTP caching.
function observe() {
  const painted = new Map();
  const visible = new Map();
  new PerformanceObserver((list) => {
    for (const e of list.getEntries())
      if (e.renderTime && e.intersectionRect.width && e.intersectionRect.height) painted.set(e.element, e.renderTime);
  }).observe({ type: "element", buffered: true });
  new MutationObserver(() => {
    for (const img of document.querySelectorAll(".poster-grid img:not([elementtiming])"))
      img.setAttribute("elementtiming", "poster");
  }).observe(document, { subtree: true, childList: true });
  window.posters = () =>
    [...document.querySelectorAll(".poster-grid img")].map((img) => {
      const loaded =
        img.complete &&
        img.naturalWidth > 0 &&
        img.classList.contains("loaded") &&
        img.checkVisibility({ opacityProperty: true, visibilityProperty: true });
      if (loaded && !visible.has(img)) visible.set(img, performance.now());
      return {
        url: img.currentSrc,
        painted: painted.get(img),
        loaded,
        onset: visible.get(img),
      };
    });
}

async function visit(client, origin, path, cards, pid, state) {
  const page = await client.newPage();
  const errors = [];
  page.on("pageerror", (err) => errors.push(err.message));
  await page.addInitScript(observe);
  const cdp = await client.newCDPSession(page);
  await cdp.send("Performance.enable");
  const decode = [];
  cdp.on("Tracing.dataCollected", ({ value }) => {
    for (const event of value) if (event.name === "Decode Image" && event.dur) decode.push(event.dur);
  });
  await cdp.send("Tracing.start", { categories: "disabled-by-default-devtools.timeline" });
  const before = usage(pid);
  await page.goto(origin + path, { waitUntil: "commit" });
  await page.waitForFunction(
    (n) => {
      const posters = window.posters();
      return posters.length === n && posters.every((p) => p.painted && p.loaded);
    },
    count,
    { timeout: 10000 },
  );
  const after = usage(pid);
  const { metrics } = await cdp.send("Performance.getMetrics");
  const complete = once(cdp, "Tracing.tracingComplete");
  await cdp.send("Tracing.end");
  const [trace] = await complete;
  assert.ok(!trace.dataLossOccurred);
  const { originTime, resources } = await page.evaluate(() => {
    const entries = performance.getEntriesByType("resource").filter((e) => e.name.includes("/artwork/poster?"));
    const posters = new Map(window.posters().map((p) => [p.url, p]));
    const resources = entries.map(
      ({ name, startTime, requestStart, responseStart, responseEnd, encodedBodySize, transferSize }) => ({
        url: name.slice(location.origin.length),
        startTime,
        requestStart,
        responseStart,
        responseEnd,
        encodedBodySize,
        transferSize,
        paint: posters.get(name)?.painted,
        onset: posters.get(name)?.onset,
      }),
    );
    return { originTime: performance.timeOrigin, resources };
  });
  assert.deepEqual(errors, []);
  assert.equal(resources.length, count);
  for (const card of cards) {
    const entry = resources.find((r) => r.url === card.url);
    assert.ok(entry?.paint && entry.onset);
    assert.equal(entry.encodedBodySize, card.reference.length);
    assert.equal(entry.transferSize === 0, state === "repeat");
    assert.ok(readFileSync(card.file).equals(card.reference));
    // The server stamps each new variant just before handing it to the cache writer.
    if (state === "cold") entry.write = statSync(card.file).mtimeMs - originTime;
    delete entry.url;
  }
  await page.close();
  const metric = (name) => metrics.find((m) => m.name === name).value;
  console.log(
    JSON.stringify({
      state,
      cpu: after.cpu - before.cpu,
      rss: after.rss,
      task: metric("TaskDuration") * 1000,
      heap: metric("JSHeapUsedSize"),
      decode,
      resources,
    }),
  );
}

// Independent authenticated HTTP requests. A browser can combine identical image URLs.
async function burst({ context, pid }, cards, same) {
  const requests = same ? cards.map(() => cards[0]) : cards;
  for (const card of new Set(requests)) unlinkSync(card.file);
  const before = usage(pid);
  const start = performance.now();
  const times = await Promise.all(
    requests.map(async (card) => {
      const response = await context.request.get(card.url);
      const bytes = await response.body();
      const ms = performance.now() - start;
      assert.equal(response.status(), 200);
      assert.equal(response.headers()["content-type"], "image/jpeg");
      assert.equal(response.headers()["cache-control"], "private, max-age=31536000, immutable");
      assert.ok(bytes.equals(card.reference));
      await response.dispose();
      return ms;
    }),
  );
  const after = usage(pid);
  console.log(
    JSON.stringify({ state: same ? "same" : "distinct", cpu: after.cpu - before.cpu, rss: after.rss, times }),
  );
}

// Check conditional requests on the server directly, outside the timed visits.
async function checkAccess({ context, api }, card) {
  const stale = await context.request.get(card.url.replace(card.hash, "old"));
  assert.equal(stale.status(), 200);
  assert.ok((await stale.body()).equals(card.reference));
  assert.equal(stale.headers()["cache-control"], "private, no-cache");
  const headers = { "If-None-Match": stale.headers().etag };
  assert.equal((await context.request.get(card.url, { headers })).status(), 304);
  const { id } = await api("account/profiles", { name: "Restricted" });
  await api("profiles/" + id + "/limits", { libraries: [] }, "PUT");
  await api("auth/switch", { profile: id });
  for (const options of [{}, { headers }]) {
    const denied = await context.request.get(card.url, options);
    assert.equal(denied.status(), 404);
    assert.equal(denied.headers()["cache-control"], "no-store");
  }
}

const rounds = Number(process.argv[2] ?? 10);
assert.ok(Number.isSafeInteger(rounds) && rounds > 0);
const folder = mkdtempSync(join(tmpdir(), "bosh-art-"));
let browser;
try {
  browser = await chromium.launch();
  console.error("Chromium", browser.version());
  await withServer(browser, folder, async (server) => {
    const { api, context, origin, pid } = server;
    const { cards, path } = await scan(folder, api);
    const storageState = await context.storageState();
    for (let i = 0; i < rounds; i++) {
      for (const card of cards) unlinkSync(card.file);
      for (const state of ["cold", "prepared"]) {
        const client = await browser.newContext({
          storageState,
          serviceWorkers: "block",
          locale: "en-US",
          viewport: { width: 1536, height: 1100 },
          deviceScaleFactor: 2,
        });
        try {
          await visit(client, origin, path, cards, pid, state);
          if (state === "prepared") await visit(client, origin, path, cards, pid, "repeat");
        } finally {
          await client.close();
        }
      }
      await burst(server, cards, true);
      await burst(server, cards, false);
    }
    await checkAccess(server, cards[0]);
  });
} finally {
  await browser?.close();
  rmSync(folder, { recursive: true, force: true });
}
