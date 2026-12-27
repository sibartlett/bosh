// First visit to a grid, independent of the worker's cache fill. Run from the repository root.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "../../site/node_modules/playwright-core/index.mjs";
import { addMovies, until, withServer } from "../../tools/benchmark-server.mjs";

async function sample(context, library, movie, fail) {
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const client = await context.newCDPSession(page);
  await client.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: 35,
    downloadThroughput: -1,
    uploadThroughput: -1,
  });
  const grid = async () => {
    const result = await page.waitForFunction((movie) => {
      const poster = document.querySelector(`.poster-grid a[href="${movie}"]`);
      if (!poster?.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return;
      const start = window.openedAt ?? 0;
      const scripts = performance
        .getEntriesByType("resource")
        .filter((r) => r.startTime >= start && r.name.endsWith(".js") && r.transferSize);
      return {
        ms: Math.round(performance.now() - start),
        scripts: scripts.length,
        bytes: scripts.reduce((n, r) => n + r.encodedBodySize, 0),
      };
    }, movie);
    return result.jsonValue();
  };
  if (library) {
    await page.goto("/libraries/" + library, { waitUntil: "commit" });
    const direct = await grid();
    assert.deepEqual(errors, []);
    return direct;
  }
  await page.goto("/", { waitUntil: "commit" });
  await page.locator(`.poster-row a[href="${movie}"]`).first().waitFor();
  const openList = () =>
    page.evaluate(() => {
      window.openedAt = performance.now();
      document.querySelector('.rail-nav a[href="/my-list"]').click();
    });
  if (fail) {
    let blocked = 0;
    await page.route(fail, (route) => {
      blocked++;
      return route.abort();
    });
    await openList();
    await page.getByRole("button", { name: "Reload", exact: true }).waitFor();
    assert.ok(blocked);
    await page.unroute(fail);
    await page.goBack();
    await page.locator(".poster-row a").first().waitFor();
  }
  await openList();
  const list = await grid();
  await page.goBack();
  await page.locator(".poster-row a").first().waitFor();
  assert.deepEqual(errors, []);
  return list;
}

const browser = await chromium.launch();
const folder = mkdtempSync(join(tmpdir(), "bosh-grids-"));
try {
  await withServer(browser, folder, async ({ context, api, origin }) => {
    const root = join(folder, "movies");
    mkdirSync(root);
    execFileSync("ffmpeg", [
      "-nostdin",
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      "testsrc2=size=320x180",
      "-frames:v",
      "1",
      join(root, "Film.mp4"),
    ]);
    const library = await addMovies(api, "Movies", root);
    const movie = await until(
      async () => (await api("home")).rows.find((r) => r.kind === "recently_added")?.items[0]?.id,
    );
    const path = "/works/" + movie;
    await api("works/" + movie + "/my-list", { listed: true }, "PUT");
    const cookies = await context.cookies();
    const run = async (id, fail) => {
      const fresh = await browser.newContext({ baseURL: origin, locale: "en-US", serviceWorkers: "block" });
      fresh.setDefaultTimeout(10000);
      try {
        await fresh.addCookies(cookies);
        return await sample(fresh, id, path, fail);
      } finally {
        await fresh.close();
      }
    };
    const samples = [];
    for (let i = 0; i < 9; i++) samples.push({ list: await run(), direct: await run(library.id) });
    await run(null, "**/MyListPage-*.js");
    if (process.argv[2]) await run(null, process.argv[2]);
    console.log(JSON.stringify({ browser: browser.version(), samples }, null, 2));
  });
} finally {
  await browser.close();
  rmSync(folder, { recursive: true, force: true });
}
