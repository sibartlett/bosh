// Cold, worker-controlled and offline openings of the same production client.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { createServer, request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "../site/node_modules/playwright-core/index.mjs";
import { initialScripts } from "../web/scripts/initial-js.mjs";
import { addMovies, until, withServer } from "./benchmark-server.mjs";

const delay = 35;
const scripts = initialScripts("web/dist");

async function prepare(folder, api) {
  const root = join(folder, "movies");
  mkdirSync(root);
  const generate = (filter, file) =>
    execFileSync("ffmpeg", [
      "-nostdin",
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      filter,
      "-frames:v",
      "1",
      join(root, file),
    ]);
  for (let i = 1; i <= 8; i++) {
    const name = "Film " + i;
    generate("testsrc2=size=320x180,hue=h=" + i * 40, name + ".mp4");
    generate("testsrc2=size=480x720,hue=h=" + i * 40, name + "-poster.jpg");
    generate("testsrc2=size=1280x720,hue=h=" + i * 40, name + "-fanart.jpg");
  }
  assert.equal((await api("me")).profile.downloads, true);
  await addMovies(api, "Movies", root);
  return until(async () => {
    const { rows, featured } = await api("home");
    const titles = rows.find((row) => row.kind === "recently_added")?.items ?? [];
    if (titles.length === 8 && titles.every((item) => item.poster) && featured?.[0]?.work.backdrop)
      return titles.map((item) => "/works/" + item.id);
  });
}

// Delay the worker's requests too. Browser page routing would disable HTTP caching.
function proxyFor(origin) {
  return createServer((req, res) => {
    const timer = setTimeout(() => {
      const upstream = request(origin, { path: req.url, method: req.method, headers: req.headers }, (answer) => {
        res.writeHead(answer.statusCode, answer.headers);
        answer.pipe(res);
      });
      upstream.on("error", () => res.destroy());
      res.on("close", () => upstream.destroy());
      req.pipe(upstream);
    }, delay);
    res.on("close", () => clearTimeout(timer));
  });
}

async function online(context, url, titles, cold, interrupt = false) {
  const page = await context.newPage();
  const errors = [];
  let serverReads = 0;
  page.on("request", (r) => {
    if (new URL(r.url()).pathname === "/api/v1/server") serverReads++;
  });
  page.on("pageerror", (e) => errors.push(e.message));
  await page.addInitScript((interrupt) => {
    // Keep the first tab from reaching idle time before the network goes.
    if (interrupt) window.requestIdleCallback = () => 1;
    navigator.serviceWorker.ready.then(() => (window.readyAt = performance.now()));
    const visible = (el) => el?.checkVisibility({ visibilityProperty: true, opacityProperty: true });
    const watch = () => {
      const card = document.querySelector(".poster-row a");
      const button = document.querySelector('button[aria-label="User menu for Viewer"]');
      if (visible(card) && visible(button)) window.homeAt ??= performance.now();
      if (visible(document.querySelector('[role="dialog"][aria-label="User menu"]')))
        window.menuAt ??= performance.now();
      const loaded = (img) => visible(img) && img.complete && img.naturalWidth;
      if (loaded(document.querySelector(".feature-hero img")) && loaded(document.querySelector(".poster-row img")))
        window.artAt ??= performance.now();
      if (!window.menuAt || (!interrupt && !window.artAt)) requestAnimationFrame(watch);
    };
    requestAnimationFrame(watch);
  }, interrupt);
  await page.goto(url, { waitUntil: "commit" });
  const button = await page.waitForFunction(() => {
    if (!window.homeAt) return false;
    const { x, y, width, height } = document
      .querySelector('button[aria-label="User menu for Viewer"]')
      .getBoundingClientRect();
    return { x: x + width / 2, y: y + height / 2 };
  });
  const { x, y } = await button.jsonValue();
  await page.touchscreen.tap(x, y);
  if (interrupt) {
    await page.waitForFunction(() => window.menuAt);
    const when = await page.evaluate(() => ({
      at: performance.now(),
      installed: !!window.readyAt,
      requested: performance
        .getEntriesByType("resource")
        .some((r) => r.name.includes("/DownloadsPage-") && r.name.endsWith(".js")),
    }));
    await context.setOffline(true);
    await page.getByText("Nothing downloaded yet.", { exact: true }).waitFor({ timeout: 25000 });
    assert.equal(new URL(page.url()).pathname, "/downloads");
    assert.deepEqual(errors, []);
    return when;
  }
  await page.waitForFunction((cold) => {
    if (!window.menuAt || !window.artAt || !window.readyAt) return false;
    const resources = performance.getEntriesByType("resource");
    if (cold && !resources.some((r) => r.name.includes("/DownloadsPage-") && r.name.endsWith(".js"))) return false;
    return ["/home", "/libraries", "/downloads"].every((path) => resources.some((r) => r.name.endsWith(path)));
  }, cold);
  assert.deepEqual(await page.locator(".poster-row a").evaluateAll((links) => links.map((a) => a.pathname)), titles);
  const result = await page.evaluate(
    (named) => {
      const resources = performance.getEntriesByType("resource");
      // Kept rows can still show when a refresh fails.
      for (const entry of resources) {
        const path = new URL(entry.name).pathname;
        if (/^\/api\/v1\/(home|libraries|devices\/[^/]+\/downloads)$/.test(path) && entry.responseStatus !== 200)
          throw Error(path + " returned " + entry.responseStatus);
      }
      const extra = resources.filter((r) => r.name.endsWith(".js") && !named.includes(new URL(r.name).pathname));
      return {
        controlled: !!navigator.serviceWorker.controller,
        home: window.homeAt,
        menu: window.menuAt,
        art: window.artAt,
        worker: window.readyAt,
        homeAnswer: resources.find((r) => r.name.endsWith("/api/v1/home")).responseEnd,
        librariesAnswer: resources.find((r) => r.name.endsWith("/api/v1/libraries")).responseEnd,
        earlyScripts: extra.filter((r) => r.startTime < window.homeAt).length,
        downloads: extra.find((r) => r.name.includes("/DownloadsPage-") && r.name.endsWith(".js"))?.startTime,
      };
    },
    [...scripts.keys()],
  );
  assert.equal(result.controlled, !cold);
  assert.deepEqual(errors, []);
  await page.close();
  return { ...result, serverReads };
}

async function sample(browser, url, cookies, titles, interrupt = false) {
  const context = await browser.newContext({
    locale: "en-US",
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  context.setDefaultTimeout(12000);
  try {
    await context.addCookies(cookies);
    const cold = await online(context, url, titles, true, interrupt);
    if (interrupt) return cold;
    const worker = context.serviceWorkers()[0];
    const files = await worker.evaluate(async () => {
      const names = (await caches.keys()).filter((name) => name.startsWith("bosh-build-"));
      if (names.length !== 1) return [];
      return (await (await caches.open(names[0])).keys()).map((r) => new URL(r.url).pathname);
    });
    assert.ok(files.some((path) => path.includes("/OfflinePlayer-")));
    assert.ok(files.some((path) => path.includes("/DownloadsPage-")));
    assert.ok(!files.some((path) => path.startsWith("/api/")));
    const warm = await online(context, url, titles, false);
    await context.setOffline(true);
    const page = await context.newPage();
    await page.goto(url, { waitUntil: "commit" });
    const offline = await page.waitForFunction(
      () =>
        document.documentElement.hasAttribute("data-offline") &&
        location.pathname === "/downloads" &&
        document.querySelector("main")?.innerText.includes("Nothing downloaded yet.") &&
        performance.now(),
    );
    return { cold, warm, offline: await offline.jsonValue(), cached: files.length };
  } finally {
    await context.close();
  }
}

const browser = await chromium.launch();
const folder = mkdtempSync(join(tmpdir(), "bosh-home-"));
try {
  await withServer(browser, folder, async ({ context, api, origin }) => {
    const titles = await prepare(folder, api);
    const proxy = proxyFor(origin);
    proxy.listen(0, "127.0.0.1");
    await once(proxy, "listening");
    try {
      const url = "http://127.0.0.1:" + proxy.address().port;
      const cookies = await context.cookies();
      const samples = [];
      for (let i = 0; i < 9; i++) samples.push(await sample(browser, url, cookies, titles));
      const interrupted = await sample(browser, url, cookies, titles, true);
      console.log(
        JSON.stringify(
          {
            revision: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(),
            browser: browser.version(),
            delay,
            bytes: [...scripts.values()].reduce((a, b) => a + b),
            samples,
            interrupted,
          },
          (_, v) => (typeof v === "number" ? Math.round(v * 10) / 10 : v),
          2,
        ),
      );
    } finally {
      proxy.close();
      proxy.closeAllConnections();
    }
  });
} finally {
  rmSync(folder, { recursive: true, force: true });
  await browser.close();
}
