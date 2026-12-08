import { expect, test } from "bun:test";
import { liveLineup, schedule } from "./schedule";

const clock = schedule(
  Object.fromEntries(
    liveLineup.map((id) => [id, { duration: 100_000, width: 1280, height: 720, segments: Array(50).fill(2000) }]),
  ),
);
const start = Date.UTC(2020, 0, 1) + 5_400_000 * 100;

test("the guide uses clock-aligned 60- and 30-minute blocks", () => {
  const programmes = clock.programmes(start, start + 5_400_000);
  expect(programmes.map(({ title, start: from, stop }) => [title, from - start, stop - from])).toEqual([
    ["Blender Open Movies", 0, 3_600_000],
    ["Caminandes Marathon", 3_600_000, 1_800_000],
  ]);
});

test("the stream starts each programme on the same boundary as the guide", () => {
  const boundary = start + 3_600_000;
  const loop = start + 5_400_000;
  for (const [time, clip] of [
    [boundary, "llama-drama"],
    [loop, "coffee-run"],
  ] as const) {
    expect(clock.playlist(time)).toContain(
      `#EXT-X-DISCONTINUITY\n#EXT-X-PROGRAM-DATE-TIME:${new Date(time).toISOString()}\n#EXTINF:2.000,\n../media/linear-720p/${clip}/0.ts`,
    );
  }
});

test("sliding a playlist forward preserves segment numbering", () => {
  const sequence = (now: number) => Number(clock.playlist(now).match(/MEDIA-SEQUENCE:(\d+)/)?.[1]);
  expect(sequence(start + 5_400_000) - sequence(start)).toBe(2700);
  expect(sequence(start + 2_000) - sequence(start)).toBe(1);
});
