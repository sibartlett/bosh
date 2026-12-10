// A field's text on a touch screen (DESIGN.md#form-fields-and-errors): 16px
// at least, or Safari on an iPhone zooms the page in when it takes focus
// and leaves it zoomed. styles.css sets it for every field and keeps each
// size utility's own size where that's larger; a page's stylesheet that
// sizes a field itself (unlayered, so it would win) has to say
// `max(var(--field-text-min), …)`. Zooming itself stays allowed.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { declarations } from "./declarations";

const src = join(fileURLToPath(import.meta.url), "..");
const html = readFileSync(join(src, "../index.html"), "utf8");
/** Each stylesheet's declarations, by its path in src. */
const sheets = new Map(
  readdirSync(src, { recursive: true, encoding: "utf8" })
    .filter((name) => name.endsWith(".css"))
    .map((name) => [name.replaceAll("\\", "/"), declarations(readFileSync(join(src, name), "utf8"))]),
);
const tokens = readFileSync(join(src, "tokens.css"), "utf8");
const touch = (sheets.get("styles.css") ?? []).filter((d) => d.within[0] === "@media (pointer: coarse)");

/** Whether a selector's subject is a text field: an input that isn't a box to tick, a select or a textarea. */
function aField(selector: string) {
  return selector.split(",").some((part) => {
    const subject =
      part
        .trim()
        .split(/[\s>+~]+/)
        .pop() ?? "";
    return (
      /(?:^|[^-\w])(?:input|select|textarea)(?![-\w])/.test(subject) &&
      !/\[type="(?:checkbox|radio|range|color|file|button|submit|reset|image|hidden)"\]/.test(subject)
    );
  });
}

test("the viewport lets people zoom", () => {
  const viewport = /<meta name="viewport" content="([^"]*)"/.exec(html)?.[1];
  expect(viewport).toContain("width=device-width");
  expect(viewport).not.toMatch(/maximum-scale|minimum-scale|user-scalable/);
});

test("on a touch screen a field's text is 16px at least, at its own size where larger", () => {
  expect(touch).toContainEqual(expect.objectContaining({ property: "--field-text-min", value: "16px" }));
  // Every field, unless a class of its own sizes it; never on a TV.
  const every = touch.find((d) => d.property === "font-size" && d.within.at(-1)?.includes("textarea"));
  expect(every?.value).toBe("max(var(--field-text-min), 1em)");
  expect(every?.within.join(" ")).toMatch(/:where\(html:not\(\.tv\)\)/);
  // Each size utility of the type scale (tokens.css) keeps its size where it's larger.
  const scale = [...tokens.matchAll(/^\s*--text-(\w+): calc\(\d+px \* var\(--size-scale\)\)/gm)].map((m) => m[1]);
  expect(scale).toEqual(expect.arrayContaining(["sm", "base", "md", "lg"]));
  for (const size of scale)
    expect(
      touch.some(
        (d) =>
          d.property === "font-size" &&
          d.within.at(-1)!.endsWith(`.text-${size}`) &&
          d.value === `max(var(--field-text-min), var(--text-${size}))`,
      ),
      `.text-${size}`,
    ).toBe(true);
});

test("a page's stylesheet that sizes a field keeps it 16px at least on a touch screen", () => {
  const sized = [...sheets].flatMap(([file, found]) =>
    found
      .map((d, at) => ({ file, found, at, ...d }))
      .filter((d) => (d.property === "font" || d.property === "font-size") && aField(d.within.at(-1) ?? ""))
      // styles.css's own floor, which the test above checks.
      .filter((d) => !(file === "styles.css" && d.within[0] === "@media (pointer: coarse)")),
  );
  expect(sized.length).toBeGreaterThan(5);
  for (const { file, found, at, within, property, value } of sized) {
    // The size alone: a `font` shorthand's line height, after its slash, isn't one.
    const size = value.replace(/\s*\/\s*\S+/, "");
    const px = /(?:^|\s)(\d+(?:\.\d+)?)px(?:\s|$)/.exec(size);
    const large = px && Number(px[1]) >= 16;
    const kept = size.includes("max(var(--field-text-min),");
    // `font: inherit` takes the parent's size, so a `font-size` with the floor follows it.
    const floored =
      value === "inherit" &&
      found.some(
        (o, after) =>
          after > at &&
          o.property === "font-size" &&
          o.within.join(" > ") === within.join(" > ") &&
          o.value === "max(var(--field-text-min), 1em)",
      );
    expect(large || kept || floored, `${file}: ${within.join(" > ")} { ${property}: ${value} }`).toBe(true);
  }
});

test("a field sized from its parent's classes says it's important, or the floor would win", () => {
  // The floor is outside the layers, so it beats a utility such as
  // `[&_input]:text-[32px]` (Quick Connect's code); an important one still wins.
  const sources = readdirSync(src, { recursive: true, encoding: "utf8" }).filter(
    (name) => name.endsWith(".tsx") && !name.endsWith(".test.tsx"),
  );
  const sizedFromParent = sources.flatMap((name) =>
    [
      ...readFileSync(join(src, name), "utf8").matchAll(
        /\[&[^\]\s"]*(?:input|select|textarea)[^\]\s"]*\]:text-[^\s"`]+/g,
      ),
    ]
      .map((m) => [name, m[0]] as const)
      // A colour, not a size.
      .filter(([, cls]) =>
        /:text-(?:\[[\d.]+(?:px|rem|em)\]|2xs|xs|sm|base|md|lg|subheading|heading|title|display)!?$/.test(cls),
      ),
  );
  expect(sizedFromParent.length).toBeGreaterThan(0);
  for (const [name, cls] of sizedFromParent) expect(cls.endsWith("!"), `${name}: ${cls}`).toBe(true);
});
