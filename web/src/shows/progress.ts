// Where a profile is in a show, and marking its episodes: the seam the
// shows' playback (feature/shows-playback) fills in. Until the server
// says what's next up and marks a season at once, they're worked out here
// from what the show's page has, by catalog.md#next-up's rules as far as
// a page can see them:
//
// - Next up is the episode part way through, else the first aired one
//   here not yet watched, in the first season with one left; specials,
//   episodes not in the library and those yet to air are passed over, and
//   two in one file are one step.
// - Marking a season (or the whole show) marks its aired episodes here
//   one by one with `PUT /works/{id}/watched`, and Undo puts each mark
//   back as it was.
//
// When the server gives `next_up` on a show, or a route for a season's
// marks, only this file changes.
import type { QueryClient } from "@tanstack/react-query";
import { api, call } from "../api";
import { markWatched, refreshWatchState, type WatchedChange } from "../watchState";
import { SPECIALS, type EpisodeInfo, type SeasonDetail, type SeasonInfo, type ShowDetail } from "./episodes";

/** A season's episodes, as the page asks for them. */
export function seasonQuery(show: string, number: number) {
  return {
    queryKey: ["season", show, number],
    queryFn: () => call(api.GET("/api/v1/shows/{id}/seasons/{number}", { params: { path: { id: show, number } } })),
  };
}

/** A show with its seasons counted, as the page asks for it. */
export function showQuery(show: string) {
  return {
    queryKey: ["show", show],
    queryFn: () => call(api.GET("/api/v1/shows/{id}", { params: { path: { id: show } } })),
  };
}

/** An episode the show's Play would play, or one coming. */
export interface Place {
  season: number;
  episode: EpisodeInfo;
}

/** Whether an episode can be played: aired, with a copy here. */
export function playable(episode: EpisodeInfo): boolean {
  return episode.state === "here" && episode.copies > 0;
}

/** Whether a season still has episodes here to watch, by its counts. */
function hasLeft(season: SeasonInfo): boolean {
  return season.number !== SPECIALS && season.copied > season.watched_here;
}

/**
 * The season Next up is in, by the seasons' counts: the first of the
 * show's own with episodes here left to watch; none when it's caught up.
 */
export function nextSeason(show: ShowDetail): number | null {
  return show.seasons.find(hasLeft)?.number ?? null;
}

/** The season the next episode to air is in, when one is coming. */
export function comingSeason(show: ShowDetail): number | null {
  return show.seasons.find((s) => s.number !== SPECIALS && s.aired < s.episodes)?.number ?? null;
}

/** The season the page opens on: Next up's, else what's coming, else the first. */
export function openingSeason(show: ShowDetail): number | null {
  return nextSeason(show) ?? comingSeason(show) ?? show.seasons[0]?.number ?? null;
}

/** Next up in a season: the one part way through, else the first here not yet watched. */
export function nextIn(season: SeasonDetail): Place | null {
  if (season.number === SPECIALS) return null;
  const rows = season.episodes.filter(playable);
  const going = rows.find((e) => e.resume && !e.watched);
  const next = going ?? rows.find((e) => !e.watched);
  return next ? { season: season.number, episode: next } : null;
}

/** The next episode to air in a season, for the line once the profile is caught up. */
export function comingIn(season: SeasonDetail): Place | null {
  const next = season.episodes.find((e) => e.state === "to_air");
  return next ? { season: season.number, episode: next } : null;
}

/** The episodes a season's Mark marks: aired, with a copy here, as one row each. */
export function markable(season: SeasonDetail): EpisodeInfo[] {
  return season.episodes.filter(playable);
}

/** Every episode a row stands for: itself, and the second of two in one file. */
function idsOf(episode: EpisodeInfo): string[] {
  return [episode.id, ...(episode.also ?? []).map((e) => e.id)];
}

/** What a mark did to each episode, to put back. */
type Undone = { id: string; body: WatchedChange }[];

/** How many marks go at once. */
const AT_ONCE = 4;

/**
 * Runs `work` on each of `items`, a few at a time. The first failure stops
 * what hasn't started; it's thrown once those under way have finished.
 */
async function inTurn<T, R>(items: readonly T[], work: (item: T) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array<R>(items.length);
  let next = 0;
  let failed = false;
  const runner = async () => {
    while (!failed && next < items.length) {
      const at = next++;
      try {
        out[at] = await work(items[at] as T);
      } catch (error) {
        failed = true;
        throw error;
      }
    }
  };
  const ran = await Promise.allSettled(Array.from({ length: Math.min(AT_ONCE, items.length) }, runner));
  const problem = ran.find((r): r is PromiseRejectedResult => r.status === "rejected");
  if (problem) throw problem.reason;
  return out;
}

/**
 * Marks `episodes` (and the second of each pair) watched or not; resolves
 * with what puts them back, for Undo. A failure part way leaves what was
 * marked marked, and is thrown with the `undo` for those.
 */
export async function markEpisodes(client: QueryClient, show: string, episodes: readonly EpisodeInfo[], watched: boolean): Promise<() => Promise<void>> {
  const ids = episodes.flatMap(idsOf);
  const undone: Undone = [];
  const undo = async () => {
    try {
      await inTurn(undone, ({ id, body }) => markWatched(id, body));
    } finally {
      await refreshShow(client, show, ids);
    }
  };
  try {
    await inTurn(ids, async (id) => {
      const state = await markWatched(id, { watched });
      undone.push({ id, body: { watched: state.was_watched, restore: state.undo } });
    });
  } catch (error) {
    // What was marked before it failed can still be put back.
    if (undone.length > 0 && error instanceof Error) Object.assign(error, { undo });
    throw error;
  } finally {
    await refreshShow(client, show, ids);
  }
  return undo;
}

/** Every season of a show that marking it all marks: its own, here and aired. */
export async function showEpisodes(client: QueryClient, show: ShowDetail): Promise<EpisodeInfo[]> {
  const seasons = show.seasons.filter((s) => s.number !== SPECIALS && s.copied > 0);
  const loaded = await inTurn(seasons, (s) => client.fetchQuery(seasonQuery(show.id, s.number)));
  return loaded.flatMap(markable);
}

/** The show's page, its seasons, and what shows the episodes' marks, asked for again. */
export async function refreshShow(client: QueryClient, show: string, episodes: readonly string[] = []): Promise<void> {
  await Promise.all([
    client.invalidateQueries({ queryKey: ["show", show] }),
    client.invalidateQueries({ queryKey: ["season", show] }),
    refreshWatchState(client, show),
    // Only the episodes' pages open are asked for again; the rest are marked stale.
    ...episodes.map((id) => client.invalidateQueries({ queryKey: ["work", id] })),
  ]);
}
