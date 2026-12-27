// From the repository root, with the built client and debug server.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { chromium } from "../../site/node_modules/playwright-core/index.mjs";
import { addMovies, until, withServer } from "../../tools/benchmark-server.mjs";

const posters = 300;
const total = 50000;
const title = (n) => "Aster" + String(n).padStart(5, "0");

async function fixture(folder, api) {
  const root = join(folder, "movies");
  mkdirSync(root);
  const generate = (filter, frames, file) =>
    execFileSync("ffmpeg", ["-nostdin", "-v", "error", "-f", "lavfi", "-i", filter, "-frames:v", String(frames), file]);
  const clip = join(folder, "clip.mp4");
  generate("testsrc2=size=160x90", 1, clip);
  generate("testsrc2=size=600x900,hue=h=n*11", posters, join(root, "Aster%05d-poster.jpg"));
  // Number the free box so the scanner sees a distinct file for each poster.
  const video = readFileSync(clip);
  const box = Buffer.alloc(12 + ((-video.length - 12) & 7));
  box.writeUInt32BE(box.length);
  box.write("free", 4);
  const data = Buffer.concat([video, box]);
  for (let n = 1; n <= posters; n++) {
    data.writeUInt32LE(n, data.length - 4);
    writeFileSync(join(root, title(n) + ".mp4"), data);
  }
  const { id } = await addMovies(api, "Movies", root);
  const path = "libraries/" + id;
  await until(async () => (await api(path + "/works?limit=1")).total === posters, 600);
  const db = new DatabaseSync(join(folder, "data", "bosh.db"));
  try {
    const ready = db.prepare("SELECT count(*) n FROM artwork WHERE chosen AND blob IS NOT NULL");
    await until(() => ready.get().n === posters, 600);
    // Only the prefix reached in the trial needs real files and art.
    db.exec(`PRAGMA busy_timeout=5000;
      BEGIN IMMEDIATE;
      WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<${total - posters}),
        films AS (SELECT unhex(printf('%032x',n)) id,printf('Zenith%05d',n) title FROM numbers)
      INSERT INTO works(id,kind,root_id,language,title,sort_title,origin,seq)
        SELECT id,'movie',id,'en',title,lower(title),'provider',0 FROM films;
      INSERT INTO library_works(library_id,work_id,root_id,kind,copies,reachable)
        SELECT libraries.id,works.id,works.id,works.kind,1,1 FROM works CROSS JOIN libraries WHERE origin='provider';
      ANALYZE;
      COMMIT;`);
  } finally {
    db.close();
  }
  const first = await api(path + "/works?limit=200");
  assert.equal(first.total, total);
  const second = await api(path + "/works?limit=100&after=" + encodeURIComponent(first.next));
  const items = [...first.items, ...second.items];
  assert.equal(items.length, posters);
  for (const [i, item] of items.entries()) {
    assert.equal(item.title, title(i + 1));
    assert.equal(item.poster.width, 600);
  }
  assert.equal(new Set(items.map((item) => item.poster.hash)).size, posters);
  return "/" + path;
}

async function swipe(cdp) {
  await cdp.send("Input.synthesizeScrollGesture", {
    x: 180,
    y: 710,
    yDistance: -550,
    speed: 2400,
    gestureSourceType: "touch",
  });
}

async function start(cdp, page) {
  const decode = [];
  const collect = ({ value }) => {
    for (const event of value) if (event.name === "Decode Image" && event.dur) decode.push(event.dur);
  };
  cdp.on("Tracing.dataCollected", collect);
  await cdp.send("Tracing.start", { categories: "disabled-by-default-devtools.timeline" });
  const read = async () =>
    Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map(({ name, value }) => [name, value]));
  const before = await read();
  await page.evaluate(() => {
    const frames = [],
      input = [];
    let previous, frame;
    const tick = (now) => {
      if (previous) frames.push(Math.round((now - previous) * 10) / 10);
      previous = now;
      frame = requestAnimationFrame(tick);
    };
    const eventName = document.documentElement.matches(".tv") ? "keydown" : "touchstart";
    const record = (e) => {
      requestAnimationFrame(() => requestAnimationFrame(() => input.push(Math.round(performance.now() - e.timeStamp))));
    };
    document.addEventListener(eventName, record, { passive: true });
    frame = requestAnimationFrame(tick);
    window.stopMeasurement = () => {
      cancelAnimationFrame(frame);
      document.removeEventListener(eventName, record);
      delete window.stopMeasurement;
      return { frames, input, y: Math.round(scrollY) };
    };
  });
  return async () => {
    const result = await page.evaluate(() => window.stopMeasurement());
    const after = await read();
    const complete = once(cdp, "Tracing.tracingComplete");
    await cdp.send("Tracing.end");
    const [trace] = await complete;
    assert.ok(!trace.dataLossOccurred);
    cdp.off("Tracing.dataCollected", collect);
    const ms = (key) => Math.round((after[key] - before[key]) * 1000);
    return { ...result, decode, script: ms("ScriptDuration"), task: ms("TaskDuration"), layout: ms("LayoutDuration") };
  };
}

async function memory(cdp, page, visits) {
  await cdp.send("HeapProfiler.collectGarbage");
  const { usedSize } = await cdp.send("Runtime.getHeapUsage");
  const { nodes, jsEventListeners } = await cdp.send("Memory.getDOMCounters");
  return { visits, usedSize, nodes, jsEventListeners, cells: await page.locator(".poster-grid li").count() };
}

async function revisit(page, phone, i) {
  const { name, top, x, y } = await page.evaluate(
    ({ phone, i }) => {
      let card = document.activeElement;
      if (phone) {
        const visible = [...document.querySelectorAll(".poster-grid a.entry")].filter((a) => {
          const r = a.getBoundingClientRect();
          return r.top > 70 && r.bottom < innerHeight - 75;
        });
        card = visible[i % visible.length];
      }
      const { x, y, width } = card.getBoundingClientRect();
      return {
        name: card.querySelector("strong").textContent,
        top: card.closest("li").getBoundingClientRect().top,
        x: x + width / 2,
        y: y + 100,
      };
    },
    { phone, i },
  );
  const start = performance.now();
  if (phone) await page.touchscreen.tap(x, y);
  else await page.keyboard.press("Enter");
  await page.getByRole("heading", { name, exact: true, level: 1 }).waitFor();
  const opened = performance.now();
  await page.goBack();
  await page.waitForFunction(
    ({ name, top }) => {
      const card = document.activeElement;
      return (
        card.matches(".poster-grid a.entry") &&
        card.querySelector("strong").textContent === name &&
        Math.abs(card.closest("li").getBoundingClientRect().top - top) < 6
      );
    },
    { name, top },
  );
  return [Math.round(opened - start), Math.round(performance.now() - opened)];
}

async function trial(browser, context, origin, path, phone, run) {
  const client = await browser.newContext({
    baseURL: origin,
    locale: "en-US",
    serviceWorkers: "block",
    storageState: await context.storageState(),
    viewport: phone ? { width: 390, height: 844 } : { width: 1920, height: 1080 },
    isMobile: phone,
    hasTouch: phone,
    deviceScaleFactor: phone ? 2 : 1,
  });
  const page = await client.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(10000);
  const cdp = await client.newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 4 });
  await cdp.send("Performance.enable");
  await page.goto(path + (phone ? "" : "?tv=1"));
  const link = page.locator(".poster-grid a.entry").first();
  await link.waitFor();
  await delay(600);
  assert.equal(await page.locator("html.tv").count(), Number(!phone));
  const columns = await page.locator(".poster-grid [data-index='0']").count();
  assert.equal(columns, phone ? 2 : 6);
  if (!phone) await link.focus();
  const stop = await start(cdp, page);
  const steps = phone ? 32 : 24;
  for (let i = 1; i <= steps; i++) {
    if (phone) await swipe(cdp);
    else {
      await page.keyboard.press("ArrowDown");
      await delay(320);
      assert.equal(
        await page.evaluate(() => document.activeElement.querySelector("strong")?.textContent),
        title(1 + i * columns),
      );
    }
  }
  await delay(600);
  const scroll = await stop();
  assert.equal(scroll.input.length, steps);
  assert.ok(scroll.decode.length > 0);
  // The measurement window isn't a deadline for the last posters.
  await page.waitForFunction(() =>
    [...document.querySelectorAll(".poster-grid img")].every((img) => img.complete && img.classList.contains("loaded")),
  );
  const cells = await page.locator(".poster-grid li").evaluateAll((elements) =>
    elements.map((el) => {
      const img = el.querySelector("img");
      return {
        pos: +el.ariaPosInSet,
        size: +el.ariaSetSize,
        name: el.querySelector("strong").textContent,
        width: new URL(img.currentSrc, location.href).searchParams.get("width"),
        ready: img.naturalWidth > 0,
        lazy: img.loading === "lazy" && img.decoding === "async" && img.getAttribute("alt") === "",
      };
    }),
  );
  assert.ok(cells.length < 100 && cells.at(-1).pos > 100);
  for (const [i, cell] of cells.entries()) {
    const pos = cells[0].pos + i;
    assert.deepEqual(cell, { pos, size: 200, name: title(pos), width: phone ? "480" : "240", ready: true, lazy: true });
  }
  const heap = [],
    visits = [];
  console.error({
    phone,
    run,
    script: scroll.script,
    task: scroll.task,
    y: scroll.y,
    decode: scroll.decode.length,
    cells: cells.length,
  });
  if (run === 0) {
    heap.push(await memory(cdp, page, 0));
    const edge = columns - 1;
    const period = 2 * edge;
    for (let i = 0; i < 128; i++) {
      if (!phone && i) {
        const right = (i - 1) % period < edge;
        await page.keyboard.press(right ? "ArrowRight" : "ArrowLeft");
        const at = 1 + steps * columns + edge - Math.abs((i % period) - edge);
        assert.equal(await page.evaluate(() => document.activeElement.querySelector("strong")?.textContent), title(at));
      }
      visits.push(await revisit(page, phone, i));
      if (visits.length % 16 === 0) {
        await delay(300);
        heap.push(await memory(cdp, page, visits.length));
        console.error(phone ? "phone" : "tv", visits.length, heap.at(-1).usedSize);
      }
    }
  }
  assert.deepEqual(errors, []);
  await client.close();
  return { phone, run, scroll, heap, visits, first: cells[0].pos, last: cells.at(-1).pos };
}

const browser = await chromium.launch();
const folder = mkdtempSync(join(tmpdir(), "bosh-grid-"));
try {
  await withServer(browser, folder, async ({ api, context, origin }) => {
    const path = await fixture(folder, api);
    const samples = [];
    for (let run = 0; run < 3; run++)
      for (const phone of [true, false]) {
        samples.push(await trial(browser, context, origin, path, phone, run));
      }
    console.log(JSON.stringify({ chromium: browser.version(), samples }));
  });
} finally {
  await browser.close();
  rmSync(folder, { recursive: true, force: true });
}
