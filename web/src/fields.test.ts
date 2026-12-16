// A field's text on a touch screen (DESIGN.md#form-fields-and-errors): 16px
// at least, or Safari on an iPhone zooms the page in when it takes focus
// and leaves it zoomed. styles.css sets it for every field and keeps each
// size utility's own size where that's larger; a page's stylesheet that
// sizes a field itself (unlayered, so it would win) has to say
// `max(var(--field-text-min), …)`. Zooming itself stays allowed.
import { readdirSync, readFileSync } from "node:fs";
import { join, posix } from "node:path";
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

test("focus outlines keep the same color on paper, artwork and player surfaces", () => {
  for (const [file, rules] of sheets) {
    for (const { property, value, within } of rules) {
      if (property !== "outline" && property !== "outline-color") continue;
      if (!within.some((selector) => selector.includes(":focus")) || !value.includes("var(--color-")) continue;
      expect(value, file + " " + within.join(" ")).toContain("var(--color-focus");
    }
  }
});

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
  .map((name) => [name.replaceAll("\\", "/"), readFileSync(join(src, name), "utf8")] as const);
const sourceOf = new Map(sources);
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

/** Each file's string constants, by name: `const controlClass = "…"`; and an object's class handed to a control, as the constant it is (Field's `control.className`). */
const fileConstants = new Map(
  sources.map(([name, text]) => {
    const found = new Map(
      [...text.matchAll(/\bconst (\w+)(?:: string)? =\s*(["'`])((?:(?!\2)[^\\]|\\.)*)\2/g)].map(
        (m) => [m[1]!, m[3]!] as const,
      ),
    );
    for (const m of text.matchAll(/\bconst (\w+)(?::\s*\w+)? = \{[^}]*?\bclassName: (\w+)/g))
      if (found.has(m[2]!)) found.set(`${m[1]}.className`, found.get(m[2]!)!);
    return [name, found] as const;
  }),
);
/** The source file an import names, from `file`: `../ui` → `ui/index.ts`. */
function imported(file: string, from: string): string | undefined {
  const path = posix.join(posix.dirname(file), from);
  return [`${path}.ts`, `${path}.tsx`, `${path}/index.ts`, `${path}/index.tsx`].find((name) => sourceOf.has(name));
}

/** The names `file` imports or re-exports from the client's own files, each to its file and its name there; `*` for an `export *`'s files. */
const importsRead = new Map<string, Map<string, { file: string; name: string }[]>>();
function importsOf(file: string): Map<string, { file: string; name: string }[]> {
  const known = importsRead.get(file);
  if (known) return known;
  const found = new Map<string, { file: string; name: string }[]>();
  const add = (as: string, to: { file: string; name: string }) => found.set(as, [...(found.get(as) ?? []), to]);
  const text = (sourceOf.get(file) ?? "").replace(/\/\/.*$|\/\*[\s\S]*?\*\//gm, "");
  for (const m of text.matchAll(
    /\b(?:import|export)\s+(?:type\s+)?(?:\w+\s*,\s*)?(?:\{([^}]*)\}|\*)\s*from\s*["'](\.[^"']*)["']/g,
  )) {
    const target = imported(file, m[2]!);
    if (!target) continue;
    if (m[1] === undefined) {
      add("*", { file: target, name: "*" });
      continue;
    }
    for (const part of m[1].split(",")) {
      const [name, as] = part
        .replace(/^\s*type\s+/, "")
        .trim()
        .split(/\s+as\s+/);
      if (name) add(as ?? name, { file: target, name });
    }
  }
  importsRead.set(file, found);
  return found;
}

/**
 * The constant `name` stands for in `file`: its own, or one it imports
 * (through re-exports, as `../ui` re-exports Field's `controlClass`); a
 * control's `X.className` wherever one file alone hands it on.
 */
function constant(file: string, name: string, depth = 0): string | undefined {
  const own = fileConstants.get(file)?.get(name);
  if (own !== undefined || depth > 4) return own;
  if (name.endsWith(".className")) {
    const handing = [...fileConstants.values()].filter((found) => found.has(name));
    return handing.length === 1 ? handing[0]!.get(name) : undefined;
  }
  const from = importsOf(file);
  for (const at of [...(from.get(name) ?? []), ...(from.get("*") ?? []).map((all) => ({ ...all, name }))]) {
    const found = constant(at.file, at.name, depth + 1);
    if (found !== undefined) return found;
  }
  return undefined;
}

/** The classes a field's tag in `file` has, its constants' included: `className={cx(controlClass, "…")}`. */
function fieldWords(file: string, tag: string): string[] {
  const named = [...tag.matchAll(/\b\w+(?:\.className)?\b/g)].flatMap((m) => constant(file, m[0])?.split(/\s+/) ?? []);
  return [...words(tag), ...named];
}

/** Each field tag in `text`, with where it is. */
function fieldTags(text: string): { tag: string; at: number }[] {
  return ["input", "select", "textarea"].flatMap((field) => {
    let from = 0;
    return tags(text, field).map((tag) => {
      const at = text.indexOf(tag, from);
      from = at + 1;
      return { tag, at };
    });
  });
}

/** The components that hand a prop of theirs on to a field's class: `className={cx("…", props.className)}`. */
function handingOn(): { component: string; prop: string }[] {
  const found: { component: string; prop: string }[] = [];
  for (const [, text] of sources)
    for (const { tag, at } of fieldTags(text)) {
      const declared = [
        ...text
          .slice(0, at)
          .matchAll(
            /\b(?:function ([A-Z]\w*)|const ([A-Z]\w*)\b(?::[^\n]*?)?\s=\s*(?:(?:forwardRef|memo)\(\s*)?(?:async\s*)?(?:<[^>]*>\s*)?(?:\([^)]*\)[^=;\n]*=>|function\b))/g,
          ),
      ];
      const last = declared.at(-1);
      const component = last?.[1] ?? last?.[2];
      const className = /\bclassName=\{([\s\S]*?)\}\s*(?:[\w-]+=|\/?>)/.exec(tag)?.[1] ?? "";
      for (const m of className.matchAll(/\bprops\.(\w+)/g)) if (component) found.push({ component, prop: m[1]! });
    }
  return [...new Map(found.map((f) => [`${f.component}.${f.prop}`, f])).values()];
}

/** What those components' callers give them there, with where. */
function handedOn(): { file: string; where: string; value: string }[] {
  const given: { file: string; where: string; value: string }[] = [];
  for (const { component, prop } of handingOn())
    for (const [name, text] of sources)
      for (const tag of name.endsWith(".tsx") ? tags(text, component) : []) {
        const value = new RegExp(`\\b${prop}=(?:"([^"]*)"|\\{([\\s\\S]*?)\\}\\s*(?:[\\w-]+=|\\/?>))`).exec(tag);
        if (value)
          given.push({ file: name, where: `${name} (${component}'s ${prop})`, value: value[1] ?? value[2] ?? "" });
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
    for (const { tag } of fieldTags(text)) onTheField(name, fieldWords(name, tag));
  }
  for (const { file, where, value } of handedOn()) onTheField(where, fieldWords(file, value));
  expect(sized.length).toBeGreaterThan(0);
  for (const [name, m] of sized) expect(m[6] === "!" && large(m), `${name}: ${m[0]}`).toBe(true);
});

test("the field check sees a size kept in a constant, or handed on through a component", () => {
  expect(constant("ui/Field.tsx", "controlClass")).toContain("text-md");
  expect(constant("ui/Field.tsx", "control.className")).toBe(constant("ui/Field.tsx", "controlClass"));
  expect(fieldWords("settings/PlaybackArea.tsx", '<input className={cx(controlClass, "w-24")} />')).toEqual(
    expect.arrayContaining(["w-24", "text-md"]),
  );
  expect(handingOn()).toContainEqual({ component: "TriBox", prop: "className" });
});
