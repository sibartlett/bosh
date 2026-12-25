// Where a profile is in a show, and marking its episodes. The server says
// what's next up (`next` on `GET /shows/{id}`, by catalog.md#next-up's
// rules) and marks a season or a whole show at once, with one Undo
// (`PUT /shows/{id}/watched`, `PUT /shows/{id}/seasons/{number}/watched`).
// Marking either of two episodes in one file marks both.
import type { QueryClient } from "@tanstack/react-query";
import { api, call } from "../api";
import { markWatched, refreshWatchState } from "../watchState";
import { SPECIALS, type EpisodeInfo, type SeasonDetail, type ShowDetail } from "./episodes";

/** A season's episodes, as the page asks for them. */
export function seasonQuery(show: string, number: number) {
  return {
    queryKey: ["season", show, number],
    queryFn: () => call(api.GET("/api/v1/shows/{id}/seasons/{number}", { params: { path: { id: show, number } } })),
  };
}

/** A show with its seasons counted and its Next up, as the page asks for it. */
export function showQuery(show: string) {
  return {
    queryKey: ["show", show],
    queryFn: () => call(api.GET("/api/v1/shows/{id}", { params: { path: { id: show } } })),
  };
}

/** An episode coming, in its season. */
export interface Place {
  season: number;
  episode: EpisodeInfo;
}

/** Whether an episode can be played: aired, with a copy here. */
export function playable(episode: EpisodeInfo): boolean {
  return episode.state === "here" && episode.copies > 0;
}

/** Whether the show's Next up is one to go on with: part way through, or the next not begun. */
export function goingOn(show: ShowDetail): boolean {
  return show.next?.why === "resume" || show.next?.why === "next";
}

/**
 * Where a show's Play goes on from in its Next up: that episode's place, else null, for its beginning. Only an
 * episode the show resumes has one: caught up, or on to the next, an old place in it isn't gone back to.
 */
export function showPlace(next: ShowDetail["next"]) {
  return next?.why === "resume" ? (next.resume ?? null) : null;
}

/** The season the next episode to air is in, when one is coming. */
export function comingSeason(show: ShowDetail): number | null {
  return show.seasons.find((s) => s.number !== SPECIALS && s.aired < s.episodes)?.number ?? null;
}

/** The season the page opens on: Next up's, else what's coming, else the first. */
export function openingSeason(show: ShowDetail): number | null {
  return (goingOn(show) ? show.next?.season : null) ?? comingSeason(show) ?? show.seasons[0]?.number ?? null;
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

/** What a season or show mark marks: one season, or the show's own (specials apart). */
export type Marked = { season: number } | "show";

function putMarks(show: string, what: Marked, body: { watched?: boolean; restore?: string }) {
  return what === "show"
    ? call(api.PUT("/api/v1/shows/{id}/watched", { params: { path: { id: show } }, body }))
    : call(
        api.PUT("/api/v1/shows/{id}/seasons/{number}/watched", {
          params: { path: { id: show, number: what.season } },
          body,
        }),
      );
}

/**
 * Marks a season's episodes, or the whole show's, watched or not; resolves
 * with what puts their marks back, for Undo.
 */
export async function markEpisodes(
  client: QueryClient,
  show: string,
  what: Marked,
  watched: boolean,
): Promise<() => Promise<void>> {
  let ids: string[] = [];
  try {
    const marked = await putMarks(show, what, { watched });
    ids = marked.episodes.map((e) => e.id);
    return async () => {
      try {
        await putMarks(show, what, { restore: marked.undo });
      } finally {
        await refreshShow(client, show, ids);
      }
    };
  } finally {
    await refreshShow(client, show, ids);
  }
}

/** Marks one episode (both, for two in one file) watched or not. */
export async function markEpisode(
  client: QueryClient,
  show: string,
  episode: EpisodeInfo,
  watched: boolean,
): Promise<void> {
  try {
    await markWatched(episode.id, { watched });
  } finally {
    await refreshShow(client, show, [episode.id, ...(episode.also ?? []).map((e) => e.id)]);
  }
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
