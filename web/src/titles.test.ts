// Page titles (tokens.css, --text-title): the base layer (styles.css) sizes
// every h1 as a page's title, as the mockup does. A title drawn with
// utilities (Settings, Account, signing in, empty states) has to say its
// own size, or it would come out at a page title's.
import { expect, test } from "vitest";

const code = Object.entries(
  import.meta.glob<string>(["./**/*.tsx", "!./**/*.test.tsx"], { query: "?raw", import: "default", eager: true }),
);

/** The theme's sizes (styles.css, @theme): the only text-* classes that size anything. */
const size = /^(?:[\w-]+:)*text-(?:2xs|xs|sm|base|md|lg|subheading|heading|title|display|\[[^\]]+\])$/;

/** Each opening tag `<name …>` in `text`, whole: braces may hold `>`. */
function tags(text: string, name: string) {
  const found: string[] = [];
  for (const start of text.matchAll(new RegExp(`<${name}\\b`, "g"))) {
    let depth = 0;
    let at = start.index;
    for (; at < text.length; at++) {
      const c = text[at];
      if (c === "{") depth++;
      else if (c === "}") depth--;
      else if (c === ">" && depth === 0) break;
    }
    found.push(text.slice(start.index, at + 1));
  }
  return found;
}

test("an h1 drawn with utilities names its own size", () => {
  // EmptyState's heading is an h1 or an h2, as `level` says.
  const headings = code.flatMap(([file, text]) =>
    [...tags(text, "h1"), ...(/["']h1["']/.test(text) ? tags(text, "Heading") : [])].map((tag) => [file, tag] as const),
  );
  const drawn = headings.filter(([, tag]) => tag.includes("className"));
  expect(drawn.length).toBeGreaterThan(5);
  for (const [file, tag] of drawn) {
    const classes = [...tag.matchAll(/"([^"]*)"|`([^`]*)`/g)].flatMap((m) => (m[1] ?? m[2] ?? "").split(/\s+/));
    if (classes.includes("sr-only")) continue;
    expect(classes.some((c) => size.test(c)), `${file}: ${tag}`).toBe(true);
  }
});
