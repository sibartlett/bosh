// The Subtitles menu's words (specs/web.md#the-player): the server lists a
// copy's tracks; these name them, and fetch those shown beside the stream.
import { fetchApi } from "./api";
import { caseless } from "./caseless";
import { t } from "./i18n";
import type { components } from "./schema";
import { markWords } from "./format";
import { languageName } from "./names";
import { readPlace, withoutTags, type CuePlace } from "./player/cuePlace";

export type SubtitleTrack = components["schemas"]["SubtitleTrackInfo"];

/** How often subtitles still being read are fetched again. */
export const AGAIN_EVERY_MS = 5_000;

/** A track's name in the menu: "English · SDH", "French · Forced", "English · Commentary", "English · File" (a subtitle file beside the video). */
export function subtitleLabel(track: SubtitleTrack): string {
  const language = track.language ? languageName(track.language) : null;
  const parts: string[] = [];
  // A file's number is no name: it's named by its format ("SRT · File"),
  // which tells apart the files a video's name alone gives.
  parts.push(
    language ?? track.title ?? (track.external ? formatName(track.codec) : t("audio.track", { id: track.id })),
  );
  // A title that is the language's name, in capitals or not ("ENGLİSH"), isn't said twice.
  if (track.title && language && caseless(track.title) !== caseless(language)) parts.push(track.title);
  // The marks the title doesn't say: forced, SDH, and a commentary's.
  parts.push(
    ...markWords(track, {
      forced: t("subtitles.forced"),
      hearing_impaired: t("subtitles.sdh"),
      commentary: t("subtitles.commentary"),
    }),
  );
  if (track.external) parts.push(t("subtitles.file"));
  return parts.join(" · ");
}

/** A subtitle format's short name, as its file's extension says it. */
function formatName(codec: string): string {
  const names: Record<string, string> = {
    subrip: "SRT",
    webvtt: "WebVTT",
    ass: "ASS",
    ssa: "SSA",
    hdmv_pgs_subtitle: "PGS",
  };
  return names[codec] ?? t("subtitles.subtitles");
}

/** What a fetch of subtitles beside the stream gave: the WebVTT, and whether more are to come. */
export interface Fetched {
  text: string;
  complete: boolean;
}

/** Fetches subtitles beside the stream: all of them, or those the server has read so far. */
export async function fetchSubtitles(url: string, signal: AbortSignal): Promise<Fetched> {
  const response = await fetchApi(new Request(new URL(url, globalThis.location.origin).href, { signal }));
  if (!response.ok) throw new Error(t("subtitles.answered", { status: response.status }));
  return {
    text: await response.text(),
    complete: response.headers.get("X-Bosh-Complete") !== "0",
  };
}

/** A cue of WebVTT: when it shows, in seconds, its text, and where its file puts it, where it says. */
export interface Cue {
  start: number;
  end: number;
  text: string;
  place?: CuePlace;
}

/** The most cues shown at a time, the first of them: more fill the picture, and a file can have thousands at once, which hold up the browser. */
export const AT_ONCE = 50;

/** A text track's cues as added, by when they show: those that show at exactly the same time in the file's order. */
export type Shown<C> = Map<string, { said: string; cue: C }[]>;

/**
 * Adds `cues` read again to `track`: those already there left as they are,
 * and at a time where some changed or went, all from the first that did
 * put in again.
 */
export function addCues<C>(
  track: { addCue(cue: C): void; removeCue(cue: C): void },
  shown: Shown<C>,
  cues: Cue[],
  make: (cue: Cue) => C,
) {
  const read = new Map<string, Cue[]>();
  for (const cue of cues) {
    const key = `${cue.start} ${cue.end}`;
    const together = read.get(key);
    if (!together) read.set(key, [cue]);
    else if (together.length < AT_ONCE) together.push(cue);
  }
  // Moved, it's put in again as one whose text changed is.
  const says = ({ text, place }: Cue) => (place ? JSON.stringify([text, place]) : text);
  for (const [key, now] of read) {
    const before = shown.get(key) ?? [];
    let same = 0;
    while (same < now.length && says(now[same]!) === before[same]?.said) same++;
    if (same === now.length && same === before.length) continue;
    // The browser stacks them in the order they're added: from the first that changed, all are added again.
    for (const { cue } of before.splice(same)) track.removeCue(cue);
    for (const cue of now.slice(same)) {
      const made = make(cue);
      before.push({ said: says(cue), cue: made });
      track.addCue(made);
    }
    shown.set(key, before);
  }
}

/** `01:02:03.456` or `02:03.456`, in seconds; null for anything else. */
function seconds(time: string): number | null {
  const match = /^(?:(\d+):)?(\d{2}):(\d{2})\.(\d{3})$/.exec(time.trim());
  if (!match) return null;
  const [, hours, minutes, secs, ms] = match;
  return Number(hours ?? 0) * 3600 + Number(minutes) * 60 + Number(secs) + Number(ms) / 1000;
}

/** What an ASS script draws a sign's shape with ("m 0 0 l 100 0 100 100"), which the transcoder leaves in as text. */
const DRAWING = /^[mn] ?-?[\d.]+ -?[\d.][\d .mnlbspc-]*$/;

/**
 * The cues of a WebVTT file, as the transcoder writes them. Left out:
 * blocks that aren't cues (the header, notes, styles) or have no words,
 * and what an ASS script draws a line or a sign with beside its text, at
 * the same time: its shapes, and its copies in other styles, in the same place.
 */
export function parseCues(vtt: string): Cue[] {
  const cues: Cue[] = [];
  const said = new Set<string>();
  for (const block of vtt
    .replace(/\r\n?/g, "\n")
    .trim()
    .split(/\n{2,}/)) {
    const lines = block.split("\n");
    const at = lines.findIndex((line) => line.includes("-->"));
    if (at < 0) continue;
    const [from, rest = ""] = lines[at]!.split("-->");
    const start = seconds(from ?? "");
    const [until = "", ...settings] = rest.trim().split(/\s+/);
    const end = seconds(until);
    const text = lines.slice(at + 1).join("\n");
    if (start === null || end === null || end < start || !text) continue;
    const plain = withoutTags(text).replace(/\s+/g, " ").trim();
    const place = readPlace(settings.join(" "));
    // The same words elsewhere on the picture are a sign of their own.
    const key = `${start} ${end} ${JSON.stringify(place)} ${plain}`;
    if (!plain || DRAWING.test(plain) || said.has(key)) continue;
    said.add(key);
    cues.push({ start, end, text, ...(place && { place }) });
  }
  return cues;
}
