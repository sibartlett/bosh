// Where a download come to in turn starts (specs/web.md#offline-downloads):
// as its stream would (specs/playback.md#the-queue), from its place, but
// for an old rewatch's, passed by. The server works that out
// (`begins_in_turn`): asked while Bosh answers, else as kept with the
// download. An episode finished only now, which the server may not have
// heard of, makes the place of the next, seen before, an old one.
import type { WorkDetail } from "../api";
import type { DownloadedChoice } from "../play";
import type { Entry } from "../queue/data";
import { SPECIALS } from "../shows/episodes";
import type { Kept } from "./kept";

/** What the server says of a title come to in turn. */
export type Told = Pick<WorkDetail, "watched" | "begins_in_turn">;

/** How an episode was come to: after another of its show, or by its show's Play. */
export interface Turn {
  /** The one played before it, of the same run, was finished just now. */
  finished: boolean;
  /** Left out where Bosh wasn't asked, or didn't answer. */
  told?: Told;
}

/** Where a title is in its show, if it's an episode. */
interface Place {
  show?: string | null;
  season?: number | null;
}

/** Whether both are episodes of one show, and of its own seasons or its specials alike. */
export const sameRun = (a: Place, b: Place) =>
  !!a.show && a.show === b.show && (a.season === SPECIALS) === (b.season === SPECIALS);

/** Whether a play of `kept` got past where it counts as watched: as the server said, else most of its length. */
export function finishedAt(kept: Kept, positionMs: number): boolean {
  const from = kept.watchedFrom ?? kept.finishedFrom ?? (kept.durationMs ? kept.durationMs * 0.9 : Infinity);
  return positionMs >= from;
}

/**
 * Whether an episode come to by `turn` begins, though it has a place.
 * `unsent`: it was played here since the server last heard, so only a
 * finish since makes that place an old one.
 */
export function beginsInTurn(turn: Turn, kept?: Kept, unsent = false): boolean {
  const { watched, begins_in_turn: old } = turn.told ?? {
    watched: !!kept?.watched,
    begins_in_turn: !!kept?.oldRewatch,
  };
  return watched && (turn.finished || (old && !unsent));
}

/** What the server said of `work` for a {@link Turn}, and the place it has. */
export const toldOf = (work: WorkDetail | undefined): { told?: Told; fromMs?: number } =>
  work
    ? {
        told: { watched: work.watched, begins_in_turn: work.begins_in_turn },
        fromMs: work.resume?.position_ms,
      }
    : {};

/** How a queue's `next` is played from its download once `now` has been, by what Bosh `said` of it as it was named. */
export function comesAfter(now: Entry | null | undefined, next: Entry, said: WorkDetail | undefined): DownloadedChoice {
  const { told, fromMs } = toldOf(said);
  if (next.kind !== "episode") return { fromMs };
  const at = (entry?: Entry | null) => ({ show: entry?.show_id, season: entry?.season });
  return { fromMs, turn: { finished: sameRun(at(now), at(next)), told } };
}
