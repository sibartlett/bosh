import { expect, test } from "bun:test";
import { channelId, lineup, liveLineup, schedule, stepChannel } from "./schedule";

const clocks = schedule(
  Object.fromEntries(
    liveLineup.map((id) => [id, { duration: 100_000, width: 1280, height: 720, segments: Array(50).fill(2000) }]),
  ),
);
const clock = clocks.channel(channelId)!;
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

test("there are enough channels to scroll, each with its own number and a full day of programs", () => {
  expect(lineup.length).toBeGreaterThanOrEqual(24);
  expect(new Set(lineup.map((c) => c.id)).size).toBe(lineup.length);
  expect(new Set(lineup.map((c) => c.number)).size).toBe(lineup.length);
  for (const channel of lineup) {
    const day = clocks.channel(channel.id)!.programmes(start, start + 86_400_000);
    expect(day[0]!.start).toBeLessThanOrEqual(start);
    expect(day.at(-1)!.stop).toBeGreaterThanOrEqual(start + 86_400_000);
    for (const [index, programme] of day.entries()) if (index > 0) expect(programme.start).toBe(day[index - 1]!.stop);
  }
  // Not every program starts on the hour.
  const starts = new Set(lineup.map((c) => clocks.channel(c.id)!.programmes(start, start + 1)[0]!.start % 3_600_000));
  expect(starts.size).toBeGreaterThan(1);
});

test("every channel streams from its own timetable", () => {
  const other = clocks.channel(lineup[5]!.id)!;
  expect(other.playlist(start)).toContain("#EXTM3U");
  expect(other.playlist(start)).not.toBe(clock.playlist(start));
  expect(clocks.channel("no-such-channel")).toBeUndefined();
});

test("channel up and down go round the lineup at both ends", () => {
  const first = lineup[0]!;
  const last = lineup.at(-1)!;
  expect(stepChannel(first.id, "previous")).toBe(last);
  expect(stepChannel(last.id, "next")).toBe(first);
  expect(stepChannel(first.id, "next")).toBe(lineup[1]);
  expect(stepChannel("no-such-channel", "next")).toBeUndefined();
});
