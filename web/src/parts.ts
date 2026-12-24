// A copy of several parts (specs/playback.md#streams), played as it is: the
// parts' files one after the other, in one timeline. A stream joins them on
// the server, so it plays as any other.
import type { components } from "./schema";
import type { Cue } from "./subtitles";

type Output = components["schemas"]["OutputAnswer"];
type Source = components["schemas"]["SourceView"];

/** A stream read to within this of where a part starts, in ms, may have read into it: a part's sound and picture end apart. */
const JOIN_WITHIN_MS = 1_000;

/** A part, where it starts in the copy's timeline and how long it is, in ms. */
export interface Part {
  url?: string | null;
  start_ms: number;
  duration_ms?: number | null;
  /** What a stream that joins the parts sends in this one. */
  output?: Output | null;
  /** Its file as it is, of several. */
  source?: Source | null;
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

/** The parts whose start is known: where one after a part of unknown length starts isn't, so none of those is taken to be playing. */
function placed(parts: readonly Part[]): readonly Part[] {
  const unknown = parts.findIndex((part) => part.duration_ms == null);
  return unknown < 0 ? parts : parts.slice(0, unknown + 1);
}

/** The part of a stream that joins them playing at `ms`. */
export function joinedAt(parts: readonly Part[], ms: number): Part | null {
  const known = placed(parts);
  return known[partAt(known, ms).index] ?? null;
}

/**
 * What a decision's stream sends at `ms`: of several parts joined, what the
 * part there does; null, played as it is.
 */
export function outputAt(decision: { output?: Output | null; parts?: readonly Part[] }, ms: number): Output | null {
  return joinedAt(decision.parts ?? [], ms)?.output ?? decision.output ?? null;
}

/**
 * What a stream playing at `ms` and read as far as `read` had been sent, by
 * part and from where on, the furthest first: a part is read, and its codecs
 * refused, while the one before still plays.
 */
export function outputsRead(
  decision: { output?: Output | null; parts?: readonly Part[] },
  ms: number,
  read: number,
): { from: number; output: Output }[] {
  const known = placed(decision.parts ?? []);
  const from = partAt(known, ms).index;
  const to = partAt(known, read + JOIN_WITHIN_MS).index;
  const sent = known
    .slice(from, to + 1)
    .flatMap(({ start_ms, output }) => (output ? { from: Math.max(ms, start_ms), output } : []));
  return sent.length ? sent.reverse() : decision.output ? [{ from: ms, output: decision.output }] : [];
}

/** The cues of the copy's timeline that show in `part`, at its own times, in seconds. */
export function cuesOfPart(cues: Cue[], part: Part): Cue[] {
  const start = part.start_ms / 1000;
  const end = part.duration_ms == null ? Infinity : start + part.duration_ms / 1000;
  return cues
    .filter((cue) => cue.end > start && cue.start < end)
    .map((cue) => ({ ...cue, start: Math.max(0, cue.start - start), end: cue.end - start }));
}
