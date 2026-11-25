import { expect, test } from "vitest";
import { cuesOfPart, partAt, playsParts } from "./parts";

const parts = [
  { url: "/a/part1.mkv", start_ms: 0, duration_ms: 3_000 },
  { url: "/a/part2.mkv", start_ms: 3_000, duration_ms: 2_000 },
];

test("a time in the copy is in the part it falls in", () => {
  expect(partAt(parts, 0)).toEqual({ index: 0, offset: 0 });
  expect(partAt(parts, 2_999)).toEqual({ index: 0, offset: 2_999 });
  expect(partAt(parts, 3_000)).toEqual({ index: 1, offset: 0 });
  expect(partAt(parts, 9_000)).toEqual({ index: 1, offset: 6_000 });
});

test("only a copy of several files played as it is plays them one after the other", () => {
  expect(playsParts({ method: "direct", parts })).toBe(true);
  expect(playsParts({ method: "direct", parts: parts.slice(0, 1) })).toBe(false);
  expect(playsParts({ method: "remux", parts: parts.map((p) => ({ ...p, url: null })) })).toBe(false);
});

test("a part shows its own cues, at its own times", () => {
  const cues = [
    { start: 1, end: 2, text: "first" },
    { start: 2.5, end: 3.5, text: "across" },
    { start: 4, end: 4.5, text: "second" },
  ];
  expect(cuesOfPart(cues, parts[1]!)).toEqual([
    { start: 0, end: 0.5, text: "across" },
    { start: 1, end: 1.5, text: "second" },
  ]);
  expect(cuesOfPart(cues, parts[0]!).map((c) => c.text)).toEqual(["first", "across"]);
});
