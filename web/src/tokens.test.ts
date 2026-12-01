// The other writing systems' rules in tokens.css: a line height set there
// is a default, so it sits in a cascade layer, where a title's own line
// height (a utility, or the base layer's h1) still wins (#227). Unlayered,
// it would beat every layered rule, whatever their selectors.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

const tokens = readFileSync(fileURLToPath(import.meta.url).replace(/tokens\.test\.ts$/, "tokens.css"), "utf8");

/** Each declaration, with the selectors and at-rules it sits in, outermost first. */
function declarations(css: string): { within: string[]; property: string; value: string }[] {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const found: { within: string[]; property: string; value: string }[] = [];
  const within: string[] = [];
  let run = "";
  for (const char of text) {
    if (char === "{") {
      // Long selectors wrap, one part a line: read them as one line.
      within.push(run.trim().replace(/\s+/g, " ").replace(/\( /g, "(").replace(/ \)/g, ")"));
      run = "";
    } else if (char === ";" || char === "}") {
      const colon = run.indexOf(":");
      if (within.length && colon > 0 && !within.at(-1)!.startsWith("@")) {
        found.push({ within: [...within], property: run.slice(0, colon).trim(), value: run.slice(colon + 1).trim() });
      }
      run = "";
      if (char === "}") within.pop();
    } else {
      run += char;
    }
  }
  return found;
}

test("a script's taller lines are a layered default, not over every layer (#227)", () => {
  const set = declarations(tokens).filter(
    (d) => d.property === "line-height" && d.within.some((w) => w.includes(":lang(")),
  );
  expect(set.length).toBeGreaterThan(0);
  for (const d of set)
    expect(
      d.within.some((w) => w.startsWith("@layer")),
      d.within.join(" > "),
    ).toBe(true);
  const taller = set.find((d) => d.within.includes("@layer base") && d.value === "1.7");
  // Only where the language is given, and inherited from there: a rule on
  // every element would give a title's <bdi> 1.7 inside the title's 1.3.
  const selector = taller?.within.at(-1) ?? "";
  expect(selector.startsWith("body:where(:lang(")).toBe(true);
  expect(selector).toContain("[lang]:not(html))");
});
