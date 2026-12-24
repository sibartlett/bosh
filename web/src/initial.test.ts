import { afterEach, expect, test, vi } from "vitest";
import { initialOf, isEmoji } from "./initial";
import { initial } from "./signin/Face";

// The names as code points, as no emoji goes in the client's files (AGENTS.md).
const france = "\u{1F1EB}\u{1F1F7}";
const japan = "\u{1F1EF}\u{1F1F5}";
const family = "\u{1F469}\u200D\u{1F469}\u200D\u{1F467}";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

test("a profile's initial is the first letter of its name as it's read, or ? where there's none", () => {
  expect(initial(france + " Amélie")).toBe(france);
  expect(initial(family + " Family")).toBe(family);
  // An E with its accent as a character of its own.
  expect(initial("e\u0301lodie")).toBe("E\u0301");
  expect(initial("Sam")).toBe("S");
  expect(initial("  jordan")).toBe("J");
  expect(initial("")).toBe("?");
  expect(initial("  ")).toBe("?");
});

test("a library's initial is found the same way, and is nothing where its name is", () => {
  expect(initialOf(japan + " Anime", "en")).toBe(japan);
  expect(initialOf("ıstanbul", "tr")).toBe("I");
  expect(initialOf("istanbul", "tr")).toBe("İ");
  expect(initialOf(" ", "en")).toBe("");
});

test("a browser that can't tell letters apart shows the first character", () => {
  vi.stubGlobal("Intl", { ...Intl, Segmenter: undefined });
  expect(initialOf("sam", "en")).toBe("S");
});

test("a flag or an emoji is told from a letter, a digit and a symbol by how Unicode draws it", () => {
  const heart = "\u2764";
  for (const emoji of [france, family, heart + "\uFE0F", "\u261D\u{1F3FD}", "1\uFE0F\u20E3"])
    expect(isEmoji(emoji), emoji).toBe(true);
  for (const text of ["S", "E\u0301", "\u0416", "\u5C71", "\u0633", "?", "7", "#", "\u00A9", heart, "\u231A\uFE0E", ""])
    expect(isEmoji(text), text).toBe(false);
});

test("a browser that can't tell an emoji draws every initial as a letter", async () => {
  vi.stubGlobal(
    "RegExp",
    class {
      constructor() {
        throw new SyntaxError("Invalid property name");
      }
    },
  );
  vi.resetModules();
  const { initialOf, isEmoji } = await import("./initial");
  expect(initialOf(france + " Am\u00E9lie", "en")).toBe(france);
  expect(isEmoji(france)).toBe(false);
});
