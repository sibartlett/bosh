import type { Assets } from "./catalog";
import films from "./media.json";
import { liveFolder } from "./media-format";

export const channelId = "animation-shorts";
const epoch = Date.UTC(2020, 0, 1);
const movies = ["coffee-run", "wing-it", "charge", "spring", "big-buck-bunny"];
const episodes = films.filter((film) => film.episode !== null).map((film) => film.id);
export const liveLineup = [...movies, ...episodes];
const windowSize = 90_000;
const segmentDuration = 2000;
const blocks = [
  {
    title: "Blender Open Movies",
    description: "A rotating selection of animated shorts from the Blender open movie projects.",
    minutes: 60,
    films: movies,
  },
  {
    title: "Caminandes Marathon",
    description: "Follow Koro the llama across Patagonia in three back-to-back shorts.",
    minutes: 30,
    films: episodes,
  },
];

const built = new WeakMap<Assets, ReturnType<typeof build>>();

/** The channel's timetable for `assets`, built once however many callers ask. */
export function schedule(assets: Assets) {
  let found = built.get(assets);
  if (!found) built.set(assets, (found = build(assets)));
  return found;
}

function build(assets: Assets) {
  const clips = new Map(
    liveLineup.map((id) => {
      const durations = assets[id]?.segments;
      if (!durations?.length || durations.some((duration) => duration !== segmentDuration)) {
        throw new Error(`Missing 2-second live segments for ${id}`);
      }
      return [id, durations.map((duration, number) => ({ id, number, duration }))];
    }),
  );
  let cycleDuration = 0;
  let breaks = 0;
  const segments: { id: string; number: number; duration: number; start: number; discontinuities: number }[] = [];
  const slots = blocks.map(({ title, description, minutes, films }) => {
    const start = cycleDuration;
    const stop = start + minutes * 60_000;
    const reel = films.flatMap((id) => clips.get(id)!);
    for (let at = start; at < stop; at += segmentDuration) {
      const segment = reel[((at - start) / segmentDuration) % reel.length]!;
      if (segment.number === 0 && at > 0) breaks++;
      segments.push({ ...segment, start: at, discontinuities: breaks });
    }
    cycleDuration = stop;
    return { title, description, start, stop };
  });
  const target = segmentDuration / 1000;
  const cycleAt = (time: number) => Math.floor((time - epoch) / cycleDuration);
  const startOf = (cycle: number) => epoch + cycle * cycleDuration;

  function programmes(from: number, to: number) {
    const result: typeof slots = [];
    for (let cycle = cycleAt(from); cycle <= cycleAt(to); cycle++) {
      const origin = startOf(cycle);
      for (const slot of slots) {
        const start = origin + slot.start;
        const stop = origin + slot.stop;
        if (start < to && stop > from) result.push({ ...slot, start, stop });
      }
    }
    return result;
  }

  function playlist(now: number) {
    const from = now - windowSize;
    // hls.js starts a few segments behind the listed edge. Include a small
    // lookahead so tuning lands close to the same clock the guide uses.
    const to = now + 3 * target * 1000;
    const entries = [];
    for (let cycle = cycleAt(from); cycle <= cycleAt(to); cycle++) {
      const origin = startOf(cycle);
      const first = Math.max(0, Math.ceil((from - origin) / segmentDuration));
      const end = Math.min(segments.length, Math.ceil((to - origin) / segmentDuration));
      for (let index = first; index < end; index++) {
        const segment = segments[index]!;
        entries.push({
          ...segment,
          start: origin + segment.start,
          sequence: cycle * segments.length + index,
          discontinuities: cycle * (breaks + 1) + segment.discontinuities,
        });
      }
    }
    const first = entries[0]!;
    const lines = [
      "#EXTM3U",
      "#EXT-X-VERSION:3",
      "#EXT-X-INDEPENDENT-SEGMENTS",
      `#EXT-X-TARGETDURATION:${target}`,
      `#EXT-X-MEDIA-SEQUENCE:${first.sequence}`,
      `#EXT-X-DISCONTINUITY-SEQUENCE:${first.discontinuities}`,
    ];
    for (const [index, entry] of entries.entries()) {
      if (index > 0 && entry.number === 0) lines.push("#EXT-X-DISCONTINUITY");
      lines.push(
        `#EXT-X-PROGRAM-DATE-TIME:${new Date(entry.start).toISOString()}`,
        `#EXTINF:${(entry.duration / 1000).toFixed(3)},`,
        `../media/${liveFolder}/${entry.id}/${entry.number}.ts`,
      );
    }
    return `${lines.join("\n")}\n`;
  }

  return { programmes, playlist, hold: windowSize };
}
