import type { Assets } from "./catalog";
import films from "./media.json";
import { liveFolder } from "./media-format";

const epoch = Date.UTC(2020, 0, 1);
const minute = 60_000;
const movies = ["coffee-run", "wing-it", "charge", "spring", "big-buck-bunny"];
const episodes = films.filter((film) => film.episode !== null).map((film) => film.id);
/** Every clip the channels play, cut into 2-second segments by prepare-media. */
export const liveLineup = [...movies, ...episodes];
const windowSize = 90_000;
const segmentDuration = 2000;

interface Programme {
  title: string;
  description: string;
  films: string[];
}
interface Block extends Programme {
  minutes: number;
}

// Each channel's blocks loop over these shorts, so every program is what it says it plays.
const blender: Programme = {
  title: "Blender Open Movies",
  description: "A rotating selection of animated shorts from the Blender open movie projects.",
  films: movies,
};
const caminandes: Programme = {
  title: "Caminandes Marathon",
  description: "Follow Koro the llama across Patagonia in three back-to-back shorts.",
  films: episodes,
};
const programmes: Programme[] = [
  blender,
  caminandes,
  {
    title: "Short Film Showcase",
    description: "Spring, Wing It! and Charge, back to back.",
    films: ["spring", "wing-it", "charge"],
  },
  {
    title: "Morning Cartoons",
    description: "Coffee Run, then Koro the llama in the Caminandes shorts.",
    films: ["coffee-run", ...episodes],
  },
  {
    title: "Big Buck Bunny & Friends",
    description: "Big Buck Bunny and Coffee Run.",
    films: ["big-buck-bunny", "coffee-run"],
  },
  {
    title: "Studio Spotlight",
    description: "Charge and Spring, from the Blender Studio.",
    films: ["charge", "spring"],
  },
  {
    title: "Weekend Matinee",
    description: "Big Buck Bunny, then Spring.",
    films: ["big-buck-bunny", "spring"],
  },
  {
    title: "Animation Lab",
    description: "Wing It!, Coffee Run and Charge, made in the open with Blender.",
    films: ["wing-it", "coffee-run", "charge"],
  },
  {
    title: "Family Hour",
    description: "Big Buck Bunny and the Caminandes shorts.",
    films: ["big-buck-bunny", ...episodes],
  },
  {
    title: "Festival Picks",
    description: "Spring and Coffee Run.",
    films: ["spring", "coffee-run"],
  },
  {
    title: "Quick Bites",
    description: "Coffee Run and Wing It!, one after another.",
    films: ["coffee-run", "wing-it"],
  },
  {
    title: "Late Night Shorts",
    description: "Charge, Wing It! and Spring.",
    films: ["charge", "wing-it", "spring"],
  },
];

export const channelGroups = [
  { id: "demo-channels", name: "Open Movies" },
  { id: "demo-family", name: "Kids & Family" },
  { id: "demo-shorts", name: "Shorts" },
  { id: "demo-late", name: "Late Night" },
] as const;

/** The first channel, the one the demo has always had: its schedule stays as it was. */
export const channelId = "animation-shorts";

const names: Record<(typeof channelGroups)[number]["id"], string[]> = {
  "demo-channels": [
    "Animation Shorts",
    "Open Cinema",
    "Blender Classics",
    "Studio Reel",
    "Matinee",
    "Premiere Plus",
    "Encore Animation",
  ],
  "demo-family": [
    "Little Screen",
    "Sunny Side",
    "Llama Land",
    "Family Room",
    "Playtime",
    "Story Hour",
    "Saturday Toons",
  ],
  "demo-shorts": [
    "Shorts 24",
    "Quick Cuts",
    "Mini Movies",
    "Festival",
    "Pocket Pictures",
    "Frame by Frame",
    "Sketchbook",
  ],
  "demo-late": ["Night Owl", "After Hours", "Midnight Reel", "Moonlight", "Insomnia TV", "Dusk", "Owl's Nest"],
};
const lengths = [30, 60, 90, 30, 60, 120, 30];

export interface LiveChannel {
  id: string;
  number: string;
  name: string;
  group: string;
  blocks: Block[];
  /** How far its timetable is shifted, so programs don't all start together. */
  offset: number;
}

/** The demo's channels, in channel order. */
export const lineup: LiveChannel[] = channelGroups
  .flatMap(({ id: group }, g) =>
    names[group].map((name, n) => ({ group, name, number: String((g + 1) * 100 + n + 1) })),
  )
  .map(({ group, name, number }, i) => {
    if (i === 0) {
      return {
        id: channelId,
        number: "101",
        name,
        group,
        offset: 0,
        blocks: [
          { ...blender, minutes: 60 },
          { ...caminandes, minutes: 30 },
        ],
      };
    }
    const count = 3 + (i % 3);
    return {
      id: name
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, "-")
        .replace(/^-|-$/g, ""),
      number,
      name,
      group,
      offset: ((i * 15) % 60) * minute,
      blocks: Array.from({ length: count }, (_, k) => ({
        ...programmes[(i * 5 + k * 7) % programmes.length]!,
        minutes: lengths[(i + k * 3) % lengths.length]!,
      })),
    };
  });

/** The channel after (or before) `id` in channel order, round at the ends; undefined for one the demo hasn't. */
export function stepChannel(id: string, direction: "next" | "previous"): LiveChannel | undefined {
  const at = lineup.findIndex((c) => c.id === id);
  if (at < 0) return;
  return lineup[(at + (direction === "next" ? 1 : -1) + lineup.length) % lineup.length];
}

const built = new WeakMap<Assets, ReturnType<typeof build>>();

/** The channels' timetables for `assets`, built once however many callers ask. */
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
  const clocks = new Map<string, ReturnType<typeof channelClock>>();
  return {
    hold: windowSize,
    /** One channel's programs and stream; undefined for a channel the demo hasn't. */
    channel(id: string) {
      const channel = lineup.find((c) => c.id === id);
      if (!channel) return;
      let clock = clocks.get(id);
      if (!clock) clocks.set(id, (clock = channelClock(channel, clips)));
      return clock;
    },
  };
}

type Clip = { id: string; number: number; duration: number };

function channelClock(channel: LiveChannel, clips: Map<string, Clip[]>) {
  let cycleDuration = 0;
  const slots = channel.blocks.map(({ title, description, minutes }) => {
    const start = cycleDuration;
    cycleDuration += minutes * minute;
    return { title, description, start, stop: cycleDuration };
  });
  const target = segmentDuration / 1000;
  const origin0 = epoch + channel.offset;
  const cycleAt = (time: number) => Math.floor((time - origin0) / cycleDuration);
  const startOf = (cycle: number) => origin0 + cycle * cycleDuration;

  // The stream's segments, laid out when the channel is first tuned.
  let laid: { segments: (Clip & { start: number; discontinuities: number })[]; breaks: number } | undefined;
  function lay() {
    if (laid) return laid;
    let breaks = 0;
    const segments: (Clip & { start: number; discontinuities: number })[] = [];
    for (const [index, block] of channel.blocks.entries()) {
      const { start, stop } = slots[index]!;
      const reel = block.films.flatMap((id) => clips.get(id)!);
      for (let at = start; at < stop; at += segmentDuration) {
        const segment = reel[((at - start) / segmentDuration) % reel.length]!;
        if (segment.number === 0 && at > 0) breaks++;
        segments.push({ ...segment, start: at, discontinuities: breaks });
      }
    }
    return (laid = { segments, breaks });
  }

  function programmes(from: number, to: number) {
    const result: ((typeof slots)[number] & { new: boolean })[] = [];
    for (let cycle = cycleAt(from); cycle <= cycleAt(to); cycle++) {
      const origin = startOf(cycle);
      for (const slot of slots) {
        const start = origin + slot.start;
        const stop = origin + slot.stop;
        if (start < to && stop > from) result.push({ ...slot, start, stop, new: cycle % 3 === 0 });
      }
    }
    return result;
  }

  function playlist(now: number) {
    const { segments, breaks } = lay();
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

  return { programmes, playlist };
}
