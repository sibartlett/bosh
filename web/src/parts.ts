// A copy of several parts (specs/playback.md#streams), played as it is: the
// parts' files one after the other, in one timeline. A stream joins them on
// the server, so it plays as any other.
import type { components } from "./schema";
import type { Cue } from "./subtitles";

type Output = components["schemas"]["OutputAnswer"];

/** A part, where it starts in the copy's timeline and how long it is, in ms. */
export interface Part {
  url?: string | null;
  start_ms: number;
  duration_ms?: number | null;
  /** What a stream that joins the parts sends in this one. */
  output?: Output | null;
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

/**
 * What a decision's stream sends at `ms`: of several parts joined, what the
 * part there does; null, played as it is. Where a part after one of unknown
 * length starts isn't known, so none of those is taken to be playing.
 */
export function outputAt(decision: { output?: Output | null; parts?: readonly Part[] }, ms: number): Output | null {
  const all = decision.parts ?? [];
  const unknown = all.findIndex((part) => part.duration_ms == null);
  const parts = unknown < 0 ? all : all.slice(0, unknown + 1);
  return parts[partAt(parts, ms).index]?.output ?? decision.output ?? null;
}

/** The cues of the copy's timeline that show in `part`, at its own times, in seconds. */
export function cuesOfPart(cues: Cue[], part: Part): Cue[] {
  const start = part.start_ms / 1000;
  const end = part.duration_ms == null ? Infinity : start + part.duration_ms / 1000;
  return cues
    .filter((cue) => cue.end > start && cue.start < end)
    .map((cue) => ({ ...cue, start: Math.max(0, cue.start - start), end: cue.end - start }));
}
