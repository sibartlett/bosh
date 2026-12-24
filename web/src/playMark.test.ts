// Play's mark: a triangle drawn with borders (browse.css), or, over a
// picture, a circle with its triangle drawn inside: one look for them all,
// sized by the page it's on. The circle drops the triangle's borders: kept,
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

/** Whether a border's value draws none: a width of 0 or a style of none ("0", "0 solid transparent", "none"). */
function none(value: string): boolean {
  return value
    .replace(/!important$/, "")
    .trim()
    .split(/\s+/)
    .some((part) => /^(0([a-z]+)?|none)$/.test(part));
}

test("the one round play mark drops the plain mark's borders", () => {
  const round = new Set<string>();
  // Each mark's borders, in the order they're declared: the plain mark's
  // (`border-block`, `border-left`) dropped by `border` at once or side by side.
  const sides = new Map<string, Map<string, boolean>>();
  for (const sheet of sheets) {
    for (const d of declarations(readFileSync(here + sheet, "utf8"))) {
      for (const selector of selectors(d.within.at(-1) ?? "")) {
        if (!/\.play-mark(\.is-round)?$/.test(selector) || selector === ".play-mark") continue;
        if (d.property === "border-radius") round.add(`${sheet}: ${selector}`);
        const mark = `${sheet}: ${selector}`;
        const side = /^border(-(block|inline|top|bottom|left|right))?(-width)?$/.exec(d.property);
        if (!side) continue;
        const kept = sides.get(mark) ?? new Map<string, boolean>();
        sides.set(mark, kept);
        const off = none(d.value);
        if (side[2] === undefined) for (const s of ["block", "left", "right", "inline"]) kept.set(s, off);
        else kept.set(side[2], off);
      }
    }
  }
  expect([...round]).toEqual(["browse.css: .play-mark.is-round"]);
  for (const mark of round) {
    const kept = sides.get(mark);
    // The plain mark's borders: top and bottom, and left.
    expect(kept?.get("block") && kept.get("left"), mark).toBe(true);
    expect([...(kept?.values() ?? [])].every(Boolean), mark).toBe(true);
  }
});

test("a hovered download's picture box isn't the color its row turns", () => {
  const colors = new Map<string, string>();
  for (const d of declarations(readFileSync(`${here}downloads/downloads.css`, "utf8")))
    if (d.property === "background") colors.set(d.within.at(-1)!, d.value);
  const row = colors.get(":is(a, button).dl-main:hover");
  expect(row).toBeDefined();
  expect(colors.get(":is(a, button).dl-main:hover .dl-art") ?? colors.get(".dl-art")).not.toBe(row);
});
