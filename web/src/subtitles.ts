// The Subtitles menu's words (specs/web.md#the-player): the server lists a
// copy's tracks; these name them, and fetch those shown beside the stream.
import type { components } from "./schema";

export type SubtitleTrack = components["schemas"]["SubtitleTrackInfo"];

/** How often subtitles still being read are fetched again. */
export const AGAIN_EVERY_MS = 5_000;

/** A language's name, from the code a file gives ("eng", "fre", "en"); the code where the browser can't name it. */
export function languageName(code: string): string {
  try {
    const name = new Intl.DisplayNames(undefined, { type: "language" }).of(code);
    if (name && name.toLowerCase() !== code.toLowerCase()) return name;
  } catch {
    // Not a code the browser takes.
  }
  return code;
}

/** A track's name in the menu: "English · SDH", "French · Forced", "Commentary". */
export function subtitleLabel(track: SubtitleTrack): string {
  const language = track.language ? languageName(track.language) : null;
  const parts: string[] = [];
  parts.push(language ?? track.title ?? `Track ${track.id}`);
  if (track.title && language && track.title.toLowerCase() !== language.toLowerCase()) parts.push(track.title);
  if (track.forced && !/forced/i.test(track.title ?? "")) parts.push("Forced");
  if (track.hearing_impaired && !/sdh|hearing/i.test(track.title ?? "")) parts.push("SDH");
  return parts.join(" · ");
}

/** What a fetch of subtitles beside the stream gave: the WebVTT, and whether more are to come. */
export interface Fetched {
  text: string;
  complete: boolean;
}

/** Fetches subtitles beside the stream: all of them, or those the server has read so far. */
export async function fetchSubtitles(url: string, signal: AbortSignal): Promise<Fetched> {
  const response = await globalThis.fetch(new Request(new URL(url, globalThis.location.origin).href, { signal }));
  if (!response.ok) throw new Error(`The subtitles answered ${response.status}.`);
  return { text: await response.text(), complete: response.headers.get("X-Bosh-Complete") !== "0" };
}
