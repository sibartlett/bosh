// Page titles (tokens.css, --text-title): the base layer (styles.css) sizes
// every h1 as a page's title, as the mockup does. A title drawn with
// utilities (Settings, Account, signing in) has to say its own size, or
// it would come out at a page title's.
import { expect, test } from "vitest";

const code = Object.entries(
  import.meta.glob<string>(["./**/*.tsx", "!./**/*.test.tsx"], { query: "?raw", import: "default", eager: true }),
);

test("an h1 drawn with utilities names its own size", () => {
  const drawn = code.flatMap(([file, text]) =>
    [...text.matchAll(/<h1\b[^>]*?className=\{?(?:cx\()?"([^"]*)"/g)].map((m) => [file, (m[1] ?? "").split(" ")] as const),
  );
  expect(drawn.length).toBeGreaterThan(0);
  for (const [file, classes] of drawn) {
    if (classes.includes("sr-only")) continue;
    expect(classes.some((c) => /^text-(heading|title|subheading|display|lg|xl|\dxl|base|sm)$/.test(c)), `${file}: ${classes.join(" ")}`).toBe(true);
  }
});
