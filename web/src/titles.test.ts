// Page titles (tokens.css, --text-title): the base layer (styles.css) sizes
// every h1 as a page's title, as the mockup does. A title drawn with
// utilities (Settings, Account, signing in, empty states) has to say its
// own size, or it would come out at a page title's.
import { expect, test } from "vitest";

const code = Object.entries(
  import.meta.glob<string>(["./**/*.tsx", "!./**/*.test.tsx"], { query: "?raw", import: "default", eager: true }),
);

/** The theme's sizes (styles.css, @theme), or a length: on every screen, so with no variant. */
const size =
  /^text-(?:2xs|xs|sm|base|md|lg|subheading|heading|title|display|\[(?:length:[^\]]+|[\d.]+(?:px|rem|em))\])(?:\/[\w.[\]-]+)?!?$/;

/** The end of the string starting at `at` (a quote): where its closing quote is. */
function skipString(text: string, at: number) {
  const quote = text[at];
  for (let i = at + 1; i < text.length; i++) {
    if (text[i] === "\\") i++;
    else if (text[i] === quote) return i;
  }
  return text.length;
}

/** Each opening tag `<name …>` in `text`, whole: braces and strings may hold `>`. */
function tags(text: string, name: string) {
  const found: string[] = [];
  for (const start of text.matchAll(new RegExp(`<${name}\\b`, "g"))) {
    let depth = 0;
    let end = -1;
    for (let at = start.index; at < text.length && end < 0; at++) {
      const c = text[at];
      if (c === '"' || c === "'" || c === "`") at = skipString(text, at);
      else if (c === "{") depth++;
      else if (c === "}") depth--;
      else if (c === ">" && depth === 0) end = at;
    }
    expect(end, `an unclosed <${name} …`).toBeGreaterThan(0);
    found.push(text.slice(start.index, end + 1));
  }
  return found;
}

/**
 * The classes a tag always has: its className string, or the first string
 * in its expression unless a condition comes before it (none, then).
 */
function classes(tag: string) {
  const m = /className=(?:"([^"]*)"|\{([^"'`]*)["'`]([^"'`]*)["'`])/.exec(tag);
  if (!m || /\?|&&|\|\|/.test(m[2] ?? "")) return null;
  return (m[1] ?? m[3] ?? "").split(/\s+/);
}

test("an h1 drawn with utilities names its own size", () => {
  const headings = code.flatMap(([file, text]) => {
    // A tag chosen at run time, h1 among its choices (EmptyState's `Heading`).
    // Not a lookup (`querySelector("h1")`): a choice between tags.
    const chosen = [...text.matchAll(/(?:const|let) (\w+)(?::[^=]+)? =[^;(]*?["']h1["']/g)].map((m) => m[1] ?? "");
    return ["h1", ...chosen].flatMap((name) => tags(text, name)).map((tag) => [file, tag] as const);
  });
  const drawn = headings.filter(([, tag]) => tag.includes("className"));
  expect(drawn.length).toBeGreaterThan(5);
  for (const [file, tag] of drawn) {
    const always = classes(tag);
    expect(always, `${file}: ${tag}`).not.toBeNull();
    if (always?.includes("sr-only")) continue;
    expect(
      always?.some((c) => size.test(c)),
      `${file}: ${tag}`,
    ).toBe(true);
  }
});
