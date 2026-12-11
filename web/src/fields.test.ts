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
import { declarations, tags } from "./sourceChecks";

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
    // A plain length, outside any function, and not a `font` shorthand's line height (after its slash).
    let top = value;
    while (/\([^()]*\)/.test(top)) top = top.replace(/[\w-]*\([^()]*\)/g, " ");
    const px = /(?:^|\s)(\d+(?:\.\d+)?)px(?:\s|$)/.exec(top.replace(/\s*\/\s*\S+/, ""));
    const large = px && Number(px[1]) >= 16;
    // The floor outermost: the size itself, or a `font` shorthand's size after its style and weight.
    const kept = /^(?:[\w-]+ )*max\(var\(--field-text-min\),/.test(value);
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

/** The client's own source, tests aside, by its path in src. */
const sources = readdirSync(src, { recursive: true, encoding: "utf8" })
  .filter((name) => /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) && !name.endsWith(".d.ts"))
  .map((name) => [name, readFileSync(join(src, name), "utf8")] as const);
/** A size utility, with any variants and line height: `[&_input]:sm:text-[32px]/6!`. */
const sizeUtility =
  /^((?:[^\s:]+:)*)text-(2xs|xs|sm|base|md|lg|subheading|heading|title|display|\[(?:length:)?([\d.]+)(px|rem|em)\])(\/[\w.[\]-]+)?(!?)$/;
/** Each class-like word in some source text. */
const words = (text: string) => text.split(/[\s"'`{}()]+/);
/** Variants that size something else than the field's own text: its placeholder, file button, or a parent by what it holds. */
const notTheText = /(?:^|:)(?:placeholder|file|has-|group-|peer-)[^:]*:/;
/** Whether a size is 16px at least on every screen (a rem is 14px, tokens.css's --text-base). */
function large(m: RegExpExecArray) {
  if (m[3]) return Number(m[3]) * (m[4] === "px" ? 1 : 14) >= 16;
  return /^(?:lg|subheading|heading|title|display)$/.test(m[2] ?? "");
}

/** Each string constant in the client's source, by name: `const controlClass = "…"`. */
const constants = new Map(
  sources.flatMap(([, text]) =>
    [...text.matchAll(/\bconst (\w+)(?:: string)? =\s*(["'`])((?:(?!\2)[^\\]|\\.)*)\2/g)].map(
      (m) => [m[1]!, m[3]!] as const,
    ),
  ),
);
/** An object's class handed to a control, as the constant it is: Field's `control.className`. */
for (const [, text] of sources)
  for (const m of text.matchAll(/\bconst (\w+)(?::\s*\w+)? = \{[^}]*?\bclassName: (\w+)/g))
    if (constants.has(m[2]!)) constants.set(`${m[1]}.className`, constants.get(m[2]!)!);

/** The classes a field's tag has, its constants' included: `className={cx(controlClass, "…")}`. */
function fieldWords(tag: string): string[] {
  const named = [...tag.matchAll(/\b\w+(?:\.className)?\b/g)].flatMap((m) => constants.get(m[0])?.split(/\s+/) ?? []);
  return [...words(tag), ...named];
}

/** The components that hand a prop of theirs on to a field's class: `className={cx("…", props.className)}`. */
function handingOn(): { component: string; prop: string }[] {
  const found: { component: string; prop: string }[] = [];
  for (const [, text] of sources)
    for (const tag of ["input", "select", "textarea"].flatMap((field) => tags(text, field))) {
      const component = [...text.slice(0, text.indexOf(tag)).matchAll(/\bfunction ([A-Z]\w*)/g)].at(-1)?.[1];
      const className = /\bclassName=\{([\s\S]*?)\}\s*(?:[\w-]+=|\/?>)/.exec(tag)?.[1] ?? "";
      for (const m of className.matchAll(/\bprops\.(\w+)/g)) if (component) found.push({ component, prop: m[1]! });
    }
  return [...new Map(found.map((f) => [`${f.component}.${f.prop}`, f])).values()];
}

/** What those components' callers give them there, with where. */
function handedOn(): (readonly [string, string])[] {
  const given: (readonly [string, string])[] = [];
  for (const { component, prop } of handingOn())
    for (const [name, text] of sources)
      for (const tag of name.endsWith(".tsx") ? tags(text, component) : []) {
        const value = new RegExp(`\\b${prop}=(?:"([^"]*)"|\\{([\\s\\S]*?)\\}\\s*(?:[\\w-]+=|\\/?>))`).exec(tag);
        if (value) given.push([`${name} (${component}'s ${prop})`, value[1] ?? value[2] ?? ""]);
      }
  return given;
}

test("a field sized by a utility the floor doesn't repeat says it's important, and is 16px at least", () => {
  // The floor (styles.css) is outside the layers, so it beats any layered
  // utility; it gives back the type scale's own steps alone (text-2xs …
  // text-lg, with no variant or line height). Any other size on a field, or
  // on its parent for its fields (`[&_input]:text-[32px]`, Quick Connect's
  // code), is important to win over it, so it has to be 16px at least
  // itself. A field's classes are its tag's, the constants it names
  // (`controlClass`), and what a component's callers hand on to its field.
  const sized: (readonly [string, RegExpExecArray])[] = [];
  const onTheField = (name: string, found: string[]) => {
    for (const word of found) {
      const m = sizeUtility.exec(word);
      if (!m || notTheText.test(m[1] ?? "")) continue;
      if (m[1] || m[5] || m[3] || !/^(?:2xs|xs|sm|base|md|lg)$/.test(m[2] ?? "")) sized.push([name, m]);
    }
  };
  for (const [name, text] of sources) {
    for (const word of words(text)) {
      const m = sizeUtility.exec(word);
      if (
        m &&
        !notTheText.test(m[1] ?? "") &&
        /(?:input|select|textarea|\[type|(?:^|:)\*{1,2}:|\[&>\*\]|\[&_\*\])/.test(m[1] ?? "")
      )
        sized.push([name, m]);
    }
    if (!name.endsWith(".tsx")) continue;
    for (const tag of ["input", "select", "textarea"].flatMap((field) => tags(text, field)))
      onTheField(name, fieldWords(tag));
  }
  for (const [name, value] of handedOn()) onTheField(name, fieldWords(value));
  expect(sized.length).toBeGreaterThan(0);
  for (const [name, m] of sized) expect(m[6] === "!" && large(m), `${name}: ${m[0]}`).toBe(true);
});

test("the field check sees a size kept in a constant, or handed on through a component", () => {
  expect(constants.get("controlClass")).toContain("text-md");
  expect(constants.get("control.className")).toBe(constants.get("controlClass"));
  expect(fieldWords('<input className={cx(controlClass, "w-24")} />')).toEqual(
    expect.arrayContaining(["w-24", "text-md"]),
  );
  expect(handingOn()).toContainEqual({ component: "TriBox", prop: "className" });
});
