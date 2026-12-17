// The Subtitles menu's words (specs/web.md#the-player): the server lists a
// copy's tracks; these name them, and fetch those shown beside the stream.
import { fetchApi } from "./api";
import { caseless } from "./caseless";
import { t } from "./i18n";
import type { components } from "./schema";
import { markWords } from "./format";
import { languageName } from "./names";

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
  if (track.forced && !/forced/i.test(track.title ?? "")) parts.push(t("subtitles.forced"));
  // The marks the title doesn't say: SDH, and a commentary's.
  parts.push(
    ...markWords(
      { title: track.title, hearingImpaired: track.hearing_impaired, commentary: track.commentary },
      { hearingImpaired: t("subtitles.sdh"), commentary: t("subtitles.commentary") },
    ),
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

/** A cue of WebVTT: when it shows, in seconds, and its text. */
export interface Cue {
  start: number;
  end: number;
  text: string;
}

/** A text track's cues as added, by when they show. */
export type Shown<C> = Map<string, { text: string; cue: C }>;

/**
 * Adds `cues` read again to `track`: those already there left as they are,
 * one whose text changed put in place of the one before.
 */
export function addCues<C>(
  track: { addCue(cue: C): void; removeCue(cue: C): void },
  shown: Shown<C>,
  cues: Cue[],
  make: (cue: Cue) => C,
) {
  for (const cue of cues) {
    const key = `${cue.start} ${cue.end}`;
    const before = shown.get(key);
    if (before?.text === cue.text) continue;
    if (before) track.removeCue(before.cue);
    const made = make(cue);
    shown.set(key, { text: cue.text, cue: made });
    track.addCue(made);
  }
}

/** `01:02:03.456` or `02:03.456`, in seconds; null for anything else. */
function seconds(time: string): number | null {
  const match = /^(?:(\d+):)?(\d{2}):(\d{2})\.(\d{3})$/.exec(time.trim());
  if (!match) return null;
  const [, hours, minutes, secs, ms] = match;
  return Number(hours ?? 0) * 3600 + Number(minutes) * 60 + Number(secs) + Number(ms) / 1000;
}

/** The cues of a WebVTT file, as the transcoder writes them; blocks that aren't cues (the header, notes, styles) left out. */
export function parseCues(vtt: string): Cue[] {
  const cues: Cue[] = [];
  for (const block of vtt
    .replace(/\r\n?/g, "\n")
    .trim()
    .split(/\n{2,}/)) {
    const lines = block.split("\n");
    const at = lines.findIndex((line) => line.includes("-->"));
    if (at < 0) continue;
    const [from, rest = ""] = lines[at]!.split("-->");
    const start = seconds(from ?? "");
    const end = seconds(rest.trim().split(/\s+/)[0] ?? "");
    const text = lines.slice(at + 1).join("\n");
    if (start === null || end === null || end < start || !text) continue;
    cues.push({ start, end, text });
  }
  return cues;
}
