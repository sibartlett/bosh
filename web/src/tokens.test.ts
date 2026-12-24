// The other writing systems' rules in tokens.css: a line height set there
// is a default, so it sits in a cascade layer, where a title's own line
// height (a utility, or the base layer's h1) still wins (#227). Unlayered,
// it would beat every layered rule, whatever their selectors.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { declarations } from "./sourceChecks";

const tokens = readFileSync(fileURLToPath(import.meta.url).replace(/tokens\.test\.ts$/, "tokens.css"), "utf8");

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
  expect(selector).toContain(":where([lang]:not(html):is(");
});

/** `text` cut at each `mark` that no bracket holds. */
function cut(text: string, mark: string): string[] {
  const parts = [""];
  let depth = 0;
  for (const char of text) {
    if (char === "(" || char === "[") depth++;
    if (char === ")" || char === "]") depth--;
    if (char === mark && depth === 0) parts.push("");
    else parts[parts.length - 1] += char;
  }
  return parts.map((part) => part.trim());
}

test("no script's tokens are looked for on every element drawn", () => {
  // Chrome works a bare :lang() out for each element from its ancestors: the
  // guide couldn't scroll for them. Each selector that sets a token starts
  // the part that picks its element with a list of attributes.
  const selectors = declarations(tokens)
    .filter((d) => d.property.startsWith("--"))
    .flatMap((d) => {
      const [outer = "", inner = "&"] = d.within.filter((w) => !w.startsWith("@"));
      return cut(inner.replace("&", outer), ",");
    })
    .filter((selector) => selector.includes(":lang("));
  expect(selectors.length).toBeGreaterThan(0);
  for (const selector of selectors) {
    const list = /^:(?:where|is)\(([^()]*)\)/.exec(cut(selector, " ").at(-1)!)?.[1] ?? "";
    expect(
      cut(list, ",").every((entry) => entry.startsWith("[")),
      selector,
    ).toBe(true);
  }
});
