// Run after building demo/dist with "node site/capture/layouts.mjs".
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const app = new URL("../../demo/dist/", import.meta.url);
const browser = await chromium.launch(
  process.env.BOSH_CHROME_PATH ? { executablePath: process.env.BOSH_CHROME_PATH } : { channel: "chrome" },
);
try {
  for (const width of [390, 1440, 1920]) {
    const page = await browser.newPage({
      viewport: { width, height: width === 390 ? 844 : 1080 },
      hasTouch: width === 390,
      isMobile: width === 390,
      serviceWorkers: "block",
    });
    await page.route("**/*", (route) => {
      const url = new URL(route.request().url());
      if (url.origin !== "https://bosh.test" || !url.pathname.startsWith("/demo/")) return route.abort();
      const file = new URL(route.request().isNavigationRequest() ? "index.html" : url.pathname.slice(6), app);
      return file.href.startsWith(app.href) ? route.fulfill({ path: fileURLToPath(file) }) : route.abort();
    });
    await page.addInitScript(() => {
      window.boshCaptureTransport = (transport) => async (input, options) => {
        const path = new URL(input.url || input, location.href).pathname;
        const mode = new URL(location.href).searchParams.get("mode");
        const response = await transport(input, options);
        if (!path.endsWith("/home") && !path.endsWith("/libraries")) return response;
        const data = await response.json();
        if (path.endsWith("/home")) {
          await new Promise((resolve) => {
            window.releaseHome = resolve;
          });
          if (mode === "full") data.rows = data.rows.filter((row) => row.kind !== "continue_watching");
        } else if (mode === "full") {
          data.resume_layout = false;
          data.items.forEach((item) => (item.resume_layout = false));
        } else if (mode === "empty") {
          data.items = [];
        } else if (mode === "unknown" || mode === "repeat") {
          delete data.resume_layout;
          data.items.forEach((item) => delete item.resume_layout);
        }
        return Response.json(data);
      };
    });
    const measure = () =>
      page.evaluate(async () => {
        await document.fonts.ready;
        return [
          ".home-continue .resume-row",
          ".feature-hero",
          ".home .poster-row:not(.resume-row)",
          ".library .poster-row",
          ".library-sections",
        ].map((selector) => {
          const rect = document.querySelector(selector)?.getBoundingClientRect();
          return rect ? [Math.round(rect.y + scrollY), Math.round(rect.height)] : null;
        });
      });
    for (const [path, mode] of [
      ["", "unknown"],
      ["", "repeat"],
      ["", "resume"],
      ["", "full"],
      ["libraries/movies/recommended", "resume"],
      ["libraries/movies/recommended", "full"],
      ["", "empty"],
    ]) {
      await page.goto("https://bosh.test/demo/" + path + "?mode=" + mode + (width === 1920 ? "&tv" : ""));
      await page.waitForFunction(() => !!window.releaseHome);
      await page.locator(".home [data-skeleton],.library .skeleton").first().waitFor();
      const neutral = mode === "unknown" || mode === "empty";
      if (!neutral) await page.locator(".shelf.skeleton").first().waitFor();
      const before = await measure();
      await page.evaluate(() => window.releaseHome());
      await page.locator(".home [aria-busy=true],.shelf.skeleton").first().waitFor({ state: "detached" });
      if (neutral) assert.ok(before.every((value) => value === null));
      else {
        const after = await measure();
        assert.ok(before[path ? 3 : 2], width + " " + path + " " + mode + " missing poster row");
        assert.deepEqual(before, after, width + " " + path + " " + mode);
        if (!path && mode === "resume") await checkCaptions(page, width);
        if (path && mode === "resume") {
          // An outward ring gets clipped by the strip or covered by the next tab.
          const tabs = page.locator(".library-sections a");
          await tabs.first().focus();
          await page.keyboard.press("Tab");
          const inset = await tabs.nth(1).evaluate((tab) => {
            const style = getComputedStyle(tab);
            const ring = parseFloat(style.outlineWidth);
            return tab === document.activeElement && ring > 0 && ring + parseFloat(style.outlineOffset) <= 0;
          });
          assert.ok(inset, width + " library tab focus ring");
        }
      }
    }
    await page.close();
  }
} finally {
  await browser.close();
}

// A title can wrap without leaving a blank line above its facts or moving the next shelf.
async function checkCaptions(page, width) {
  for (const selector of [".resume-row .resume-card", ".shelf .entry:has(> small)"]) {
    const [short, long] = await page
      .locator(selector)
      .first()
      .evaluate((card) => {
        const title = card.querySelector(":scope > strong");
        const facts = title.nextElementSibling;
        const remove = card.closest(".resume-item")?.querySelector(".resume-hide");
        const original = [...title.childNodes];
        const measureTitle = (name) => {
          title.textContent = name;
          const box = title.getBoundingClientRect();
          return {
            height: card.getBoundingClientRect().height,
            title: box.height,
            removeOffset: remove?.getBoundingClientRect().top - box.top,
            gap: facts.getBoundingClientRect().top - box.bottom,
          };
        };
        const sizes = [measureTitle("Up"), measureTitle("A title long enough to wrap ".repeat(4))];
        title.replaceChildren(...original);
        return sizes;
      });
    const label = width + " " + selector;
    assert.ok(Math.abs(long.title - 2 * short.title) < 1, label + " title clamp");
    assert.ok(short.gap >= 0 && short.gap <= 4, label + " facts follow the title");
    assert.ok(Math.abs(short.height - long.height) < 1, label + " stable card height");
    if (width === 390 && selector.includes(".resume-card")) {
      for (const size of [short, long]) {
        assert.ok(Math.abs(size.removeOffset) < 1, label + " Remove aligns with the title");
      }
    }
  }
}
