// Search the production client and a temporary loopback server. Run from the repository root.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { chromium } from "../site/node_modules/playwright-core/index.mjs";
import { addMovies, until, withServer } from "./benchmark-server.mjs";

const libraries = 24;

async function fixture(folder, api) {
  for (let i = 0; i < libraries; i++) {
    const name = "Shelf " + String.fromCharCode(65 + i);
    const root = join(folder, name);
    mkdirSync(root);
    // Different pictures so the scanner keeps each as a separate movie.
    execFileSync("ffmpeg", [
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      "testsrc2=size=160x90,hue=h=" + i * 15,
      "-frames:v",
      "1",
      join(root, "Zenith " + name + ".mp4"),
    ]);
    const { id } = await addMovies(api, name, root);
    await api("libraries/" + id + "/collections", { title: "Zenith collection " + name });
  }
  await api("playlists", { title: "Zenith playlist" });
  const { items } = await api("libraries");
  assert.equal(items.length, libraries);
  await until(async () => {
    const works = await Promise.all(items.map(({ id }) => api("libraries/" + id + "/works")));
    return works.every((page) => page.items.length === 1);
  });
}

async function measure({ context, api }, folder) {
  await fixture(folder, api);
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const requests = [];
  const obsolete = (req) => new URL(req.url()).searchParams.get("q") === "zenith s";
  const path = (req) => new URL(req.url()).pathname;
  page.on("request", (req) => {
    if (/^\/api\/v1\/(search|playlists|libraries\/[^/]+\/collections|search\/collections)$/.test(path(req)))
      requests.push(req);
  });
  const field = page.locator("#catalog-search");
  await page.goto("/search");
  await page
    .locator(".browse-links a")
    .nth(libraries - 1)
    .waitFor();
  async function sample(query, expected = 2 * libraries + 1 + " matches") {
    const start = requests.length;
    await field.evaluate((input, text) => {
      window.elapsed = new Promise((resolve) => {
        input.addEventListener(
          "input",
          () => {
            const start = performance.now();
            const observer = new MutationObserver(() => {
              const result = document.querySelector(".search .result-count") ?? document.querySelector("main h1");
              if (result?.textContent !== text) return;
              observer.disconnect();
              resolve(Math.round(performance.now() - start));
            });
            observer.observe(document.body, { childList: true, subtree: true, characterData: true });
          },
          { once: true },
        );
      });
    }, expected);
    await field.fill(query);
    await page
      .getByText(expected, { exact: true })
      .waitFor({ timeout: 6000 })
      .catch(async (err) => {
        console.error((await page.locator("main").innerText()).slice(0, 320));
        throw err;
      });
    const ms = await page.evaluate(() => window.elapsed);
    const sent = requests.slice(start).filter((req) => !obsolete(req));
    return {
      ms,
      search: sent.filter((req) => path(req).endsWith("/search")).length,
      collections: sent.filter((req) => path(req).endsWith("/collections")).length,
      playlists: sent.filter((req) => path(req).endsWith("/playlists")).length,
    };
  }
  const cold = await sample("zenith");
  const warm = [];
  for (const query of ["zenit", "zeni", "zen", "ze", "z"]) {
    await field.fill("");
    await page.locator(".browse-links").waitFor();
    warm.push(await sample(query));
  }
  const empty = await sample("xyzwv", "No matches for “xyzwv”");
  const cached = await sample("zenith");
  const apiMs = await page.evaluate(async (libraries) => {
    const times = [];
    for (let i = 0; i < 40; i++) {
      const start = performance.now();
      const response = await fetch("/api/v1/search?q=zenith", { cache: "no-store" });
      const result = await response.json();
      times.push(Number((performance.now() - start).toFixed(1)));
      if (result.titles.length !== libraries) throw Error("Missing titles");
    }
    return times;
  }, libraries);

  // Let a prefix outlive the next keystrokes, even on loopback.
  await page.route("**/api/v1/**", async (route) => {
    if (obsolete(route.request())) await delay(700);
    await route.continue();
  });
  const prefix = page.waitForRequest((req) => obsolete(req) && path(req).endsWith("/collections"));
  await field.fill("zenith s");
  await prefix;
  const typing = await sample("zenith sh", 2 * libraries + " matches");
  await delay(800);
  assert.equal(await field.inputValue(), "zenith sh");
  const sent = requests.filter(obsolete);
  const failures = sent.map((req) => req.failure()).filter(Boolean);
  for (const failure of failures) assert.equal(failure.errorText, "net::ERR_ABORTED");
  const interrupted = { sent: sent.length, aborted: failures.length };
  await page.goto("/search?q=zenith&kind=collections");
  const result = page.locator('a[href^="/collections/"]').first();
  await result.waitFor();
  assert.equal(await page.locator('a[href^="/collections/"]').count(), libraries);
  await result.click();
  await page.waitForURL("**/collections/*");
  await page.goBack();
  await result.waitFor();
  assert.equal(await field.inputValue(), "zenith");
  assert.deepEqual(errors, []);
  return { libraries, cold, warm, empty, cached, apiMs, typing, interrupted };
}

const browser = await chromium.launch();
try {
  for (let run = 0; run < 3; run++) {
    const folder = mkdtempSync(join(tmpdir(), "bosh-search-"));
    try {
      await withServer(browser, folder, async (server) => {
        console.log(JSON.stringify({ chromium: browser.version(), ...(await measure(server, folder)) }));
      });
    } finally {
      rmSync(folder, { recursive: true, force: true });
    }
  }
} finally {
  await browser.close();
}
