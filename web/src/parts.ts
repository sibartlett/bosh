// A copy of several parts (specs/playback.md#streams), played as it is: the
// parts' files one after the other, in one timeline. A stream joins them on
// the server, so it plays as any other.
import type { Cue } from "./subtitles";

/** A part, where it starts in the copy's timeline and how long it is, in ms. */
export interface Part {
  url?: string | null;
  start_ms: number;
  duration_ms?: number | null;
}

/** Whether a decision plays its parts' files one after the other: played as it is, a copy of several parts. */
export function playsParts(decision: { method: string; parts?: readonly Part[] }): boolean {
  const parts = decision.parts ?? [];
  return decision.method === "direct" && parts.length > 1 && parts.every((p) => !!p.url);
}

/** The part at `ms` in the copy's timeline, and where in it, in ms: the last part for a time past them all. */
export function partAt(parts: readonly Part[], ms: number): { index: number; offset: number } {
  let index = 0;
  parts.forEach((part, i) => {
    if (part.start_ms <= ms) index = i;
  });
  return { index, offset: Math.max(0, ms - (parts[index]?.start_ms ?? 0)) };
}

/** The cues of the copy's timeline that show in `part`, at its own times, in seconds. */
export function cuesOfPart(cues: Cue[], part: Part): Cue[] {
  const start = part.start_ms / 1000;
  const end = part.duration_ms == null ? Infinity : start + part.duration_ms / 1000;
  return cues
    .filter((cue) => cue.end > start && cue.start < end)
    .map((cue) => ({ ...cue, start: Math.max(0, cue.start - start), end: cue.end - start }));
}
