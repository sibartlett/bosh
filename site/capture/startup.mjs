// The production client over local responses. One new Chromium context per opening.
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const client = new URL("../../web/dist/", import.meta.url);
const origin = "https://bosh.test";
const profile = { id: "p", name: "Sam", role: "member" };
const items = Array.from({ length: 20 }, (_, i) => ({
  id: `movie-${i}`,
  title: `Movie ${i}`,
  kind: "movie",
  year: 2020,
  copies: 1,
  available: true,
  origin: "provider",
  ids: [],
  genres: [],
  credits: [],
  watched: false,
}));
const answers = {
  "/api/v1/server": { name: "Sample" },
  "/api/v1/auth/setup": { needed: false },
  "/api/v1/me": { account: { id: "a", name: "Sam" }, profile },
  "/api/v1/libraries": { items: [{ id: "movies", name: "Movies", kind: "movies" }] },
  "/api/v1/home": { rows: [{ kind: "recently_added", title: "Recent", library: "movies", items }] },
  "/api/v1/live/groups": { items: [] },
  "/api/v1/requests/options": {},
  "/api/v1/notifications": { items: [], unread: 0 },
  "/api/v1/account/profiles": [{ ...profile, main: true, current: true }],
};

async function serve(route) {
  const url = new URL(route.request().url());
  if (url.origin !== origin) return route.abort();
  // Leave the event stream pending. Closing it would make the client check the session again.
  if (url.pathname === "/api/v1/events") return;
  if (url.pathname in answers) return route.fulfill({ json: answers[url.pathname] });
  if (url.pathname.startsWith("/api/")) return route.abort();
  const file = new URL(url.pathname === "/" ? "index.html" : url.pathname.slice(1), client);
  return file.href.startsWith(client.href) ? route.fulfill({ path: fileURLToPath(file) }) : route.abort();
}

async function sample(browser) {
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
    serviceWorkers: "block",
    locale: "en-US",
  });
  try {
    page.setDefaultTimeout(10_000);
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("requestfailed", (request) => errors.push(new URL(request.url()).pathname));
    await page.route("**/*", serve);
    await page.routeWebSocket("**/*", () => {});
    await page.goto(origin, { waitUntil: "commit" });
    // Take both times in the page, from navigation start. Poll each frame so
    // a locator's retry delay doesn't count toward the time to the first tap.
    const visibility = { visibilityProperty: true, opacityProperty: true };
    const ready = await page.waitForFunction((options) => {
      const card = document.querySelector('main a[href="/works/movie-0"]');
      const button = document.querySelector('button[aria-label="User menu for Sam"]');
      if (!card?.checkVisibility(options) || !button?.checkVisibility(options)) return false;
      const { x, y, width, height } = button.getBoundingClientRect();
      return { home: performance.now(), x: x + width / 2, y: y + height / 2 };
    }, visibility);
    const { home, x, y } = await ready.jsonValue();
    await page.touchscreen.tap(x, y);
    const opened = await page.waitForFunction((options) => {
      if (!document.querySelector('[role="dialog"][aria-label="User menu"]')?.checkVisibility(options)) return false;
      return performance.now();
    }, visibility);
    const interactive = await opened.jsonValue();
    assert.deepEqual(errors, []);
    return { home, interactive };
  } finally {
    await page.close();
  }
}

const browser = await chromium.launch();
try {
  console.log("Chromium", browser.version());
  await sample(browser); // Warm the browser process. Each context still starts empty.
  const samples = [];
  for (let i = 0; i < 21; i++) samples.push(await sample(browser));
  for (const key of ["home", "interactive"]) {
    const times = samples.map((run) => run[key]).sort((a, b) => a - b);
    const percentile = (p) => times[Math.ceil(p * times.length) - 1].toFixed(1);
    console.log(`${key} (${times.length} runs): median ${percentile(0.5)} ms, p95 ${percentile(0.95)} ms`);
  }
} finally {
  await browser.close();
}
