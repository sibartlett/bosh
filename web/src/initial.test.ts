import { afterEach, expect, test, vi } from "vitest";
import { initialOf, initialsOf, isEmoji } from "./initial";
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

test("libraries that start alike are told apart by the letters where their names part", () => {
  const told = (...names: string[]) => initialsOf(names, "en");
  expect(told("Movies", "Kids Movies")).toEqual(["M", "K"]);
  expect(told("Movies", "Movies 4K")).toEqual(["M", "M4"]);
  expect(told("Movies", "Musicals")).toEqual(["Mo", "Mu"]);
  expect(told("Movies", "Movies 4K", "Movies (Kids)", "Anime")).toEqual(["M", "M4", "MK", "A"]);
  // Two letters each, unless that leaves two alike.
  expect(told("Movies", "Movies 4K", "Musicals")).toEqual(["Mo", "M4", "Mu"]);
  expect(told("Films A", "Films B", "Family A", "Family B")).toEqual(["FiA", "FiB", "FaA", "FaB"]);
  // Letters and numbers only, never what stands between words, nor a letter's capital alone.
  expect(told("Movies", "Movies & Shows")).toEqual(["M", "MS"]);
  expect(told("Movies", "Movies | Kids", "Movies + Extras")).toEqual(["M", "MK", "ME"]);
  expect(told("Sci-Fi", "Scifi")).toEqual(["S", "S2"]);
  expect(told("(Kids) A", "(Movies) B", "!!")).toEqual(["K", "M", "!"]);
  expect(told("\u2665 Films", "\u2605 Films")).toEqual(["\u2665", "\u2605"]);
  expect(told("Mom's", "Momo")).toEqual(["Ms", "Mo"]);
  // The same name with its accent as a letter of its own, as some folders are named.
  expect(told("S\u00e9ries", "Se\u0301ries")).toEqual(["S", "S2"]);
  // Only capitals, spaces or nothing apart: numbered from the second.
  expect(told("Movies", "movies ", "MOVIES")).toEqual(["M", "M2", "M3"]);
  // A number another has already is passed over, once.
  expect(told("Movies", "movies", "MOVIES", "Movies 2")).toEqual(["M", "M3", "M4", "M2"]);
  expect(told(japan + " Anime", japan + " Films")).toEqual([japan + "A", japan + "F"]);
  expect(told()).toEqual([]);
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
