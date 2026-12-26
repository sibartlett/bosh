// Run against demo/dist and web/dist. All responses stay local, including the media stand-ins.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { chromium, webkit } from "playwright-core";

const dist = new URL("../../demo/dist/", import.meta.url);
const client = new URL("../../web/dist/", import.meta.url);
const base = "https://bosh.test/demo/";
const axe = await readFile(new URL("../node_modules/axe-core/axe.min.js", import.meta.url), "utf8");
const films = JSON.parse(await readFile(new URL("../../demo/media.json", import.meta.url), "utf8"));
const assets = Object.fromEntries(
  films.map(({ id }) => [id, { width: 1280, height: 720, duration: 180000, segments: Array(90).fill(2000) }]),
);

// A silent mono WAV keeps the player open without fetching a film or requiring video codecs.
function silence() {
  const sound = Buffer.alloc(44 + 8000 * 100, 128);
  sound.write("RIFF");
  sound.writeUInt32LE(sound.length - 8, 4);
  sound.write("WAVEfmt ", 8);
  sound.writeUInt32LE(16, 16);
  sound.writeUInt16LE(1, 20);
  sound.writeUInt16LE(1, 22);
  sound.writeUInt32LE(8000, 24);
  sound.writeUInt32LE(8000, 28);
  sound.writeUInt16LE(1, 32);
  sound.writeUInt16LE(8, 34);
  sound.write("data", 36);
  sound.writeUInt32LE(sound.length - 44, 40);
  return sound;
}

// The film, as silence, answering a seek's byte range as a server would: WebKit
// on Linux gives up on a stream that answers a range with the whole file.
const quiet = silence();
function serveSilence(route) {
  const range = /bytes=(\d+)-(\d*)/.exec(route.request().headers().range ?? "");
  if (!range) return route.fulfill({ contentType: "audio/wav", body: quiet, headers: { "Accept-Ranges": "bytes" } });
  const start = Math.min(Number(range[1]), quiet.length - 1);
  const end = Math.min(range[2] ? Number(range[2]) : quiet.length - 1, quiet.length - 1);
  return route.fulfill({
    status: 206,
    contentType: "audio/wav",
    body: quiet.subarray(start, end + 1),
    headers: { "Accept-Ranges": "bytes", "Content-Range": `bytes ${start}-${end}/${quiet.length}` },
  });
}

// Serve the same marked shell that the worker returns when the server is unreachable.
async function serveOffline(route) {
  const request = route.request();
  const url = new URL(request.url());
  if (url.origin !== new URL(base).origin || url.pathname.startsWith("/api/")) return route.abort();
  if (request.isNavigationRequest()) {
    const html = await readFile(new URL("index.html", client), "utf8");
    return route.fulfill({ contentType: "text/html", body: html.replace("<html ", "<html data-offline ") });
  }
  const file = new URL(url.pathname.slice(1), client);
  return file.href.startsWith(client.href) ? route.fulfill({ path: fileURLToPath(file) }) : route.abort();
}

async function serve(route) {
  const request = route.request();
  const url = new URL(request.url());
  if (!url.href.startsWith(base)) return route.abort();
  if (url.pathname.startsWith("/demo/media/")) {
    if (url.pathname.endsWith(".json")) return route.fulfill({ json: assets });
    return route.fulfill({
      contentType: "image/svg+xml",
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="480"/>',
    });
  }
  const file = new URL(request.isNavigationRequest() ? "index.html" : url.pathname.slice(6), dist);
  return file.href.startsWith(dist.href) ? route.fulfill({ path: fileURLToPath(file) }) : route.abort();
}

function setup({ tv, scenario }) {
  localStorage.setItem("bosh-theme", tv ? "dark" : "light");
  localStorage.setItem("bosh-tv", tv ? "1" : "0");
  const pad = {
    index: 0,
    connected: true,
    mapping: "standard",
    axes: [0, 0],
    buttons: Array.from({ length: 17 }, () => ({ pressed: false, value: 0 })),
  };
  Object.defineProperty(navigator, "getGamepads", { value: () => [pad] });
  window.pressPad = async (i) => {
    const frame = () => new Promise((resolve) => requestAnimationFrame(resolve));
    pad.buttons[i].pressed = true;
    await frame();
    await frame();
    pad.buttons[i].pressed = false;
    await frame();
  };
  window.boshCaptureTransport = (transport) => async (input, options) => {
    const path = new URL(input.url || input, location.href).pathname;
    if (scenario === "retry" && path.endsWith("/my-list")) {
      if (!window.failed) {
        window.failed = true;
        return Response.json({ error: "forbidden" }, { status: 403 });
      }
      await new Promise((resolve) => {
        window.releaseList = resolve;
      });
    }
    const response = await transport(input, options);
    if (scenario === "large grid" && path.endsWith("/libraries/movies/works")) {
      const { items } = await response.json();
      const works = Array.from({ length: 1200 }, (_, i) => ({
        ...items[i % items.length],
        id: "movie-" + i,
        title: "Movie " + i,
      }));
      return Response.json({ items: works, total: works.length });
    }
    // The demo runs no background work: a server's, whose first rows' actions are few and at the far right.
    if (scenario === "activity tasks" && path.endsWith("/jobs/kinds")) {
      const kind = (kind, more) => ({ kind, state: "idle", last_checked: new Date().toISOString(), ...more });
      return Response.json({
        items: [kind("moving_in.plex", { state: "running" }), kind("scan.location"), kind("playback.probe")],
      });
    }
    if (scenario === "conflict" && path.endsWith("/live/schedule")) {
      const data = await response.json();
      const item = data.items[0];
      Object.assign(item, {
        state: "conflict",
        reason: "conflict",
        shortage: { at: item.start, required: 2, available: 1 },
        conflicts: [{ yours: false }],
      });
      return Response.json(data);
    }
    return response;
  };
}

// WCAG A and AA in the state each journey ends in. Something half out of
// sight, under the top bar or past an edge, measures as crowded and shows only
// some of its words, so whatever fails either of those is looked at again in
// the middle of the page.
async function accessibility(page) {
  await page.evaluate(axe);
  return page.evaluate(async () => {
    const lookAgain = ["label-content-name-mismatch", "target-size"];
    const { violations } = await window.axe.run(document, {
      runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] },
      // Off unless asked for.
      rules: { "target-size": { enabled: true } },
      elementRef: true,
    });
    const found = [];
    for (const { id, nodes } of violations) {
      for (const { target, element } of nodes) {
        if (lookAgain.includes(id)) {
          element.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
          const again =
            element.isConnected && (await window.axe.run(element, { runOnly: { type: "rule", values: [id] } }));
          if (again && again.violations.length === 0) continue;
        }
        // One a list has let go of as it scrolled wasn't looked at again.
        found.push(id + ": " + target.join(" ") + (element.isConnected ? "" : " (gone since)"));
      }
    }
    return found;
  });
}

async function journey(browser, scenario, path, tv, run, options = {}) {
  // `ONLY=appearance,settings` runs those alone, while working on one.
  if (process.env.ONLY && !process.env.ONLY.split(",").includes(scenario)) return;
  const page = await browser.newPage({
    viewport: { width: 1366, height: 830 },
    serviceWorkers: "block",
    locale: "en-US",
    timezoneId: "UTC",
    reducedMotion: tv ? "reduce" : "no-preference",
    ...options,
  });
  const errors = [];
  const said = [];
  page.on("pageerror", (err) => errors.push(err.message));
  // Kept for a failure's message: a media error says itself only here.
  page.on("console", (message) => {
    if (message.type() === "error" || message.type() === "warning") said.push(message.type() + ": " + message.text());
  });
  page.setDefaultTimeout(8000);
  const focus = (selector) => page.locator(selector).and(page.locator(":focus")).waitFor({ state: "attached" });
  // A press straight after one that took its own button away isn't heard (web/src/pressedTwice.ts,
  // 200 ms): a person sees what has focus now before pressing it. An arrow between them ends that.
  let pressed = false;
  const see = async (presses) => {
    if (presses && pressed) await page.waitForTimeout(300);
    pressed = presses;
  };
  const key = async (key, selector) => {
    await see(key === "Enter" || key === "Space");
    await page.keyboard.press(key);
    if (selector) await focus(selector);
  };
  const pad = async (i) => {
    await see(i === 0);
    await page.evaluate((i) => window.pressPad(i), i);
  };
  // Presses a key until focus is on what the selector names, a few times at most.
  const until = async (key, selector, most = 12) => {
    const there = () => page.evaluate((selector) => document.activeElement.matches(selector), selector);
    for (let i = 0; i < most && !(await there()); i++) await page.keyboard.press(key);
    await focus(selector);
  };
  try {
    const offline = scenario === "offline";
    await page.route("**/*", offline ? serveOffline : serve);
    await page.clock.setFixedTime(new Date("2026-12-15T08:55:00Z"));
    await page.addInitScript(setup, { tv, scenario });
    await page.goto(new URL(path, offline ? new URL("/", base) : base).href);
    if (!offline) await page.locator(".demo-tools-trigger").evaluate((el) => el.remove());
    await run({ page, focus, key, pad, until });
    assert.deepEqual(errors, []);
    assert.deepEqual(await accessibility(page), []);
    console.log(browser.browserType().name(), scenario, path, "passed");
  } catch (error) {
    const stop = await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 160));
    // What the page said went wrong (the player's error card), and what the console did.
    const alert = await page.evaluate(() =>
      [...document.querySelectorAll("[role=alert]")].map((el) => el.textContent?.trim()).join(" | "),
    );
    const told = [alert && "alert: " + alert, ...errors, ...said.slice(-8)].filter(Boolean).join("\n  ");
    throw new Error(`${scenario} (${path || "home"}) failed with focus on ${stop}${told && "\n  " + told}`, {
      cause: error,
    });
  } finally {
    await page.close();
  }
}

async function shelf({ page, focus, key, pad, until }) {
  await page.locator(".resume-card").first().waitFor();
  if (await page.locator("html.tv").count()) await focus(".resume-card");
  else await key("ArrowDown", ".resume-card");
  await key("ArrowDown", ".detail-link");
  const details = page.locator(".detail-link:focus");
  const original = await details.getAttribute("href");
  await key("ArrowRight", ".detail-link");
  assert.notEqual(await details.getAttribute("href"), original);
  await key("ArrowLeft", ".detail-link");
  assert.equal(await details.getAttribute("href"), original);
  // Down past Coming soon and short rows such as My List, to a row long enough to scroll.
  await until("ArrowDown", ".poster-row:has(> :nth-child(8)) .entry", 6);
  const card = page.locator(".poster-row .entry:focus");
  const title = () => card.getAttribute("href");
  const visible = () =>
    page.waitForFunction(() => {
      const a = document.activeElement,
        cover = a.querySelector(".cover");
      if (!cover) return false;
      const box = cover.getBoundingClientRect(),
        row = a.closest(".poster-row").getBoundingClientRect();
      const css = getComputedStyle(cover);
      const ring = parseFloat(css.outlineWidth) + parseFloat(css.outlineOffset);
      return (
        css.outlineStyle === "solid" &&
        ring > 0 &&
        box.left - row.left >= ring - 1 &&
        row.right - box.right >= ring - 1 &&
        box.top >= 0 &&
        box.bottom <= innerHeight
      );
    });
  await visible();
  // Compare the focus color to the actual page background in both themes.
  const [outline, background] = await card.evaluate((el) => {
    const cover = el.querySelector(".cover");
    let bg = cover.parentElement;
    while (bg && getComputedStyle(bg).backgroundColor === "rgba(0, 0, 0, 0)") bg = bg.parentElement;
    return [getComputedStyle(cover).outlineColor, getComputedStyle(bg).backgroundColor];
  });
  function luminance(color) {
    assert.match(color, /^rgb\(/);
    const [r, g, b] = color
      .match(/\d+/g)
      .map((n) => Number(n) / 255)
      .map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  }
  const [dark, light] = [outline, background].map(luminance).sort((a, b) => a - b);
  assert.ok((light + 0.05) / (dark + 0.05) >= 3, outline + " against " + background);
  const first = await title();
  for (let i = 0; i < 7; i++) await key("ArrowRight");
  await visible();
  const selected = await title();
  assert.notEqual(selected, first);
  for (const width of [700, 1280, 1600, 960]) {
    await page.setViewportSize({ width, height: 760 });
    await visible();
    assert.equal(await title(), selected);
  }
  if (!(await page.locator("html.tv").count())) {
    await page.mouse.move(350, 250);
    await page.waitForFunction(() => document.activeElement === document.body);
    await pad(0);
    await visible();
    assert.equal(await title(), selected);
    await page.mouse.move(400, 280);
    await page.waitForFunction(() => document.activeElement === document.body);
    await key("ArrowLeft", ".entry");
    assert.equal(await title(), selected);
  }
  for (let i = 0; i < 7; i++) await key("ArrowLeft");
  await visible();
  assert.equal(await title(), first);
}

async function guide({ page, focus, key, pad }) {
  await page.locator(".lv-cell.is-now").first().waitFor({ state: "attached" });
  // The time label the clock covers is hidden, however colors are drawn, and its line stays.
  const covered = page.locator(".lv-tick.is-covered").first();
  await covered.waitFor({ state: "attached" });
  assert.equal(await covered.locator("span").evaluate((el) => getComputedStyle(el).visibility), "hidden");
  assert.equal(await covered.evaluate((el) => getComputedStyle(el).visibility), "visible");
  // The page's own styles leave a profile's initial, shown without a photo, in the middle of its circle.
  const off = await page
    .locator("header .avatar")
    .first()
    .evaluate((photo) => {
      const avatar = photo.cloneNode();
      avatar.textContent = "A";
      photo.after(avatar);
      const letter = document.createRange();
      letter.selectNodeContents(avatar);
      const [circle, text] = [avatar.getBoundingClientRect(), letter.getBoundingClientRect()];
      avatar.remove();
      if (!circle.height) return NaN;
      return Math.abs(circle.top + circle.height / 2 - text.top - text.height / 2);
    });
  assert.ok(off < 1, "a profile's initial is " + off + "px from the middle of its circle");
  if (await page.locator("html.tv").count()) await focus("a[aria-current]");
  else await key("ArrowDown", "a");
  await key("ArrowDown", "input");
  // The box's own ring, and no second one round the input in it.
  const rings = await page
    .locator("input:focus")
    .evaluate((input) => [input, input.parentElement].map((el) => getComputedStyle(el).outlineStyle));
  assert.deepEqual(rings, ["none", "solid"]);
  await key("ArrowDown", ".lv-cell.is-now");
  const cell = page.locator(".lv-cell:focus");
  const id = await cell.getAttribute("data-key");
  await key("ArrowUp", "button.lv-pill");
  await key("ArrowDown", ".lv-cell.is-now");
  await key("Enter", "dialog h2");
  await key("ArrowDown", "dialog .lv-btn.primary");
  await key("ArrowRight", "dialog .lv-btn.primary");
  await key("Enter", "[role=dialog] button");
  await pad(1);
  await focus("dialog .lv-btn.primary");
  await pad(1);
  await focus(".lv-cell");
  assert.equal(await cell.getAttribute("data-key"), id);
  await key("ArrowRight", ".lv-cell");
  assert.notEqual(await cell.getAttribute("data-key"), id);
}

// A browser's zoom is a narrower, shorter window. The guide is then taller than
// what's left of it, and the row with focus stays whole: in the window, under the
// top bar and the guide's times, above a phone's bottom bar, and clear of a small
// player where there's room.
async function wholeRows({ page, focus, key }, [width, height], room = true) {
  await page.setViewportSize({ width, height });
  // The guide has laid itself out for the new size once its rows hold still for a few frames.
  await page.evaluate(async (width) => {
    const drawn = () =>
      JSON.stringify(
        [...document.querySelectorAll(".lv-guide-scroll, .lv-guide [role=row]")].map((el) =>
          el.getBoundingClientRect(),
        ),
      );
    for (let was = "", same = 0; same < 5;) {
      await new Promise((resolve) => requestAnimationFrame(resolve));
      const now = drawn();
      same = now === was && innerWidth === width ? same + 1 : 0;
      was = now;
    }
    window.scrollTo(0, 0);
  }, width);
  await page.locator(".lv-guide [data-key][tabindex='0']").evaluate((el) => el.focus({ preventScroll: true }));
  await focus(".lv-cell");
  for (const arrow of [...Array(12).fill("ArrowDown"), ...Array(11).fill("ArrowUp")]) {
    const from = await page.evaluate(() => document.activeElement.dataset.key);
    await key(arrow, `.lv-cell:not([data-key="${from}"])`);
    const { cut, under } = await page.evaluate(() => {
      const cell = document.activeElement.getBoundingClientRect();
      const row = document.activeElement.closest("[role=row]").getBoundingClientRect();
      const panel = document.activeElement.closest(".lv-guide-scroll").getBoundingClientRect();
      const player = document.querySelector(".player.mini")?.getBoundingClientRect();
      const over = [...document.querySelectorAll("[data-tv=bar], .lv-times")];
      const top = Math.max(...over.map((el) => el.getBoundingClientRect().bottom));
      // A phone's bottom bar has no height where it isn't drawn.
      const foot = innerHeight - document.querySelector(".tabbar").offsetHeight;
      const beside = !player || cell.left >= player.right || Math.min(cell.right, panel.right) <= player.left;
      return {
        cut: Math.max(top - row.top, row.bottom - Math.min(foot, panel.bottom)),
        under: beside ? 0 : Math.min(cell.bottom - player.top, player.bottom - cell.top),
      };
    });
    const where = arrow + " at " + width + " by " + height + " leaves the row ";
    assert.ok(cut < 1, where + "cut by " + cut + "px");
    if (room) assert.ok(under < 1, where + "under the small player by " + under + "px");
  }
}

async function zoomedGuide(at) {
  await at.page.locator(".lv-cell.is-now").first().waitFor({ state: "attached" });
  // 125%, 150% and 200% of a laptop's window.
  await wholeRows(at, [1093, 664]);
  await wholeRows(at, [911, 553]);
  await wholeRows(at, [683, 415]);
  // Narrow as well as short: a phone's layout, with its bottom bar.
  await wholeRows(at, [640, 330]);
}

async function guideUnderPlayer(at) {
  const { page, key } = at;
  await page.route("**/*.mp4*", serveSilence);
  // A picture as wide as a film's, as the small player takes its shape.
  await page.route("**/demo/media/**/*.jpg", (route) =>
    route.fulfill({
      contentType: "image/svg+xml",
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720"/>',
    }),
  );
  await key("ArrowDown", ".resume-card");
  await key("Enter", ".p-play");
  await page.locator(".p-top .p-button").first().click();
  await page.locator(".player.mini").waitFor();
  await page.locator('a[href$="/live"]').first().click();
  await page.locator(".lv-cell.is-now").first().waitFor({ state: "attached" });
  await wholeRows(at, [911, 553]);
  // Too short for both: the row stays below the times.
  await wholeRows(at, [911, 433], false);
}

/** Runs one look at each page, given what's there once it's ready, in a window of its own size. */
async function look(browser, scenario, options, pages, run) {
  for (const [path, ready] of pages) {
    const at = async ({ page }) => {
      await page.locator(ready).first().waitFor();
      await run(page, path, ready);
    };
    await journey(browser, scenario, path, false, at, { reducedMotion: "reduce", ...options });
  }
}

const phone = { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true };

/**
 * On a phone, what a finger can hit of each icon button, tab and link in a note is 44px tall
 * (DESIGN.md#buttons), however small it's drawn: as the page answers a tap, not as it measures.
 */
const touch = async (browser) => {
  await touched(browser, phone, [
    ["settings/libraries", "main li button[title]"],
    ["settings/live-tv", "main button[title]"],
    ["settings/live-tv/channels", "main li button[title]"],
    ["settings/live-tv/groups", "main li button[title]"],
    ["settings/playback", "main button[title]"],
    ["settings/server", "main a.tap-line"],
    ["settings/users", "main a[href$='invitations/new']:not([class*='bg-'])"],
    ["settings/logs", ".lg-sum"],
    ["account/profile", "main li button[title]"],
    ["activity/dashboard", ".chart summary"],
    ["playlists/demo-animation", ".cl-back"],
    ["libraries/movies/collections/new", ".cl-back"],
    ["works/spring", ".back"],
  ]);
  // From a tablet up, a channel's star and the groups' pills show.
  await touched(browser, { ...phone, viewport: { width: 820, height: 1180 } }, [
    ["live", ".lv-chan .lv-star, .lv-pill"],
  ]);
};
const touched = (browser, options, pages) =>
  look(browser, "touch", options, pages, async (page, path, ready) => {
    // A Mac's WebKit answers a tap on a list's last row with its scrollbar, which a finger can't hit.
    await page.addStyleTag({ content: "* { scrollbar-width: none !important; }" });
    const { looked, small } = await page.evaluate((named) => {
      const looked = [];
      const small = [];
      for (const el of document.querySelectorAll("main button[title], main .tap-line, main .tap-room, " + named)) {
        if (el.matches(":disabled, [aria-disabled=true]")) continue;
        el.scrollIntoView({ block: "center", behavior: "instant" });
        const [box] = el.getClientRects();
        if (!box) continue;
        const x = box.left + box.width / 2;
        const y = box.top + box.height / 2;
        const name = el.ariaLabel || el.textContent;
        looked.push(name);
        if (![-21, 0, 21].every((by) => el.contains(document.elementFromPoint(x, y + by)))) small.push(name);
      }
      return { looked, small };
    }, ready);
    assert.ok(looked.length > 0, path + " has something to look at");
    assert.deepEqual(small, [], path + ": under 44px to a finger");
  });

/**
 * What focus goes to is clear of the bars over the page: as Tab reaches something behind a phone's bottom bar or a
 * page's own foot, as Shift+Tab reaches something behind the top bar, and as a dialog gives it back, closed with the
 * keyboard or a controller. Back returns to where the page was scrolled instead.
 */
const inSight = async (browser) => {
  const labels = "main button:has-text('Edit labels')";
  const channel = "main li:nth-child(6) button[title^='Edit']";
  const line = (n) => `.lg-line:nth-child(${n}) .lg-row`;
  const editor = "libraries/movies/collections/new";
  const add = "main button:has-text('Add a group')";
  await clearOfBars(browser, phone, {
    "works/spring": { Tab: labels, "Shift+Tab": labels, dialog: labels, controller: labels },
    "settings/live-tv/channels": { Tab: channel, "Shift+Tab": channel, dialog: channel, controller: channel },
    "libraries/movies": { "Shift+Tab": ".library-sections a:last-child" },
    [editor]: { Tab: add },
    "settings/logs": { Tab: line(9), "Shift+Tab": line(2) },
    "account/profile": { Tab: "main label:has(:checked) input[type=radio]" },
  });
  // Short: a card taller than half the window, and the guide's page, which then scrolls.
  const card = ".poster-row:not(.resume-row) a >> nth=1";
  const short = (height) => ({ ...phone, viewport: { width: 390, height } });
  await clearOfBars(browser, short(553), { "": { Tab: card } });
  await clearOfBars(browser, short(330), { live: { dialog: ".lv-cell.is-now >> nth=1" } });
  // Wider, there's the top bar, and up to 900px the collection editor's foot.
  await clearOfBars(browser, { viewport: { width: 800, height: 600 } }, { [editor]: { Tab: add, "Shift+Tab": add } });
  await clearOfBars(
    browser,
    { viewport: { width: 1366, height: 600 } },
    {
      "settings/live-tv/channels": { "Shift+Tab": channel, "Shift+dialog": channel },
      "": { "Shift+Tab": card },
    },
  );
  const wide = { viewport: { width: 1366, height: 600 } };
  await look(browser, "in sight", wide, [["libraries/movies", "main .poster-grid a"]], async (page, path) => {
    const poster = page.locator("main .poster-grid a").nth(6);
    await poster.evaluate((el) => window.scrollBy(0, el.getBoundingClientRect().top - 30));
    assert.ok(await poster.evaluate(covered), path + ": a poster starts behind the bar");
    const left = await page.evaluate(() => scrollY);
    await poster.evaluate((el) => el.click());
    // The library has a heading too: focus goes to main once the title page has replaced it.
    await page.locator("main:focus h1").waitFor();
    // Focus shows, as after a key.
    await page.keyboard.press("Shift");
    await page.goBack();
    await page.waitForFunction(() => document.activeElement.matches("main .poster-grid a:focus-visible"));
    await page.waitForTimeout(500);
    assert.equal(await page.evaluate(() => scrollY), left, path + ": Back returns to where it was");
  });
};
const clearOfBars = async (browser, options, ways) => {
  const { width } = options.viewport;
  const pages = Object.keys(ways).map((path) => [path, "main"]);
  const tab = tabKey(browser);
  await look(browser, "in sight", options, pages, async (page, path) => {
    // A rule brings the count and Save, which stay in sight at the foot.
    if (path.endsWith("/new")) await page.getByRole("radio", { name: "Whatever a rule finds" }).check({ force: true });
    for (const [way, selector] of Object.entries(ways[path])) {
      const control = page.locator(selector).first();
      const back = way.startsWith("Shift+");
      const dialog = !way.endsWith("Tab");
      const [there, away] = back ? ["Shift+" + tab, tab] : [tab, "Shift+" + tab];
      await control.focus();
      // To what's after it, or before, to come back from there.
      if (!dialog) await page.keyboard.press(away);
      // In the window, but behind a bar, once the page has settled from that.
      await control.evaluate(async (el, back) => {
        for (let i = 0; i < 3; i++) await new Promise(requestAnimationFrame);
        const { top, bottom } = (el.closest("label") ?? el).getBoundingClientRect();
        window.scrollBy(0, back ? top - 4 : bottom - innerHeight + 4);
      }, back);
      assert.ok(await control.evaluate(covered), `${path} at ${width}: ${way} starts behind a bar`);
      if (dialog) {
        // A controller's A, then B.
        const press = (key, button) =>
          way === "controller" ? page.evaluate((i) => window.pressPad(i), button) : page.keyboard.press(key);
        await press("Enter", 0);
        await page.locator("dialog[open]").waitFor();
        await press("Escape", 1);
        await page.locator("dialog[open]").waitFor({ state: "detached" });
      } else await page.keyboard.press(there);
      await control.and(page.locator(":focus")).waitFor({ state: "attached" });
      // The page scrolls a moment after.
      await page
        .waitForFunction(`!(${covered})(document.activeElement)`, null, { timeout: 2000 })
        .catch(() => assert.fail(`${path} at ${width}: ${way} leaves focus behind a bar`));
    }
  });
};
/** Whether something else is over any of a control's middle, or its label's, from top to foot. Runs in the page. */
const covered = (control) => {
  const el = control.closest("label") ?? control;
  const { left, right, top, height } = el.getBoundingClientRect();
  const across = (Math.max(left, 0) + Math.min(right, innerWidth)) / 2;
  return [2, height / 2, height - 2].some((down) => !el.contains(document.elementFromPoint(across, top + down)));
};

/** In the narrowest window with a sidebar, a page is no wider than the window, and a log's lines can be read. */
const narrow = (browser) =>
  look(
    browser,
    "narrow",
    { viewport: { width: 683, height: 900 } },
    [
      ["account/profile", "main select"],
      ["settings/backups", "main li button"],
      ["settings/logs", ".lg-row"],
      ["settings/logs/request/d2ef25c4-c46c-40c3-9c95-a985bc69fb00", ".lg-row"],
      ["live/recordings/recorded", ".lv-srow"],
    ],
    async (page, path) => {
      const { wide, message } = await page.evaluate(() => ({
        wide: document.documentElement.scrollWidth - innerWidth,
        message: document.querySelector(".lg-msg")?.clientWidth ?? null,
      }));
      assert.equal(wide, 0, path + ": wider than the window");
      assert.ok(message === null || message > 200, path + ": no room for a log's message");
    },
  );

// WebKit on macOS uses Option+Tab to include links in keyboard navigation.
const tabKey = (browser) =>
  browser.browserType().name() === "webkit" && process.platform === "darwin" ? "Alt+Tab" : "Tab";

for (const engine of [chromium, webkit]) {
  const browser = await engine.launch();
  try {
    await touch(browser);
    await inSight(browser);
    await narrow(browser);
    for (const tv of [false, true]) {
      const mode = tv ? "TV" : "desktop";
      await journey(browser, mode + " shelf", "", tv, shelf);
      await journey(browser, mode + " guide", "live", tv, guide);
    }
    await journey(browser, "zoomed guide", "live", false, zoomedGuide);
    await journey(browser, "guide under a small player", "", false, guideUnderPlayer);
    await journey(browser, "tab order", "libraries/movies/box-sets", false, async ({ page, key }) => {
      const tabs = page.locator(".library-sections a");
      await tabs.first().focus();
      const tab = tabKey(browser);
      await key(tab, ".library-sections a");
      assert.ok(await tabs.nth(1).evaluate((el) => el === document.activeElement));
      await key("Shift+" + tab, ".library-sections a");
      assert.ok(await tabs.first().evaluate((el) => el === document.activeElement));
      await key("[");
      await page.locator("[data-tv=rail] button[aria-expanded=false]").waitFor();
      await key("ArrowLeft", "[data-tv=rail] a[aria-current]");
      await key("ArrowRight", ".library-sections a");
    });
    await journey(browser, "tab after pointer", "", false, async ({ page, key, until }) => {
      await page.locator(".resume-card").first().waitFor();
      await key("ArrowDown", ".resume-card");
      await key("ArrowDown", ".detail-link");
      await until("ArrowDown", ".poster-row .entry", 4);
      await key("ArrowRight", ".poster-row .entry");
      await page.mouse.move(350, 250);
      await page.waitForFunction(() => document.activeElement === document.body);
      // Tab carries on from the card the pointer hid, not from the top of the page.
      const tab = tabKey(browser);
      await key(tab, ".poster-row a, .poster-row button");
    });
    await journey(browser, "search", "", false, async ({ page, key, focus }) => {
      await page.locator(".resume-card").first().waitFor();
      await key("ArrowDown", ".resume-card");
      await key("ArrowUp", ".resume-hide");
      await key("ArrowUp", "[role=search] input");
      await page.keyboard.type("the");
      await page.locator("main .search-kind a[href]").first().waitFor();
      await key("ArrowLeft", "[role=search] input");
      assert.equal(await page.evaluate(() => document.activeElement.selectionStart), 2);
      await key("ArrowDown", "main .search-kind a[href]");
      await page.locator("[role=search] input").click();
      await key("ArrowDown");
      await focus("[role=search] input");
    });
    await journey(browser, "player overlays", "", true, async ({ page, focus, key, pad }) => {
      await page.route("**/*.mp4*", serveSilence);
      await focus(".resume-card");
      await key("Enter", ".p-play");
      const player = page.url();
      await key("q", ".p-queue .p-button");
      await key("ArrowDown", ".p-queue .q-btn");
      await pad(1);
      await page.locator(".p-queue").waitFor({ state: "hidden" });
      await focus(".p-qbtn, .p-play");
      await key("?", ".p-help .p-button");
      await pad(1);
      await page.locator(".p-help").waitFor({ state: "hidden" });
      await focus(".p-qbtn, .p-play");
      assert.equal(page.url(), player);
    });
    await journey(browser, "appearance", "account/profile/appearance", true, async ({ page, focus, key, until }) => {
      await page.locator("input[name=look-palette][value=tide]").waitFor({ state: "attached" });
      // The page scrolls itself to Appearance, so it opens on what shows there: not on its
      // area's link, now out of sight, nor in the Name field.
      await focus("[data-nav-rows] :is(a, button, input:not([type=text]))");
      const box = await page.evaluate(() => document.activeElement.getBoundingClientRect().toJSON());
      assert.ok(box.top >= 0 && box.bottom <= page.viewportSize().height, "focus opens in sight");
      await until("ArrowDown", "[name=look-palette]");
      // Into a set of choices: on the chosen one, and Left and Right choose along it.
      await focus("input[name=look-palette][value=bosh]:checked");
      await key("ArrowRight", "input[name=look-palette]:checked:not([value=bosh])");
      await key("ArrowLeft", "input[name=look-palette][value=bosh]:checked");
    });
    await journey(browser, "account administration", "settings/users", true, async ({ page, focus, key, until }) => {
      const guest = page.locator('a[href$="/settings/users/a/demo-guest"]');
      await guest.waitFor();
      await focus('[data-tv=list] a[href$="/settings/users"]');
      // Right never climbs into the top bar, and Left comes back to this area.
      await key("ArrowRight", "[data-nav-rows] :is(a, button)");
      await key("ArrowLeft", '[data-tv=list] a[href$="/settings/users"]');
      await key("ArrowRight", "[data-nav-rows] :is(a, button)");
      await until("ArrowDown", "input[value=all]");
      await key("ArrowRight", "input[value=admins]:checked");
      await guest.waitFor({ state: "hidden" });
      await page.locator('a[href$="/settings/users/a/demo-account"]').waitFor();
      await key("ArrowLeft", "input[value=all]:checked");
      await guest.waitFor();
    });
    await journey(browser, "sidebar return", "", true, async ({ focus, key }) => {
      // Remove hides once its card loses focus: Right from the sidebar still returns to the page.
      await focus(".resume-card");
      await key("ArrowUp", ".resume-hide");
      await key("ArrowLeft", "[data-tv=rail] a[aria-current]");
      await key("ArrowRight", ".resume-card, .resume-hide");
    });
    await journey(browser, "activity", "", true, async ({ page, focus, key, until }) => {
      // Activity is the sidebar's, above Settings: chosen there, it's marked current and keeps focus.
      await focus(".resume-card");
      await key("ArrowLeft", "[data-tv=rail] a[aria-current]");
      await until("ArrowDown", '[data-tv=rail] a[href$="/activity"]');
      await key("Enter", '[data-tv=rail] a[href$="/activity"][aria-current=page]');
      await page.locator(".act-tabs a[aria-current=page]").waitFor();
      assert.equal(await page.locator('main a[href$="/settings"]').count(), 0, "no link back to Settings");
      await key("ArrowDown", '[data-tv=rail] a[href$="/settings"]');
      await key("ArrowUp", '[data-tv=rail] a[href$="/activity"]');
      // Right goes into the page on its current tab, and Left comes back.
      await key("ArrowRight", ".act-tabs a[aria-current=page]");
      await key("ArrowLeft", '[data-tv=rail] a[href$="/activity"]');
      // What's playing sits at the row's end in the open sidebar.
      const gap = await page.evaluate(() => {
        const link = document.activeElement;
        const count = link.querySelector(".rail-count");
        return count && link.getBoundingClientRect().right - count.getBoundingClientRect().right;
      });
      assert.ok(gap !== null && gap >= 0 && gap < 40, "the count is " + gap + "px from the row's end");
      // Another tab chosen: Right from the sidebar lands on it, not on the tab focus left from.
      await key("ArrowRight", ".act-tabs a[aria-current=page]");
      await key("ArrowRight", '.act-tabs a[href$="/activity/tasks"]');
      await key("Enter", '.act-tabs a[href$="/activity/tasks"][aria-current=page]');
      await key("ArrowLeft", ".act-tabs a:not([aria-current])");
      await key("ArrowLeft", '[data-tv=rail] a[href$="/activity"]');
      await key("ArrowRight", '.act-tabs a[href$="/activity/tasks"][aria-current=page]');
      // With no kind of work to list, what's under the list is next: the last 24 hours' table.
      await page.locator(".tasks-sec summary").waitFor();
      await key("ArrowDown", ".tasks-sec summary");
      await key("ArrowUp", '.act-tabs a[href$="/activity/tasks"]');
    });
    await journey(browser, "activity tasks", "activity/tasks", true, async ({ page, focus, key, until }) => {
      // The list's only actions are at the far right, and are met all the same: Down from the tabs, then Up again.
      const tab = '.act-tabs a[href$="/activity/tasks"]';
      const row = (name) => `.wl-row[aria-labelledby=wl-${name}] .wl-acts *`;
      await focus(tab);
      await page.locator(row("moving")).waitFor();
      const [from, to] = await page.evaluate(
        (selectors) => selectors.map((s) => document.querySelector(s).getBoundingClientRect().toJSON()),
        [tab, row("moving")],
      );
      assert.ok(to.left > from.right, "the first action is right of its tab");
      await key("ArrowDown", row("moving"));
      await key("ArrowUp", tab);
      await key("ArrowDown", row("moving"));
      await key("ArrowDown", row("scans"));
      await key("ArrowDown", row("reading"));
      // Under the list: Past runs' filters. Back up, every row again.
      await until("ArrowDown", ".tk-filters :is(select, input)");
      await until("ArrowUp", row("reading"));
      await key("ArrowUp", row("scans"));
      await key("ArrowUp", row("moving"));
      await key("ArrowUp", tab);
      // A button that goes leaves focus on its row's name: the row's others are along from it.
      await page.locator("#wl-scans").focus();
      await key("ArrowRight", row("scans"));
      await page.locator("#wl-scans").focus();
      await key("ArrowDown", row("reading"));
    });
    await journey(browser, "settings rows", "settings/playback", true, async ({ page, focus, key, until }) => {
      await focus('[data-tv=list] a[href$="/settings/playback"]');
      await page.locator("[data-nav-rows] :is(button, input, select)").first().waitFor();
      await key("ArrowRight", "[data-nav-rows] :is(a, button, input, select)");
      // Down the whole form: every stop is in the form, never the list or the top bar.
      const seen = new Set();
      for (let i = 0; i < 40; i++) {
        await page.keyboard.press("ArrowDown");
        const at = await page.evaluate(() => {
          const here = document.activeElement;
          const box = here.getBoundingClientRect();
          return { inside: !!here.closest("[data-nav-rows]"), id: here.outerHTML, top: box.top, bottom: box.bottom };
        });
        assert.ok(at.inside, "Down left the form for " + at.id);
        assert.ok(at.top >= 0 && at.bottom <= page.viewportSize().height, "focus out of sight on " + at.id);
        if (seen.has(at.id)) break;
        seen.add(at.id);
      }
      assert.ok(seen.size > 3, "the form has rows to walk");
      // Right at a row's end stays; Left from its start returns to the area.
      for (let i = 0; i < 6; i++) await page.keyboard.press("ArrowRight");
      assert.ok(await page.evaluate(() => !!document.activeElement.closest("[data-nav-rows]")));
      await until("ArrowLeft", '[data-tv=list] a[href$="/settings/playback"]');
      // Choosing another area keeps focus on it.
      await key("ArrowUp", "[data-tv=list] a");
      const href = await page.evaluate(() => document.activeElement.getAttribute("href"));
      await page.keyboard.press("Enter");
      await focus(`[data-tv=list] a[href="${href}"][aria-current=page]`);
    });
    // The last page listed, on a screen too short for the list: the list scrolls, and the page stays at its top.
    await journey(browser, "settings list", "settings/logs", true, async ({ page, focus, key, until }) => {
      await page.setViewportSize({ width: 960, height: 540 });
      await focus('[data-tv=list] a[href$="/settings/logs"]');
      await page.locator(".lg-row").last().waitFor();
      const seen = () =>
        page.evaluate(() => {
          const list = document.querySelector("[data-tv=list]").getBoundingClientRect();
          const link = document.activeElement.getBoundingClientRect();
          const bar = document.querySelector("header[data-tv=bar]").getBoundingClientRect().bottom;
          const whole = (box, top, bottom) => box.top >= top && box.bottom <= bottom;
          return {
            page: window.scrollY,
            heading: whole(document.querySelector("main h1").getBoundingClientRect(), bar, innerHeight),
            // Its ring reaches 8px past it.
            link: whole(link, list.top + 7, list.bottom - 7) && list.bottom <= innerHeight,
          };
        });
      const top = { page: 0, heading: true, link: true };
      await page.waitForFunction(() => document.querySelector("[data-tv=list]").scrollTop > 0);
      assert.deepEqual(await seen(), top);
      const newest = () =>
        page.evaluate(() => [...document.querySelectorAll(".lg-row")].at(-1).getBoundingClientRect().bottom);
      assert.ok((await newest()) <= 540, "the newest line is on the screen");
      const links = await page.locator("[data-tv=list] a").count();
      for (let i = 1; i < links; i++) {
        await key("ArrowUp", "[data-tv=list] a");
        assert.deepEqual(await seen(), top, "after Up " + i);
      }
      assert.equal(
        await page.evaluate(() => document.querySelector("[data-tv=list]").scrollTop),
        0,
        "back to its start",
      );
      // In the filters the newest line is still in sight.
      await key("ArrowRight", "[data-nav-rows] :is(a, button)");
      for (let i = 0; i < 3; i++) {
        await key("ArrowDown", "[data-nav-rows] :is(a, button, select, input)");
        assert.ok((await newest()) <= 540, "the newest line is on the screen from the filters");
      }
      // Left from an earlier line and Right again: on that line, still in sight.
      await until("ArrowDown", ".lg-row");
      await key("ArrowUp", ".lg-row");
      await key("ArrowUp", ".lg-row");
      const line = await page.evaluateHandle(() => document.activeElement);
      await key("ArrowLeft", "[data-tv=list] a");
      assert.equal(await page.evaluate(() => window.scrollY), 0, "out of the lines, the page is at its top");
      await key("ArrowRight", ".lg-row");
      await page.waitForFunction((line) => {
        const lines = line.closest(".lg-scroll").getBoundingClientRect();
        const box = line.getBoundingClientRect();
        return line === document.activeElement && box.top >= lines.top - 1 && box.bottom <= lines.bottom + 1;
      }, line);
      const jump = await page.locator(".lg-jump").boundingBox();
      assert.ok(jump.y + jump.height <= 541, "Jump to newest is on the screen with the lines");
      // Followed again, the newest is on the screen from the list. A pointer's press on it opens it, where it is.
      await page.locator(".lg-jump").evaluate((button) => button.click());
      await key("ArrowLeft", "[data-tv=list] a");
      await page.waitForFunction(
        () => [...document.querySelectorAll(".lg-row")].at(-1).getBoundingClientRect().bottom <= 540,
      );
      const last = await page.locator(".lg-row").last().boundingBox();
      await page.mouse.click(last.x + last.width / 2, last.y + last.height / 2);
      await page.locator(".lg-row[aria-expanded=true]").waitFor();
      // Back to the page a link was chosen on: that link is in sight in the list.
      await page.goto(new URL("settings/libraries", base).href);
      await focus('[data-tv=list] a[href$="/settings/libraries"]');
      await until("ArrowDown", '[data-tv=list] a[href$="/settings/logs"]');
      await page.keyboard.press("Enter");
      await page.locator(".lg-row").last().waitFor();
      await page.goBack();
      await page.locator('[data-tv=list] a[href$="/settings/libraries"][aria-current]').waitFor();
      await focus('[data-tv=list] a[href$="/settings/logs"]');
      await page.waitForFunction(() => {
        const list = document.querySelector("[data-tv=list]").getBoundingClientRect();
        const link = document.activeElement.getBoundingClientRect();
        return link.top >= list.top + 7 && link.bottom <= list.bottom - 7;
      });
    });
    await journey(browser, "settings dialog", "settings/users", true, async ({ page, focus, key }) => {
      await page.locator('a[href$="/settings/users/a/demo-guest"]').waitFor();
      await focus('[data-tv=list] a[href$="/settings/users"]');
      // The first button that asks its question in a dialog.
      const opener = await page.evaluate(async () => {
        for (const button of document.querySelectorAll("[data-nav-rows] button")) {
          button.focus();
          button.click();
          await new Promise((done) => setTimeout(done, 200));
          if (document.querySelector("dialog[open]")) return button.textContent;
        }
      });
      assert.ok(opener, "a button on Users opens a dialog");
      await page.locator("dialog[open]").waitFor();
      // Arrows stay in the dialog, and closing it returns focus to its button.
      for (const arrow of ["ArrowDown", "ArrowDown", "ArrowRight", "ArrowUp", "ArrowLeft"]) {
        await page.keyboard.press(arrow);
        assert.ok(
          await page.evaluate(() => !!document.activeElement.closest("dialog[open]")),
          arrow + " left the dialog",
        );
      }
      await page.keyboard.press("Escape");
      await page.locator("dialog[open]").waitFor({ state: "detached" });
      await focus("[data-nav-rows] button");
      assert.equal(await page.evaluate(() => document.activeElement.textContent), opener);
    });
    await journey(browser, "offline", "my-list", true, async ({ page, key }) => {
      await page.locator(".dl-empty").waitFor();
      await page.locator(".dl-offline-line").waitFor();
      await key("ArrowLeft", ".dl-page summary");
      await key("ArrowLeft", "[data-tv=rail] a[aria-current]");
      await key("ArrowRight", ".dl-page summary");
      assert.equal(new URL(page.url()).pathname, "/downloads");
      // The session expired while offline. Reconnecting should check it and open sign-in without a click or reload.
      await page.route("**/api/v1/auth/setup", (route) => route.fulfill({ json: { needed: false } }));
      await page.route("**/api/v1/me", (route) => route.fulfill({ status: 401, json: { error: "unauthorized" } }));
      await page.route("**/api/v1/server", (route) => route.fulfill({ json: { version: "test" } }));
      const documentBefore = await page.locator("html").elementHandle();
      await page.evaluate(() => window.dispatchEvent(new Event("online")));
      await page.locator('input[name="name"]').waitFor();
      assert.equal(new URL(page.url()).pathname, "/sign-in");
      assert.ok(await documentBefore.evaluate((el) => el === document.documentElement));
    });
    await journey(browser, "undo", "", true, async ({ page, focus, key }) => {
      await focus(".resume-card");
      const count = await page.locator(".resume-hide").count();
      // A second press as Undo takes focus, from the page itself: one sent from here can come too late to be quick.
      await page.evaluate(() => {
        window.again = new Promise((done) =>
          document.addEventListener("focusin", ({ target }) => {
            if (target.matches(".home-continue .link-button")) done(window.pressPad(0));
          }),
        );
      });
      for (let i = 0; i < count; i++) {
        await key("ArrowUp", ".resume-hide");
        await key("Enter", i === count - 1 ? ".home-continue .link-button" : ".resume-card");
      }
      await page.evaluate(() => window.again);
      await focus(".home-continue .link-button");
      assert.equal(await page.locator(".home-continue .resume-card").count(), 0, "a second quick press undid it");
      await key("Enter", ".resume-card");
      // Only Continue watching's cards: Coming soon's cards look the same.
      assert.equal(await page.locator(".home-continue .resume-card").count(), 1);
    });
    await journey(browser, "dropdown", "libraries/movies/collections", true, async ({ page, pad, focus }) => {
      const select = page.locator("main select:visible").first();
      await select.focus();
      const original = await select.inputValue();
      for (const button of [1, 0]) {
        await pad(0);
        await focus(".tv-select [aria-current]");
        await pad(13);
        await focus(".tv-select button:not([aria-current])");
        await pad(button);
        await focus("select");
        assert.equal((await select.inputValue()) === original, button === 1);
      }
    });
    await journey(browser, "large grid", "libraries/movies", true, async ({ page, key, focus }) => {
      // The grid's loading placeholders are entries too. Only a poster link can take focus.
      const first = page.locator(".poster-grid a.entry[href]").first();
      await first.focus();
      const origin = await first.getAttribute("href");
      for (const direction of ["ArrowDown", "ArrowUp"]) {
        for (let i = 0; i < 18; i++) {
          const previous = await page.locator(".entry:focus").getAttribute("href");
          await key(direction, ".poster-grid .entry");
          await page.waitForFunction((prev) => document.activeElement.getAttribute("href") !== prev, previous);
        }
        await focus(".poster-grid .entry");
        assert.equal((await page.locator(".entry:focus").getAttribute("href")) === origin, direction === "ArrowUp");
      }
    });
    await journey(browser, "conflict", "live/recordings", true, async ({ page, focus, key }) => {
      await page.locator(".lv-clash-sum").waitFor();
      await focus("a");
      await key("ArrowDown", ".lv-clash-sum");
      await key("Enter");
      await key("ArrowDown", ".lv-fix");
      const first = await page.locator(".lv-fix:focus").innerText();
      await key("ArrowRight", ".lv-fix");
      assert.notEqual(await page.locator(".lv-fix:focus").innerText(), first);
    });
    await journey(browser, "retry", "my-list", true, async ({ page, focus, key }) => {
      await page.getByRole("button", { name: "Try again" }).and(page.locator(":focus")).waitFor();
      await key("Enter");
      await page.waitForFunction(() => !!window.releaseList);
      await key("ArrowLeft", "[data-tv=rail] [aria-current]");
      await key("ArrowUp", '[data-tv=rail] a[href="/demo/"]');
      await page.evaluate(() => window.releaseList());
      await page.getByRole("link", { name: "Wing It!" }).first().waitFor();
      await focus('[data-tv=rail] a[href="/demo/"]');
    });
  } finally {
    await browser.close();
  }
}
