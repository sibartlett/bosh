// The other writing systems' rules in tokens.css: a line height set there
// is a default, so it sits in a cascade layer, where a title's own line
// height (a utility, or the base layer's h1) still wins (#227). Unlayered,
// it would beat every layered rule, whatever their selectors.
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { palettes } from "./shell/look";
import { declarations } from "./sourceChecks";

const folder = fileURLToPath(import.meta.url).replace(/tokens\.test\.ts$/, "");
const read = (file: string) => readFileSync(folder + file, "utf8");
/** Every source file whose name `like` matches, tests left out. */
const sources = (like: RegExp) =>
  readdirSync(folder, { recursive: true, encoding: "utf8" })
    .filter((file) => like.test(file) && !/\.test\./.test(file))
    .map((file) => ({ file, text: read(file) }));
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

type Triple = [number, number, number];
/** A color in light's own amounts, for sums. */
const linear = (hex: string) =>
  [1, 3, 5].map((at) => {
    const part = parseInt(hex.slice(at, at + 2), 16) / 255;
    return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
  }) as Triple;

/** A color's relative luminance (WCAG), from its hex or in light's own amounts. */
function luminance(color: string | Triple): number {
  const [r, g, b] = typeof color === "string" ? linear(color) : color;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string | Triple, b: string | Triple): number {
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

/** Each theme's colors, by name, light and dark. */
function themes(): Map<string, (name: string) => { light: string; dark: string }> {
  const sets = new Map<string, Map<string, string>>();
  for (const { within, property, value } of declarations(tokens)) {
    const theme = /^(?::root, )?\[data-palette="(\w+)"\]/.exec(within.at(-1)!)?.[1];
    if (theme) sets.set(theme, (sets.get(theme) ?? new Map<string, string>()).set(property, value));
  }
  expect([...sets.keys()]).toEqual(palettes);
  return new Map(
    [...sets].map(([theme, set]) => [
      theme,
      (name) => {
        const hexes = set.get(`--color-${name}`)?.match(/#[0-9a-f]{6}/g) ?? [];
        // A night color is one value, the same in both.
        return { light: hexes[0] ?? "", dark: hexes.at(-1) ?? "" };
      },
    ]),
  );
}

test("the scrollbars' color is at 3:1 or more on what they sit on, in every theme, light and dark", () => {
  const onNight = Number(
    /--color-scrollbar-on-night: color-mix\(in srgb, var\(--color-on-night\) (\d+)%/.exec(tokens)?.[1],
  );
  for (const [theme, color] of themes()) {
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

test("the accent reads as text, at 4.5:1 or more, on every surface, in every theme, light and dark", () => {
  for (const [theme, color] of themes())
    for (const surface of ["paper", "sunken", "well", "raised", "tint-soft", "tint"])
      for (const mode of ["light", "dark"] as const)
        expect(
          contrast(color("accent")[mode], color(surface)[mode]),
          `${theme}, ${mode}, on ${surface}`,
        ).toBeGreaterThanOrEqual(4.5);
});

const times = (rows: Triple[], [x, y, z]: Triple) => rows.map(([a, b, c]) => a * x + b * y + c * z) as Triple;
const oklab = (light: Triple) =>
  times(
    [
      [0.2104542553, 0.793617785, -0.0040720468],
      [1.9779984951, -2.428592205, 0.4505937099],
      [0.0259040371, 0.7827717662, -0.808675766],
    ],
    times(
      [
        [0.4122214708, 0.5363325363, 0.0514459929],
        [0.2119034982, 0.6806995451, 0.1073969566],
        [0.0883024619, 0.2817188376, 0.6299787005],
      ],
      light,
    ).map(Math.cbrt) as Triple,
  );
const fromOklab = (lab: Triple) =>
  times(
    [
      [4.0767416621, -3.3077115913, 0.2309699292],
      [-1.2684380046, 2.6097574011, -0.3413193965],
      [-0.0041960863, -0.7034186147, 1.707614701],
    ],
    times(
      [
        [1, 0.3963377774, 0.2158037573],
        [1, -0.1055613458, -0.0638541728],
        [1, -0.0894841775, -1.291485548],
      ],
      lab,
    ).map((part) => part ** 3) as Triple,
  );

/** `a` mixed into `b`, as color-mix in oklab draws it: `share` of `a`. */
function mixed(a: string, b: string, share: number): Triple {
  const [x, y] = [oklab(linear(a)), oklab(linear(b))];
  return fromOklab(x.map((part, at) => part * share + y[at]! * (1 - share)) as Triple);
}

/** What each kind of eye makes of light: everyone's, then those without red, green or blue cones (Machado, 2009). */
const eyes: Record<string, Triple[]> = {
  "full color": [
    [1, 0, 0],
    [0, 1, 0],
    [0, 0, 1],
  ],
  protanopia: [
    [0.152286, 1.052583, -0.204868],
    [0.114503, 0.786281, 0.099216],
    [-0.003882, -0.048116, 1.051998],
  ],
  deuteranopia: [
    [0.367322, 0.860646, -0.227968],
    [0.280085, 0.672501, 0.047413],
    [-0.01182, 0.04294, 0.968881],
  ],
  tritanopia: [
    [1.255528, -0.076749, -0.178779],
    [-0.078411, 0.930809, 0.147602],
    [0.004733, 0.691367, 0.3039],
  ],
};

test("the charts' neighboring steps are told apart in every theme, light and dark, by color-blind eyes too", () => {
  const value = (name: string) => declarations(tokens).find((d) => d.property === `--color-${name}`)?.value ?? "";
  const share = (from: string) => Number(/var\(--color-accent\) (\d+)%, var\(--color-paper\)/.exec(from)?.[1]) / 100;
  const [first, second] = [share(value("chart-1")), share(value("chart-2"))];
  expect(value("chart-2").replace(/\s+/g, " ")).toMatch(/^light-dark\( ?var\(--color-accent\), color-mix/);
  for (const [theme, color] of themes())
    for (const mode of ["light", "dark"] as const) {
      const mix = (share: number) => mixed(color("accent")[mode], color("paper")[mode], share);
      const steps = [mix(first), mix(mode === "light" ? 1 : second), linear(color("primary-strong")[mode])];
      for (const [eye, seen] of Object.entries(eyes)) {
        const [a, b, c] = steps.map((step) =>
          oklab(times(seen, step).map((part) => Math.min(1, Math.max(0, part))) as Triple),
        ) as [Triple, Triple, Triple];
        const apart = (x: Triple, y: Triple) => 100 * Math.hypot(...x.map((part, at) => part - y[at]!));
        expect(Math.min(apart(a, b), apart(b, c)), `${theme}, ${mode}, ${eye}`).toBeGreaterThanOrEqual(15);
      }
    }
});

test("a program on now, pointed at, keeps its small words at 4.5:1 or more, in every theme, light and dark", () => {
  const set = declarations(read("live/guide/guide.css"));
  const value = (rule: string, property: string) =>
    set.find((d) => d.property === property && d.within.at(-1) === rule)?.value ?? "";
  expect(value(".lv-cell.is-now:hover small", "color")).toBe("light-dark(var(--color-muted), var(--color-ink-soft))");
  // Dark mode's fill is the tint with this much of the primary in it.
  const share = Number(/--color-primary\) (\d+)%/.exec(value(".lv-cell.is-now:hover", "background"))![1]) / 100;
  for (const [theme, color] of themes()) {
    expect(contrast(color("muted").light, color("tint").light), `${theme}, light`).toBeGreaterThanOrEqual(4.5);
    const fill = mixed(color("primary").dark, color("tint").dark, share);
    expect(contrast(color("ink-soft").dark, fill), `${theme}, dark`).toBeGreaterThanOrEqual(4.5);
  }
});

test("scrollbars take their color from the root, or on the player's panels, from one rule", () => {
  const set = sources(/\.(css|tsx?)$/).flatMap(({ text }) => text.match(/scrollbar-?color\b["']?\s*:[^;\]}]*/gi) ?? []);
  expect(set.sort()).toEqual([
    "scrollbar-color: var(--color-scrollbar) transparent",
    "scrollbar-color: var(--color-scrollbar-on-night) transparent",
  ]);
});

test("no focus ring is thinner than the one ring, 3px", () => {
  const rings = sources(/\.css$/).flatMap(({ file, text }) => {
    const all = declarations(text);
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
  // And those drawn by Tailwind's classes.
  expect(sources(/\.tsx$/).filter(({ text }) => /\boutline-[12]\b/.test(text))).toEqual([]);
});

test("a button's color comes from its kind: a caller's own loses to it by the stylesheet's order", () => {
  const reddened = sources(/\.tsx$/).flatMap(({ file, text }) =>
    [...text.matchAll(/kind="quiet"\s+className="[^"]*\btext-danger|buttonClass\("quiet", "[^"]*\btext-danger/g)].map(
      (found) => `${file}: ${found[0]}`,
    ),
  );
  // `quiet-danger` is the red one.
  expect(reddened).toEqual([]);
});
