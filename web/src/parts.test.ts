import { expect, test } from "vitest";
import { cuesOfPart, outputAt, outputsRead, partAt, playsParts } from "./parts";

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

test("a stream of parts joined sends what the part there does, as far as where the parts start is known", () => {
  const output = (kbps: number) => ({
    segments: "ts" as const,
    video: { codec: "h264", copied: false, tone_mapped: false, kbps },
  });
  const joined = parts.map((part, i) => ({ ...part, url: null, output: output(i + 1) }));
  const sends = (of: typeof joined | { start_ms: number; duration_ms: number | null }[], ms: number) =>
    outputAt({ output: output(9), parts: of }, ms)?.video?.kbps;
  expect([0, 2_999, 3_000, 9_000].map((ms) => sends(joined, ms))).toEqual([1, 1, 2, 2]);
  // The first's length unknown: the second starts nobody knows where.
  const unknown = joined.map((part, i) => ({ ...part, start_ms: 0, duration_ms: i === 0 ? null : 2_000 }));
  expect(sends(unknown, 1_000)).toBe(1);
  // One file says it for the whole stream; played as it is, none does.
  expect(sends([{ start_ms: 0, duration_ms: 3_000 }], 0)).toBe(9);
  expect(outputAt({ parts }, 0)).toBeNull();
});

test("a stream read into the next part had been sent what both do, the furthest first", () => {
  const output = (codec: string) => ({ segments: "fmp4" as const, audio: { codec, copied: true } });
  const joined = ["aac", "mp3"].map((codec, i) => ({
    start_ms: i * 30_000,
    duration_ms: 30_000,
    output: output(codec),
  }));
  const read = (ms: number, to: number, of: { start_ms: number; duration_ms: number | null }[] = joined) =>
    outputsRead({ output: output("ac3"), parts: of }, ms, to).map((sent) => sent.output.audio?.codec);
  expect(read(10_000, 20_000)).toEqual(["aac"]);
  expect(read(10_000, 45_000)).toEqual(["mp3", "aac"]);
  // Read to the join, or as good as: what failed is the next part's.
  expect(read(10_000, 30_000)).toEqual(["mp3", "aac"]);
  expect(read(10_000, 29_500)).toEqual(["mp3", "aac"]);
  expect(outputsRead({ parts: joined }, 10_000, 45_000).map((sent) => sent.from)).toEqual([30_000, 10_000]);
  // Playing the second, the first has nothing to do with it.
  expect(read(31_000, 45_000)).toEqual(["mp3"]);
  // Where the second starts isn't known.
  expect(
    read(
      10_000,
      45_000,
      joined.map((part, i) => ({ ...part, start_ms: 0, duration_ms: i ? 30_000 : null })),
    ),
  ).toEqual(["aac"]);
  // One file says it for the whole stream.
  expect(read(10_000, 45_000, [{ start_ms: 0, duration_ms: 60_000 }])).toEqual(["ac3"]);
  expect(outputsRead({ parts: [] }, 0, 0)).toEqual([]);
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
