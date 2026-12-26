import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, onTestFinished, test } from "vitest";
import { checkBudget, initialScripts } from "./initial-js.mjs";

function build(html) {
  const folder = mkdtempSync(join(tmpdir(), "bosh-web-"));
  onTestFinished(() => rmSync(folder, { recursive: true, force: true }));
  writeFileSync(join(folder, "index.html"), html);
  return folder;
}

test("counts the entry, classic scripts and preloads once, with the bytes served", () => {
  const folder = build(`
    <script src="/theme.js"></script>
    <script type="module" src="./app.js"></script>
    <link href="/app.js" rel="modulepreload">
    <link href="/shared.js?v=1" rel="modulepreload">
    <link href="/shared.js?v=1#again" rel="modulepreload">
    <link href="/shared.js?v=2" rel="modulepreload">
    <link rel="preload" href="more.js" as="script">
    <link rel="preload" href="font.woff2" as="font">
    <link rel="stylesheet" href="app.css">
    <link rel="prefetch" href="later.js">`);
  for (const name of ["theme.js", "app.js", "shared.js", "more.js", "later.js"]) {
    writeFileSync(join(folder, name), "plain");
  }
  writeFileSync(join(folder, "app.js.br"), "br");
  expect(Object.fromEntries(initialScripts(folder))).toEqual({
    "/theme.js": 5,
    "/app.js": 2,
    "/shared.js?v=1": 5,
    "/shared.js?v=2": 5,
    "/more.js": 5,
  });
});

test("fails if the entry disappears or a referenced file is missing", () => {
  const missing = build('<script type="module" src="missing.js"></script>');
  const empty = build("");
  expect(() => initialScripts(missing)).toThrow(/missing.js/);
  expect(() => initialScripts(empty)).toThrow(/entry/);
});

test("accepts the temporary ceiling and fails on one more byte", () => {
  expect(checkBudget(351_000)).toContain("target 250000");
  expect(() => checkBudget(351_001)).toThrow(/Exceeds/);
});
