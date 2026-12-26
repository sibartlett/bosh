// From web/: node bench/run.mjs (see bench-results for setup).
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { build } from "vite";
import { chromium } from "../../site/node_modules/playwright-core/index.mjs";

const bundle = await build({
  configFile: false,
  logLevel: "error",
  define: { "process.env.NODE_ENV": '"production"' },
  build: { write: false, lib: { entry: "bench/screens.js", name: "screens", formats: ["iife"] } },
});
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  await page.route("**/*", (route) => route.fulfill({ contentType: "text/html", body: "<!doctype html>" }));
  await page.goto("https://bosh.test/");
  await page.addScriptTag({ content: bundle[0].output[0].code });
  const samples = {};
  for (let run = -3; run < 21; run++) {
    const results = await page.evaluate(() => screens.measure());
    if (run < 0) continue;
    for (const { step, ms, text } of results) {
      // Reusing an answer keeps its original serialization time.
      const kept = JSON.parse(text);
      for (const query of kept.state.queries) delete query.dehydratedAt;
      const hash = createHash("sha256").update(JSON.stringify(kept)).digest("hex").slice(0, 16);
      const row = (samples[step] ??= { step, count: kept.state.queries.length, chars: text.length, hash, times: [] });
      assert.equal(hash, row.hash);
      row.times.push(ms);
    }
  }
  console.log("Chromium", browser.version());
  console.table(
    Object.values(samples).map(({ times, ...row }) => ({
      ...row,
      median: times.sort((a, b) => a - b)[10].toFixed(1),
      p90: times[18].toFixed(1),
    })),
  );
} finally {
  await browser.close();
}
