// The profile's marks on a work (specs/catalog.md#peoples-data): watched
// or unwatched from a work's More, and taken off Continue Watching from
// Home, each with Undo, which sends the state before it back. What shows
// a work's watched mark or place is brought up to date after each, here or
// in another tab or a Jellyfin app (the event stream's `work_changed`).
import type { QueryClient, QueryKey } from "@tanstack/react-query";
import { api, call, type WorkDetail } from "./api";
import { myListKey } from "./myList/myList";
import type { components } from "./schema";

export type WatchedChange = components["schemas"]["WatchedChange"];
export type WatchedState = components["schemas"]["WatchedState"];
export type HiddenState = components["schemas"]["HiddenState"];

export function markWatched(work: string, body: WatchedChange): Promise<WatchedState> {
  return call(api.PUT("/api/v1/works/{id}/watched", { params: { path: { id: work } }, body }));
}

export function hideFromContinue(work: string, hidden: boolean): Promise<HiddenState> {
  return call(api.PUT("/api/v1/works/{id}/hidden", { params: { path: { id: work } }, body: { hidden } }));
}

/** The lists of titles from any library: search, people's pages, My List, collections, playlists, box sets, More like this and Discover. */
export const titleLists: readonly QueryKey[] = [
  ["search"],
  ["person"],
  myListKey,
  ["collection-works"],
  ["playlists"],
  ["box-sets"],
  ["related"],
];

/** The lists that show a work's badge and place: libraries' and those from any library. */
function refreshLists(client: QueryClient): Promise<unknown> {
  return Promise.all([["works"], ...titleLists].map((queryKey) => client.invalidateQueries({ queryKey })));
}

/**
 * The work's page, Home and its library's home, which show its place
 * first; and, for an episode, its season's rows and its show's Play.
 */
function refreshPlace(client: QueryClient, work: string): Promise<unknown> {
  // An episode in a season asked for: that season and its show's page. One
  // not known to be a film, yet in no season asked for: every show page
  // open, as its show can't be told.
  const listed = client.getQueriesData({ queryKey: ["season"] }).filter(([, data]) => lists(data, work));
  const kind = (client.getQueryData(["work", work]) as { kind?: string } | undefined)?.kind;
  const shows =
    listed.length > 0
      ? listed.flatMap(([key]) => [
          client.invalidateQueries({ queryKey: key, exact: true }),
          client.invalidateQueries({ queryKey: ["show", key[1]] }),
          // Playing an episode follows its show.
          client.invalidateQueries({ queryKey: ["work", key[1]] }),
        ])
      : kind === undefined || kind === "episode"
        ? [
            client.invalidateQueries({ queryKey: ["show"] }),
            client.invalidateQueries({ queryKey: ["season"] }),
            ...client
              .getQueriesData({ queryKey: ["show"] })
              .map(([key]) => client.invalidateQueries({ queryKey: ["work", key[1]] })),
          ]
        : kind === "show"
          ? // A show's own page (its artwork, chosen anew).
            [client.invalidateQueries({ queryKey: ["show", work] })]
          : [];
  return Promise.all([
    client.invalidateQueries({ queryKey: ["work", work] }),
    client.invalidateQueries({ queryKey: ["home"] }),
    client.invalidateQueries({ queryKey: ["library-home"] }),
    ...shows,
  ]);
}

/** Whether a season's page, as asked for, lists episode `work`. */
function lists(data: unknown, work: string): boolean {
  const episodes = (data as { episodes?: { id: string; also?: { id: string }[] }[] } | undefined)?.episodes;
  return !!episodes?.some((e) => e.id === work || e.also?.some((a) => a.id === work));
}

/** Everything that shows `work`'s watched mark or place, asked for again; done once they're back. */
export function refreshWatchState(client: QueryClient, work: string): Promise<unknown> {
  return Promise.all([refreshPlace(client, work), refreshLists(client)]);
}

/** How long at least between asking again for a place that moves on. */
export const placeEvery = 30_000;

/**
 * What `work_changed` refreshes: everything at once for a mark or a place
 * offered or gone. For a place moving on (only `progress`, every few
 * seconds while something plays), the work and Home at once and then at
 * most every `placeEvery`, the last after the wait; the lists, a few
 * pages deep perhaps, once it has stopped moving.
 */
export function watchChanges(client: QueryClient) {
  // The works waiting out the spacing, and whether one moved meanwhile.
  const waiting = new Map<string, { moved: boolean; timer: ReturnType<typeof setTimeout> }>();
  const spaced = (work: string) => {
    void refreshPlace(client, work);
    const timer = setTimeout(() => {
      const was = waiting.get(work);
      waiting.delete(work);
      if (was?.moved) spaced(work);
      else void refreshLists(client);
    }, placeEvery);
    waiting.set(work, { moved: false, timer });
  };
  return {
    changed(work: string, fields: readonly string[] | undefined) {
      const waits = waiting.get(work);
      if (fields && fields.length > 0 && fields.every((field) => field === "progress")) {
        if (waits) waits.moved = true;
        else spaced(work);
        return;
      }
      void refreshWatchState(client, work);
      if (waits) waits.moved = false;
    },
    stop() {
      for (const { timer } of waiting.values()) clearTimeout(timer);
      waiting.clear();
    },
  };
}

/** The work as a mark left it: watched or not, and its place, resumed or held. */
function withMark(work: WorkDetail, state: WatchedState): WorkDetail {
  // Its places weren't read back: what's shown stays until it's asked again.
  if (state.partial) return { ...work, watched: state.watched };
  const { resume: _resume, held: _held, ...rest } = work;
  return {
    ...rest,
    watched: state.watched,
    ...(state.resume ? { resume: state.resume } : {}),
    ...(state.held ? { held: state.held } : {}),
  };
}

/** A mark answered: the work as it left it, at once, then its place and the lists asked again. */
export function noteMark(client: QueryClient, work: string, state: WatchedState) {
  client.setQueryData<WorkDetail>(["work", work], (was) => was && withMark(was, state));
  void refreshWatchState(client, work);
}
