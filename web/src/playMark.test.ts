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

test("each round play mark drops the plain mark's borders", () => {
  const round = new Set<string>();
  const borderless = new Set<string>();
  for (const sheet of sheets) {
    for (const d of declarations(readFileSync(here + sheet, "utf8"))) {
      for (const selector of (d.within.at(-1) ?? "").split(",").map((s) => s.trim())) {
        if (!/\.play-mark$/.test(selector) || selector === ".play-mark") continue;
        if (d.property === "border-radius") round.add(`${sheet}: ${selector}`);
        if (/^border(-width)?$/.test(d.property) && /^(0|none)$/.test(d.value)) borderless.add(`${sheet}: ${selector}`);
      }
    }
  }
  expect(round.size).toBeGreaterThan(1);
  for (const mark of round) expect(borderless.has(mark), mark).toBe(true);
});
