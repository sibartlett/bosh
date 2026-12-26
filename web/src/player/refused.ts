// The codecs this browser failed to decode in a work (specs/web.md#the-player,
// "A failing decoder"): left out of the profile the player asks with from
// then on, so the server converts them to others.
import { outputsRead } from "../parts";
import type { DeviceProfile } from "../profile";
import type { components } from "../schema";
import type { Failed } from "./failures";

type Decision = components["schemas"]["Decision"];
type CopyInfo = components["schemas"]["CopyInfo"];
type Source = components["schemas"]["SourceView"];

/** Codecs this browser failed to decode in a work, by the server's names. */
export interface Refused {
  work: string;
  audio: string[];
  video: string[];
  /** Of `audio`, those left out though the browser didn't say whose track it refused. */
  guessed: string[];
  /** Where the furthest of them was, in ms: played past it without them, they're what was refused. */
  guessedFrom: number;
}

/** The last the server converts to: never left out, or nothing would be left to play. */
const LAST_RESORT = { audio: "aac", video: "h264" } as const;

/** Whether a stream's codec can be left out, for the server to convert to another. */
export function canLeaveOut(kind: "audio" | "video", codec: string | null | undefined): codec is string {
  return !!codec && codec !== LAST_RESORT[kind];
}

/** The profile without the codecs this browser failed to decode: the server converts them instead. */
export function withoutRefused(profile: DeviceProfile, refused: { audio: string[]; video: string[] }): DeviceProfile {
  if (!refused.audio.length && !refused.video.length) return profile;
  const kept = (codecs: string[]) => codecs.filter((c) => !refused.audio.includes(c));
  return {
    ...profile,
    audio_decode: kept(profile.audio_decode),
    audio_passthrough: kept(profile.audio_passthrough),
    video: profile.video.filter((v) => !refused.video.includes(v.codec)),
  };
}

/**
 * A decoder refused what `d` sent it at `at`, as it is, copied or
 * converted: that codec is left out of the profile for the rest of the
 * work, and the server converts to another. The track the browser named,
 * else the audio first, then the video; never AAC or H.264, the last the
 * server converts to. Of several parts joined, those read by then, the
 * furthest first: the next is read while this one plays. What the one
 * playing sends too comes last, as it plays there. With the video left
 * out, the audio left out on a guess before it wasn't it, and comes back.
 * Whether there was one to leave out. `source` is the file it plays at
 * `at`, of a copy of several parts.
 */
export function refuse(
  r: Refused,
  d: Decision,
  why: Failed,
  copy: CopyInfo | undefined,
  at: number,
  source: Source | null,
): boolean {
  const { track } = why;
  const audioTrack = copy?.audio_tracks.find((t) => t.id === (d.audio ?? copy.audio));
  const sent =
    d.method === "direct"
      ? [{ from: at, output: source ?? { audio: audioTrack, video: { codec: copy?.video_codec } } }]
      : outputsRead(d, at, why.read ?? at);
  const playing = sent.at(-1);
  const candidates = sent.flatMap(({ from, output }) =>
    (["audio", "video"] as const)
      .filter((kind) => !track || kind === track)
      .map((kind) => ({ kind, from, codec: output[kind]?.codec }))
      .filter(({ kind, codec }) => output === playing?.output || codec !== playing?.output[kind]?.codec),
  );
  for (const { kind, from, codec } of candidates) {
    if (!canLeaveOut(kind, codec) || r[kind].includes(codec)) continue;
    if (kind === "audio") {
      if (!track) {
        r.guessedFrom = r.guessed.length ? Math.max(r.guessedFrom, from) : from;
        r.guessed = [...r.guessed, codec];
      }
    } else {
      r.audio = r.audio.filter((c) => !r.guessed.includes(c));
      r.guessed = [];
    }
    r[kind] = [...r[kind], codec];
    return true;
  }
  return false;
}
