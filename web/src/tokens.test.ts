// The other writing systems' rules in tokens.css: a line height set there
// is a default, so it sits in a cascade layer, where a title's own line
// height (a utility, or the base layer's h1) still wins (#227). Unlayered,
// it would beat every layered rule, whatever their selectors.
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { palettes } from "./shell/look";
import { declarations } from "./sourceChecks";

const read = (file: string) => readFileSync(fileURLToPath(import.meta.url).replace(/tokens\.test\.ts$/, file), "utf8");
const tokens = read("tokens.css");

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

test.each(["tokens.css", "shell/tv.css"])("no script's tokens in %s are looked for on every element drawn", (file) => {
  // Chrome works a bare :lang() out for each element from its ancestors: the
  // guide couldn't scroll for them. Each selector that sets a token starts
  // the part that picks its element with a list of attributes.
  const selectors = declarations(read(file))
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

/** A hex color's relative luminance (WCAG). */
function luminance(hex: string): number {
  const [r = 0, g = 0, b = 0] = [1, 3, 5].map((at) => {
    const part = parseInt(hex.slice(at, at + 2), 16) / 255;
    return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [low = 0, high = 0] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

/** `hex` under white (`on-night`) at `percent`, as color-mix with transparent draws it. */
function whitened(hex: string, percent: number): string {
  const parts = [1, 3, 5].map((at) => {
    const part = parseInt(hex.slice(at, at + 2), 16);
    return Math.round(part + ((255 - part) * percent) / 100);
  });
  return `#${parts.map((part) => part.toString(16).padStart(2, "0")).join("")}`;
}

test("the scrollbars' color is at 3:1 or more on what they sit on, in every theme, light and dark", () => {
  const themes = new Map<string, Map<string, string>>();
  for (const { within, property, value } of declarations(tokens)) {
    const theme = /^(?::root, )?\[data-palette="(\w+)"\]/.exec(within.at(-1)!)?.[1];
    if (theme) themes.set(theme, (themes.get(theme) ?? new Map<string, string>()).set(property, value));
  }
  expect([...themes.keys()]).toEqual(palettes);
  const onNight = Number(
    /--color-scrollbar-on-night: color-mix\(in srgb, var\(--color-on-night\) (\d+)%/.exec(tokens)?.[1],
  );
  for (const [theme, set] of themes) {
    const color = (name: string) => {
      const hexes = set.get(`--color-${name}`)?.match(/#[0-9a-f]{6}/g) ?? [];
      // A night color is one value, the same in both.
      return { light: hexes[0] ?? "", dark: hexes.at(-1) ?? "" };
    };
    // Chosen rows count too: a bar that floats over a list crosses them.
    for (const surface of ["paper", "sunken", "well", "raised", "tint-soft", "tint", "night"])
      for (const mode of ["light", "dark"] as const)
        expect(
          contrast(color("scrollbar")[mode], color(surface)[mode]),
          `${theme}, ${mode}, on ${surface}`,
        ).toBeGreaterThanOrEqual(3);
    // The player's panels, and their rows: hovered (8%, 10%) and chosen (14%).
    for (const row of [0, 8, 10, 14]) {
      const behind = whitened(color("night-raised").dark, row);
      expect(
        contrast(whitened(behind, onNight), behind),
        `${theme}, a ${row}% row in the player`,
      ).toBeGreaterThanOrEqual(3);
    }
  }
});

test("scrollbars take their color from the root, or on the player's panels, from one rule", () => {
  const src = fileURLToPath(import.meta.url).replace(/tokens\.test\.ts$/, "");
  const set = readdirSync(src, { recursive: true, encoding: "utf8" })
    .filter((file) => /\.(css|tsx?)$/.test(file) && !/\.test\./.test(file))
    .flatMap((file) => readFileSync(src + file, "utf8").match(/scrollbar-?color\b["']?\s*:[^;\]}]*/gi) ?? []);
  expect(set.sort()).toEqual([
    "scrollbar-color: var(--color-scrollbar) transparent",
    "scrollbar-color: var(--color-scrollbar-on-night) transparent",
  ]);
});

test("no focus ring is thinner than the one ring, 3px", () => {
  const folder = fileURLToPath(import.meta.url).replace(/tokens\.test\.ts$/, "");
  const rings = readdirSync(folder, { recursive: true, encoding: "utf8" })
    .filter((file) => file.endsWith(".css"))
    .flatMap((file) => {
      const all = declarations(readFileSync(folder + file, "utf8"));
      return all
        .filter((d) => d.property === "outline" && d.value.includes("--color-focus"))
        .map(({ value, within }) => {
          const rule = within.at(-1);
          // The guide's cells keep the width in a property of the same rule.
          const named = /^var\((--[\w-]+)\)/.exec(value)?.[1];
          const width = all.find((d) => d.property === named && d.within.at(-1) === rule)?.value ?? value;
          return { at: `${file}: ${rule}`, width: parseFloat(width) };
        });
    });
  expect(rings.length).toBeGreaterThan(0);
  expect(rings.filter((ring) => !(ring.width >= 3))).toEqual([]);
});

test("a button's color comes from its kind: a caller's own loses to it by the stylesheet's order", () => {
  const folder = fileURLToPath(import.meta.url).replace(/tokens\.test\.ts$/, "");
  const reddened = readdirSync(folder, { recursive: true, encoding: "utf8" })
    .filter((file) => file.endsWith(".tsx") && !file.endsWith(".test.tsx"))
    .flatMap((file) =>
      [
        ...readFileSync(folder + file, "utf8").matchAll(
          /kind="quiet"\s+className="[^"]*\btext-danger|buttonClass\("quiet", "[^"]*\btext-danger/g,
        ),
      ].map((found) => `${file}: ${found[0]}`),
    );
  // `quiet-danger` is the red one.
  expect(reddened).toEqual([]);
});
