// Where a download come to in turn starts (specs/web.md#offline-downloads):
// as its stream would (specs/playback.md#the-queue), from its place, but
// for an old rewatch's, passed by. The server works that out: asked while
// Bosh answers, else as it last said it of the download, at a check-in. An
// episode finished only now, which the server may not have heard of, makes
// the place of the next, seen before, an old one.
import type { WorkDetail } from "../api";
import type { DownloadedChoice } from "../play";
import type { Entry } from "../queue/data";
import { SPECIALS } from "../shows/episodes";
import type { Kept } from "./kept";

/** What the server says of a title come to in turn. */
export interface Told {
  watched: boolean;
  /** Its stream begins: it has no place, or an old rewatch's. */
  begins: boolean;
}

/** How a title was come to: after another, or by its show's Play. */
export interface Turn {
  /** An episode, and the one played before it, of the same run, was finished just now. */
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
 * Whether a title come to by `turn` begins, whatever place it has.
 * `unsentMs`: where it was played to here since the server last heard, a
 * place of this viewing's unless that finished it, or another has since.
 */
export function beginsInTurn(turn: Turn, kept?: Kept, unsentMs?: number): boolean {
  const { finished, told } = turn;
  if (unsentMs !== undefined) {
    const seen = told?.watched || kept?.watched;
    return (!!kept && finishedAt(kept, unsentMs)) || (finished && !!seen);
  }
  if (told) return told.begins || (finished && told.watched);
  return !!kept?.watched && (finished || !!kept.oldRewatch);
}

/** What the server said of `work` for a {@link Turn}, and the place it has. */
export const toldOf = (work: WorkDetail | null | undefined): { told?: Told; fromMs?: number } =>
  work
    ? {
        told: { watched: work.watched, begins: !work.resume || work.begins_in_turn },
        fromMs: work.resume?.position_ms,
      }
    : {};

/** How a queue's `next` is played from its download once `now` has been, by what Bosh `said` of it as it was named. */
export function comesAfter(now: WorkDetail | undefined, next: Entry, said: WorkDetail | undefined): DownloadedChoice {
  const { told, fromMs } = toldOf(said);
  const finished = sameRun(
    { show: now?.show?.id, season: now?.show?.season },
    { show: next.show_id, season: next.season },
  );
  return { fromMs, turn: { finished, told } };
}
