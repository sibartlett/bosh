// Play's mark: a triangle drawn with borders (browse.css), or, where a
// stylesheet makes it a round button over a picture, a circle with its
// triangle drawn inside. That circle drops the triangle's borders: kept,
// they make it lopsided and push the triangle off its middle.
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { declarations } from "./sourceChecks";

const here = fileURLToPath(import.meta.url).replace(/playMark\.test\.ts$/, "");
const sheets = readdirSync(here, { recursive: true, encoding: "utf8" }).filter((path) => path.endsWith(".css"));

/** A selector list's selectors: split at its own commas, not those inside `:is(…)`. */
function selectors(list: string): string[] {
  const found: string[] = [];
  let depth = 0;
  let run = "";
  for (const char of list) {
    if (char === "(") depth++;
    else if (char === ")") depth--;
    if (char === "," && depth === 0) {
      found.push(run.trim());
      run = "";
    } else run += char;
  }
  return [...found, run.trim()];
}

/** Whether a border's value draws none: "0", "none", "0px 0", "0 none !important". */
function none(value: string): boolean {
  const parts = value
    .replace(/!important$/, "")
    .trim()
    .split(/\s+/);
  return parts.every((part) => /^(0([a-z]+)?|none)$/.test(part));
}

test("each round play mark drops the plain mark's borders", () => {
  const round = new Set<string>();
  const borderless = new Set<string>();
  for (const sheet of sheets) {
    for (const d of declarations(readFileSync(here + sheet, "utf8"))) {
      for (const selector of selectors(d.within.at(-1) ?? "")) {
        if (!/\.play-mark$/.test(selector) || selector === ".play-mark") continue;
        if (d.property === "border-radius") round.add(`${sheet}: ${selector}`);
        if (/^border(-width)?$/.test(d.property) && none(d.value)) borderless.add(`${sheet}: ${selector}`);
      }
    }
  }
  expect(round.size).toBeGreaterThan(1);
  for (const mark of round) expect(borderless.has(mark), mark).toBe(true);
});
