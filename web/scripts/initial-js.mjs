import { readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { JSDOM } from "jsdom";

const limit = 250_000;

export function initialScripts(folder) {
  const origin = "https://bosh.test";
  const { document } = new JSDOM(readFileSync(join(folder, "index.html"), "utf8"), { url: origin }).window;
  const scripts = new Map();
  for (const tag of document.querySelectorAll(
    'script[src], link[rel~="modulepreload" i], link[rel~="preload" i][as="script" i]',
  )) {
    const url = new URL(tag.src ?? tag.href);
    if (url.origin !== origin) throw Error(`Expected a local script: ${url.href}`);
    // A query changes the browser's cache key. A fragment stays in the page.
    const key = url.pathname + url.search;
    if (scripts.has(key)) continue;
    const path = join(folder, url.pathname);
    const file = statSync(path);
    if (!file.isFile()) throw Error(`Missing script: ${url.pathname}`);
    // The build skips compression for small files and those that barely shrink.
    scripts.set(key, statSync(path + ".br", { throwIfNoEntry: false })?.size ?? file.size);
  }
  if (!document.querySelector('script[type="module"][src]')) throw Error("Missing client entry script");
  return scripts;
}

export function checkBudget(bytes) {
  const report = `Initial JavaScript: ${bytes} bytes (Brotli where available), limit ${limit}.`;
  if (bytes > limit) throw Error(`${report} Exceeds the initial JavaScript limit.`);
  return report;
}

// Run after a build: bun scripts/initial-js.mjs [folder]. Packaging builds don't, so they never fail on size.
if (import.meta.main) {
  let total = 0;
  for (const [name, bytes] of initialScripts(process.argv[2] ?? "dist")) {
    console.log(bytes, name);
    total += bytes;
  }
  console.log(checkBudget(total));
}
