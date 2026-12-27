// The production client over local responses. One new Chromium context per opening.
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { initialScripts } from "../../web/scripts/initial-js.mjs";

const client = new URL("../../web/dist/", import.meta.url);
const origin = "https://bosh.test";
const named = new Set([...initialScripts(fileURLToPath(client)).keys()].map((path) => origin + path));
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

async function serve(route, downloads) {
  const url = new URL(route.request().url());
  if (url.origin !== origin) return route.abort();
  // Leave the event stream pending. Closing it would make the client check the session again.
  if (url.pathname === "/api/v1/events") return;
  if (downloads) {
    if (url.pathname === "/api/v1/me")
      return route.fulfill({ json: { ...answers[url.pathname], profile: { ...profile, downloads: true } } });
    if (/^\/api\/v1\/devices\/[^/]+$/.test(url.pathname)) return route.fulfill({ status: 204 });
    if (/^\/api\/v1\/devices\/[^/]+\/downloads$/.test(url.pathname)) return route.fulfill({ json: { downloads: [] } });
  }
  if (url.pathname in answers) return route.fulfill({ json: answers[url.pathname] });
  if (url.pathname.startsWith("/api/")) return route.abort();
  const file = new URL(url.pathname === "/" ? "index.html" : url.pathname.slice(1), client);
  return file.href.startsWith(client.href) && existsSync(file)
    ? route.fulfill({ path: fileURLToPath(file) })
    : route.abort();
}

// In the page: whether Home shows its first movie and the user menu button, and when it first did.
// A change is seen before idle time or another task can fetch a script ahead. A frame's poll can be later.
function watchHome() {
  window.visible = (element) => element?.checkVisibility({ visibilityProperty: true, opacityProperty: true });
  const observer = new MutationObserver(() => window.homeButton());
  observer.observe(document, { childList: true, subtree: true, attributes: true });
  window.homeButton = () => {
    const card = document.querySelector('main a[href="/works/movie-0"]');
    const button = document.querySelector('button[aria-label="User menu for Sam"]');
    if (!window.visible(card) || !window.visible(button)) return null;
    window.homeShown ??= performance.now();
    observer.disconnect();
    return button;
  };
}

async function sample(browser, downloads = false) {
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
    serviceWorkers: "block",
    locale: "en-US",
  });
  const errors = [];
  const unnamed = new Set();
  try {
    page.setDefaultTimeout(10_000);
    page.on("pageerror", (error) => errors.push(error.message));
    // The client catches a crash while drawing, and React logs it. The browser logs failed requests too: those are below.
    page.on("console", (message) => {
      if (message.type() !== "error" || message.text().startsWith("Failed to load resource: net::")) return;
      errors.push(message.text());
    });
    page.on("requestfailed", (request) =>
      errors.push(`Request failed: ${new URL(request.url()).pathname} (${request.failure()?.errorText})`),
    );
    page.on("request", (request) => {
      if (request.resourceType() === "script" && !named.has(request.url())) unnamed.add(request.url());
    });
    await page.route("**/*", (route) => serve(route, downloads));
    // The first worker is installing and doesn't control the tab. Keep
    // requests in the page so the check sees everything Home loads.
    if (downloads)
      await page.addInitScript(() => {
        navigator.serviceWorker.getRegistration = async () => ({ installing: {} });
      });
    await page.routeWebSocket("**/*", () => {});
    await page.addInitScript(watchHome);
    await page.goto(origin, { waitUntil: "commit" });
    // Take both times in the page, from navigation start. Poll each frame so
    // a locator's retry delay doesn't count toward the time to the first tap.
    const ready = await page.waitForFunction(() => {
      const box = window.homeButton()?.getBoundingClientRect();
      return box && { home: performance.now(), x: box.x + box.width / 2, y: box.y + box.height / 2 };
    });
    const { home, x, y } = await ready.jsonValue();
    await page.touchscreen.tap(x, y);
    const opened = await page.waitForFunction(() => {
      const menu = document.querySelector('[role="dialog"][aria-label="User menu"]');
      return window.visible(menu) && performance.now();
    });
    const interactive = await opened.jsonValue();
    // The size limit counts only the scripts the HTML names, so Home must not request another before it shows.
    // The browser lists a script once it has loaded: wait for each, then compare when it was requested.
    // One requested by an effect as Home is drawn counts as before.
    if (downloads)
      await page.waitForFunction(() =>
        performance
          .getEntriesByType("resource")
          .some((entry) => entry.name.includes("/DownloadsPage-") && entry.name.endsWith(".js")),
      );
    const scripts = [...unnamed];
    const listed = await page
      .waitForFunction((scripts) => {
        const entries = performance.getEntriesByType("resource");
        const found = scripts.map((script) => entries.find((entry) => entry.name === script));
        if (!found.every(Boolean)) return null;
        return found
          .filter((entry) => entry.startTime <= window.homeShown)
          .map((entry) => new URL(entry.name).pathname);
      }, scripts)
      .catch(async (cause) => {
        const seen = await page.evaluate(() => performance.getEntriesByType("resource").map((entry) => entry.name));
        const missing = scripts.filter((script) => !seen.includes(script));
        throw Error(`Scripts requested but never listed as loaded: ${missing.join(", ")}`, { cause });
      });
    const early = await listed.jsonValue();
    if (early.length) {
      throw Error(`Home requested scripts the HTML doesn't name, so the size limit misses them: ${early.join(", ")}`);
    }
    if (errors.length) throw Error("Home opened with errors.");
    return { home, interactive };
  } catch (error) {
    // A crash shows up as a wait that timed out.
    if (!errors.length) throw error;
    throw Error(`${error.message}\nThe page reported:\n${errors.join("\n")}`, { cause: error });
  } finally {
    await page.close();
  }
}

const browser = await chromium.launch();
try {
  console.log("Chromium", browser.version());
  await sample(browser); // Warm the browser process. Each context still starts empty.
  await sample(browser, true);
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
