// Exercise the built site without serving files outside dist or contacting the public site.
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { chromium, devices, webkit } from "playwright-core";

const origin = "https://bosh.test";
const files = new Set(await readdir("dist", { recursive: true }));
const docs = [...files]
  .filter((file) => file.startsWith("docs/") && file.endsWith("/index.html"))
  .map((file) => "/" + file.slice(0, -"index.html".length));
const sitemap = await readFile("dist/sitemap.xml", "utf8");
const fileFor = (path) => path.slice(1) + (path.endsWith("/") ? "index.html" : "");
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  const offline = await browser.newPage({ javaScriptEnabled: false });
  page.setDefaultTimeout(8000);
  const serve = (route) => {
    const url = new URL(route.request().url());
    const file = fileFor(url.pathname);
    if (url.origin !== origin || !files.has(file)) return route.abort();
    return route.fulfill({ path: join("dist", file) });
  };
  await page.route("**/*", serve);
  await offline.route("**/*", serve);
  await offline.goto(origin + "/docs/");
  await offline.locator('.paths a[href$="/media-folders/"]').click();
  await offline.locator("main h1").waitFor();
  assert.equal(await offline.locator('[role="tabpanel"]:visible').count(), 2);
  await offline.goto(origin + "/docs/using-bosh/install-the-web-app/");
  assert.equal(await offline.locator('[role="tabpanel"]:visible ol').count(), 4);
  await offline.goto(origin + "/docs/");
  await offline.locator('.paths a[href$="#media-and-automation"]').click();
  await offline.locator('.integrations a[href$="/connect-radarr-and-sonarr/"]').click();
  await offline.waitForURL("**/docs/managing-your-server/connect-radarr-and-sonarr/");
  await offline.locator('.sidebar a[aria-current="page"]').waitFor();
  await offline.close();

  const index = JSON.parse(await readFile("dist/pagefind/pagefind-entry.json", "utf8"));
  assert.equal(index.languages.en.page_count, docs.length - 1, "Index published guides and the directory title");

  const ids = new Map();
  const links = new Set();
  assert(files.has("demo/index.html"));
  for (const path of ["/", "/features/", "/features/checklist/", ...docs]) {
    await page.goto(origin + path);
    assert.equal(await page.locator('.top a[href="/docs/"]').count(), 1, path);
    ids.set(path, new Set(await page.locator("[id]").evaluateAll((nodes) => nodes.map((n) => n.id))));
    if (!path.startsWith("/docs/")) continue;
    assert(sitemap.includes("<loc>https://bosh.media" + path + "</loc>"), path);
    const targets = await page.locator("a[href],img[src]").evaluateAll((nodes) => nodes.map((n) => n.href || n.src));
    for (const url of targets) links.add(url);
    if (["/docs/using-bosh/install-the-web-app/", "/docs/using-bosh/watch-offline/"].includes(path)) {
      assert(await page.locator('main a[href="/docs/managing-your-server/https/"]').count(), path);
    }
    if (path === "/docs/") {
      const search = await page.locator("#search-docs").boundingBox();
      assert(
        Math.abs(search.x + search.width / 2 - page.viewportSize().width / 2) < 2,
        "Center search without the sidebar",
      );
      const hrefs = (locator) => locator.evaluateAll((links) => links.map((link) => link.getAttribute("href")));
      const home = await hrefs(page.locator('.paths a:not([href*="#"])'));
      assert.deepEqual((await hrefs(page.locator(".sidebar a"))).sort(), docs.toSorted());
      const categories = await page.locator('#integrations a[href*="#"]').allTextContents();
      assert.equal(categories.length, 6);
      await page.locator('.paths a[href="/docs/integrations/"]').click();
      assert.deepEqual(await page.locator(".integrations h2").allTextContents(), categories);
      const groups = page.locator(".sidebar details details");
      assert.deepEqual(await groups.locator("summary").allTextContents(), categories);
      const groupedLinks = (locator) =>
        locator.evaluateAll((groups) =>
          groups.map((group) => Array.from(group.querySelectorAll("a"), (link) => link.getAttribute("href"))),
        );
      const directory = await groupedLinks(page.locator(".integrations ul"));
      assert.deepEqual(directory, await groupedLinks(groups));
      assert.equal(directory.flat().length, 16);
      assert.deepEqual([...home, ...directory.flat()].sort(), docs.filter((d) => d !== path).sort());
    }
  }
  const guides = JSON.parse(await readFile("../web/src/settings/guides.json", "utf8"));
  for (const guide of Object.values(guides)) {
    const url = new URL(guide, origin + "/docs/");
    assert(url.origin === origin && docs.includes(url.pathname), guide);
    links.add(url.href);
  }
  for (const link of links) {
    const { origin: host, pathname, hash } = new URL(link);
    if (host !== origin || pathname.startsWith("/demo/")) continue;
    assert(files.has(fileFor(pathname)), link);
    if (hash) assert(ids.get(pathname)?.has(decodeURIComponent(hash.slice(1))), link);
  }

  // The checklist marks the topic being read, in the sidebar and in the menu on phones.
  const checklist = "/features/checklist/";
  const topic = async (id, menu = "wide") => {
    await page.locator(`.checklist-index-${menu} a[href="#${id}"][aria-current="location"]`).waitFor();
    assert.equal(await page.locator(`.checklist-index-${menu} [aria-current]`).count(), 1, id);
  };
  const scrollTo = (top) => page.evaluate((y) => window.scrollTo({ top: y, behavior: "instant" }), top);
  const topics = () =>
    page.locator(".checklist-index-wide li:not([hidden]) a").evaluateAll((links) => links.map((a) => a.hash.slice(1)));
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto(origin + checklist);
  const all = await topics();
  await topic(all[0]);
  await page.locator("#playback").evaluate((el) => el.scrollIntoView());
  await topic("playback");
  await scrollTo(1e6);
  await topic(all.at(-1));
  await page.selectOption("#status-filter", "planned");
  await topic((await topics())[0]);
  await page.selectOption("#status-filter", "all");
  await page.click('.checklist-index-wide a[href="#live-tv"]');
  await topic("live-tv");
  await page.click('.checklist-index-wide a[href="#plex"]');
  await topic("plex");
  await page.goBack();
  await topic("live-tv");
  // Back from another filter returns to the topic that was followed, with the filter it had, and
  // Forward to the other list.
  const landed = async (id, status) => {
    await topic(id);
    assert.equal(await page.inputValue("#status-filter"), status, id);
    await atTopic(id);
  };
  const atTopic = async (id, on = page) => {
    const off = await on.locator("#" + id).evaluate((el) => {
      const landing = parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop);
      return el.getBoundingClientRect().top - landing;
    });
    assert(Math.abs(off) <= 2, `${id} is ${off}px from where its link lands`);
  };
  await page.selectOption("#status-filter", "implemented");
  await page.click('.checklist-index-wide a[href="#playback"]');
  await topic("playback");
  // Firefox does this when the link already in the address is followed again.
  await page.evaluate(() => history.replaceState(null, ""));
  await page.selectOption("#status-filter", "planned");
  const groups = await topics();
  await topic(groups[0]);
  await page.click(`.checklist-index-wide a[href="#${groups[1]}"]`);
  await topic(groups[1]);
  await page.evaluate(() => history.go(-2));
  await landed("playback", "implemented");
  await page.goForward();
  await topic(groups[0]);
  assert.equal(await page.inputValue("#status-filter"), "planned");
  await page.reload();
  await topic(groups[0]);
  await page.goBack();
  await landed("playback", "implemented");
  await page.goBack();
  await topic(all[0]);
  await page.goBack();
  await landed("live-tv", "all");
  // Two steps with the same address, with and without a topic, can still have different filters.
  await page.goto(origin + checklist + "?steps");
  await page.click('.checklist-index-wide a[href="#playback"]');
  await landed("playback", "all");
  await page.selectOption("#status-filter", "implemented");
  await page.click('.checklist-index-wide a[href="#playback"]');
  await landed("playback", "implemented");
  await page.evaluate(() => history.go(-2));
  await page.waitForFunction(() => document.querySelector("#status-filter").value === "all");
  await landed("playback", "all");
  await page.goForward();
  await topic(all[0]);
  assert.equal(await page.inputValue("#status-filter"), "implemented");
  await page.evaluate(() => history.go(-2));
  await page.waitForFunction(() => document.querySelector("#status-filter").value === "all");
  await topic(all[0]);
  // The last topics can't reach the top of a tall window. Each is still current when its link is
  // followed, and the last one at the end of the page, even with another topic in the address.
  await page.setViewportSize({ width: 1280, height: 2400 });
  await page.goto(origin + checklist + "?tall");
  await topic(all[0]);
  await scrollTo(1e6);
  await topic(all.at(-1));
  for (const id of all.slice(-2)) {
    await page.click(`.checklist-index-wide a[href="#${id}"]`);
    await topic(id);
  }
  await page.goto(origin + checklist + "?end#" + all.at(-2));
  await topic(all.at(-2));
  await scrollTo(0);
  await topic(all[0]);
  await scrollTo(1e6);
  await topic(all.at(-1));
  // Here not even the first planned group can.
  await page.setViewportSize({ width: 1440, height: 2700 });
  await page.selectOption("#status-filter", "planned");
  await scrollTo(0);
  await topic((await topics())[0]);
  await scrollTo(1e6);
  await topic((await topics()).at(-1));
  // A short window scrolls the index to the current topic, and leaves the page where it was.
  const indexShows = (id) =>
    page.waitForFunction((hash) => {
      const link = document.querySelector(".checklist-index-wide [aria-current]");
      const box = link.closest(".checklist-index").getBoundingClientRect();
      const { top, bottom } = link.getBoundingClientRect();
      return link.hash === hash && top >= box.top && bottom <= box.bottom;
    }, "#" + id);
  await page.setViewportSize({ width: 1000, height: 380 });
  await page.goto(origin + checklist + "?short#" + all.at(-1));
  await topic(all.at(-1));
  await page.waitForFunction(() => {
    const link = document.querySelector(".checklist-index-wide [aria-current]");
    const box = link.closest(".checklist-index").getBoundingClientRect();
    const { top, bottom } = link.getBoundingClientRect();
    const landed = document.querySelector(link.hash).getBoundingClientRect().top;
    const landing = parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop);
    return top >= box.top && bottom <= box.bottom && Math.abs(landed - landing) <= 2;
  });
  // The link just clicked stays put while the page scrolls smoothly to its topic, and the page gets
  // there, even on a slow computer.
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto(origin + checklist + "?smooth");
  await topic(all[0]);
  const moved = await page.locator(`.checklist-index-wide a[href="#${all.at(-1)}"]`).evaluate(async (link) => {
    const box = link.closest(".checklist-index");
    box.scrollTop = box.scrollHeight;
    const from = box.scrollTop;
    let least = from;
    // The index is about to catch up with the page, and the browser pauses for longer than that takes.
    window.dispatchEvent(new Event("resize"));
    link.click();
    await new Promise(requestAnimationFrame);
    const paused = performance.now() + 400;
    while (performance.now() < paused);
    const deadline = performance.now() + 8000;
    while (!link.hasAttribute("aria-current")) {
      if (performance.now() > deadline) throw Error("The clicked topic never became current");
      await new Promise(requestAnimationFrame);
      least = Math.min(least, box.scrollTop);
    }
    return from - least;
  });
  assert.equal(moved, 0, "Keep the clicked topic under the pointer");
  // Once there, and after Back on the way there, the index follows the page again.
  await page.locator("#playback").evaluate((el) => el.scrollIntoView({ behavior: "instant" }));
  await indexShows("playback");
  await page.locator(`.checklist-index-wide a[href="#${all.at(-2)}"]`).evaluate(async (link) => {
    link.closest(".checklist-index").scrollTop = 1e6;
    const from = scrollY;
    link.click();
    const deadline = performance.now() + 8000;
    while (scrollY === from) {
      if (performance.now() > deadline) throw Error("The page never left for the clicked topic");
      await new Promise(requestAnimationFrame);
    }
    history.back();
  });
  await page.waitForURL("**#" + all.at(-1));
  await scrollTo(0);
  await indexShows(all[0]);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(origin + checklist + "?phone#offline");
  // Playwright's click scrolls the page to the sticky menu first.
  await page.locator(".checklist-index-narrow summary").evaluate((summary) => summary.click());
  await topic("offline", "narrow");
  // In Safari's engine, tapping a topic in the phone menu goes there and closes the menu.
  const safari = await webkit.launch();
  try {
    const phone = await safari.newPage({ ...devices["iPhone 15"], reducedMotion: "reduce" });
    phone.setDefaultTimeout(8000);
    await phone.route("**/*", serve);
    await phone.goto(origin + checklist);
    // Pressing a link there moves focus to what the menu is in. WebKit on Linux focuses the link instead.
    await phone
      .locator("#features")
      .evaluate((el) => el.addEventListener("mousedown", () => el.focus({ preventScroll: true })));
    const summary = phone.locator(".checklist-index-narrow summary");
    const closed = phone.locator(".checklist-index-narrow:not([open])");
    await summary.tap();
    await phone.locator('.checklist-index-narrow a[href="#offline"]').tap();
    await phone.waitForURL("**#offline");
    await closed.waitFor();
    await atTopic("offline", phone);
    // Pressing between the links moves focus there too. Escape still closes the menu.
    await summary.tap();
    await phone.locator(".checklist-index-narrow nav").click({ position: { x: 3, y: 3 } });
    await phone.locator(".checklist-index-narrow[open]").waitFor();
    await phone.keyboard.press("Escape");
    await closed.waitFor();
  } finally {
    await safari.close();
  }
  // A menu too long for the window opens at the current topic.
  await page.setViewportSize({ width: 740, height: 220 });
  await page.goto(origin + checklist + "?menu#" + all.at(-1));
  await page.locator(".checklist-index-narrow summary").evaluate((summary) => summary.click());
  await topic(all.at(-1), "narrow");
  await page.waitForFunction(() => {
    const menu = document.querySelector(".checklist-index-narrow nav");
    const { top, bottom } = menu.querySelector("[aria-current]").getBoundingClientRect();
    const box = menu.getBoundingClientRect();
    return menu.scrollTop > 0 && top >= box.top && bottom <= box.bottom;
  });
  await page.emulateMedia({ reducedMotion: null });
  await page.setViewportSize({ width: 1280, height: 720 });

  // Opening a late guide must reveal the current link without losing the section in the article.
  await page.goto(origin + "/docs/reference/keyboard-shortcuts/#live-tv");
  await page.evaluate(() => document.fonts.ready);
  for (const selector of ['.sidebar a[aria-current="page"]', "main #live-tv"]) {
    const box = await page.locator(selector).boundingBox();
    assert(box && box.y >= 0 && box.y + box.height <= page.viewportSize().height, selector);
  }

  // A saved collapse must not hide a guide opened outside the sidebar.
  const media = page.locator(".sidebar summary").filter({ hasText: "Media and automation" });
  await media.click();
  await media.click();
  await page.goto(origin + "/docs/integrations/tmdb/#missing-posters");
  await page.locator('.sidebar a[aria-current="page"]').waitFor();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.reload();
  await page.click(".sl-menu-button");
  await page.waitForFunction(() => {
    const box = document.querySelector('.sidebar a[aria-current="page"]').getBoundingClientRect();
    return box.height > 0 && box.bottom <= innerHeight;
  });
  await page.keyboard.press("Escape");
  await page.locator(".sl-menu-button:focus").waitFor();
  await page.setViewportSize({ width: 1280, height: 720 });

  await page.goto(origin + "/docs/");
  await page.keyboard.press("/");
  const input = page.locator("#doc-search input");
  await page.locator("#doc-search input:focus").waitFor();
  assert.equal(await page.locator(".suggestions a:visible").count(), 5);
  for (const [query, target] of [
    ["watch on Roku", "integrations/jellyfin/#watch-on-roku"],
    ["integrations", "integrations/#_top"],
    ["forgot password", "troubleshooting/sign-in/#_top"],
    ["forgotten password", "troubleshooting/sign-in/#_top"],
    ["Reset a forgotten password", "troubleshooting/sign-in/#_top"],
    ["forgot my password", "troubleshooting/sign-in/#_top"],
    ["I forgot my password", "troubleshooting/sign-in/#_top"],
    ["reset my password", "troubleshooting/sign-in/#_top"],
    ["missing posters", "integrations/tmdb/#missing-posters"],
    ["access away from home", "managing-your-server/away-from-home/"],
  ]) {
    await input.fill(query);
    await page.locator(`.matches a:first-child[href^="/docs/${target}"]`).waitFor();
    assert.equal(await page.locator(".suggestions a:visible").count(), 0);
  }
  await input.fill("");
  await input.press("Enter");
  await page.waitForURL("**/docs/using-bosh/watch-on-tv/");
  await page.keyboard.press("/");
  for (const [query, guide] of [
    ["now playing", "managing-your-server/monitor-your-server"],
    ["seek previews", "managing-your-server/manage-background-work"],
    ["audio transcoding", "reference/playback-and-transcoding"],
    ["buffering", "troubleshooting/playback"],
    ["mismatched", "troubleshooting/missing-media"],
    ["request id", "troubleshooting/logs"],
    ["Jellyfin", "integrations/jellyfin"],
    ["Quick Connect", "integrations/jellyfin"],
    ["Swiftfin", "integrations/jellyfin"],
    ["Moonfin", "integrations/jellyfin"],
    ["Infuse", "integrations/jellyfin"],
    ["keyboard shortcuts", "reference/keyboard-shortcuts"],
    ["sidecar", "integrations/tailscale"],
    ["DNS challenge", "integrations/caddy"],
    ["Traefik", "integrations/traefik"],
    ["nginx", "integrations/nginx"],
    ["Nginx Proxy Manager", "integrations/nginx-proxy-manager"],
    ["TMDB", "integrations/tmdb"],
    ["SMTP", "integrations/smtp"],
    ["Keycloak", "integrations/keycloak"],
    ["Authelia", "integrations/authelia"],
    ["ntfy", "integrations/ntfy"],
    ["HDHomeRun", "integrations/hdhomerun"],
    ["IPTV", "integrations/iptv"],
    ["M3U", "integrations/iptv"],
    ["Xtream", "integrations/iptv"],
    ["Discord", "integrations/discord"],
    ["XMLTV", "managing-your-server/live-tv"],
    ["Radarr", "managing-your-server/connect-radarr-and-sonarr"],
    ["Authentik", "integrations/authentik"],
    ["remote access", "managing-your-server/https"],
    ["reverse proxies", "managing-your-server/https"],
    ["restore", "managing-your-server/backups"],
    ["subtitles", "using-bosh/playback"],
    ["recordings", "using-bosh/live-tv"],
    ["age limit", "managing-your-household/viewing-limits"],
  ]) {
    await input.fill(query);
    await page.locator(`.matches a[href^="/docs/${guide}/"]`).waitFor();
  }
  await input.fill("tablet");
  await page.locator('.matches a[href$="#send-a-movie-to-a-tablet"]').waitFor();
  await input.press("Enter");
  await page.waitForURL("**/docs/using-bosh/watch-offline/#send-a-movie-to-a-tablet");
  await page.setViewportSize({ width: 390, height: 844 });
  await page.locator('main .sl-markdown-content a[href$="/install-the-web-app/"]').click();
  const tabs = page.getByRole("tab");
  assert.equal(await tabs.count(), 4);
  for (const tab of await tabs.all()) {
    await tab.click();
    assert.equal(await tab.getAttribute("aria-selected"), "true");
    assert((await page.getByRole("tabpanel").getByRole("listitem").count()) >= 3);
  }
  await page.click("#search-docs");
  await page.setViewportSize({ width: 390, height: 420 });
  await input.fill("https");
  await page.locator(".matches a").nth(9).waitFor();
  await page.locator(".matches a").last().focus();
  await page.keyboard.press("Tab");
  await page.locator('#doc-search a[href="/docs/"]:focus').waitFor();
  const dialog = await page.locator("#doc-search").boundingBox();
  assert((await input.boundingBox()).y >= dialog.y, "Keep search visible above long results");
  await input.fill("");
  assert.equal(await page.locator(".search-results").evaluate((el) => el.scrollTop), 0, "Reveal the first suggestion");
  await page.setViewportSize({ width: 390, height: 844 });
  await input.fill("zzzxqzz");
  await page.getByText(/No guides found/).waitFor();
  await input.press("Escape");
  await page.locator("#search-docs:focus").waitFor();
  await page.click(".sl-menu-button");
  await page.click('.sidebar a[href="/docs/reference/keyboard-shortcuts/"]');
  await page.waitForURL("**/docs/reference/keyboard-shortcuts/");
  await page.locator("main table").first().waitFor();
  await page.click(".sl-menu-button");
  await page.click('.sidebar a[href="/docs/"]');
  await page.waitForURL(origin + "/docs/");
  // Expose the area Safari shows above the fixed nav, with search scrolled behind it.
  const header = page.locator(".page > .header");
  const nav = page.locator(".top");
  const initial = await nav.boundingBox();
  await header.evaluate((el) => {
    el.style.top = "62px";
    window.scrollBy({
      top: document.querySelector("#search-docs").getBoundingClientRect().top - 10,
      behavior: "instant",
    });
  });
  assert(
    await nav.evaluate(
      (el) =>
        document.elementFromPoint(innerWidth / 2, 30) === el &&
        getComputedStyle(el, "::before").backgroundColor === getComputedStyle(el).backgroundColor,
    ),
    "The navigation background should cover the status bar area",
  );
  await header.evaluate((el) => {
    el.style.removeProperty("top");
    window.scrollTo({ top: 0, behavior: "instant" });
  });
  assert.deepEqual(await nav.boundingBox(), initial);
  await page.route("**/pagefind/**", (route) => route.abort());
  await page.click("#search-docs");
  await input.fill("movie");
  await page.getByText(/Search is unavailable/).waitFor();
  await page.click("#doc-search button");
  await page.locator(".paths summary").first().click();
  await page.locator('.paths a[href$="/watch-offline/"]').click();
  await page.waitForURL("**/docs/using-bosh/watch-offline/");
  console.log("Checked documentation routes, links, images, search, mobile navigation and the checklist's topics.");
} finally {
  await browser.close();
}
