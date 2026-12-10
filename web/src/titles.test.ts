// Page titles (tokens.css, --text-title): the base layer (styles.css) sizes
// every h1 as a page's title, as the mockup does. A title drawn with
// utilities (Settings, Account, signing in, empty states) has to say its
// own size, or it would come out at a page title's.
import { expect, test } from "vitest";
import { classes, tags } from "./sourceChecks";

const code = Object.entries(
  import.meta.glob<string>(["./**/*.tsx", "!./**/*.test.tsx"], { query: "?raw", import: "default", eager: true }),
);

/** The theme's sizes (styles.css, @theme), or a length: on every screen, so with no variant. */
const size =
  /^text-(?:2xs|xs|sm|base|md|lg|subheading|heading|title|display|\[(?:length:[^\]]+|[\d.]+(?:px|rem|em))\])(?:\/[\w.[\]-]+)?!?$/;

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
