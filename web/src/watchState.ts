// The profile's marks on a work (specs/catalog.md#peoples-data): watched
// or unwatched from a work's More, and taken off Continue Watching from
// Home, each with Undo, which sends the state before it back. What shows
// a work's watched mark or place is brought up to date after each, here or
// in another tab or a Jellyfin app (the event stream's `work_changed`).
import type { QueryClient } from "@tanstack/react-query";
import { api, call } from "./api";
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

/** The lists that show a work's badge and place: libraries', search, people's pages. */
function refreshLists(client: QueryClient): Promise<unknown> {
  return Promise.all([
    client.invalidateQueries({ queryKey: ["works"] }),
    client.invalidateQueries({ queryKey: ["search"] }),
    client.invalidateQueries({ queryKey: ["person"] }),
  ]);
}

/** The work's page and Home, which show its place first. */
function refreshPlace(client: QueryClient, work: string): Promise<unknown> {
  return Promise.all([client.invalidateQueries({ queryKey: ["work", work] }), client.invalidateQueries({ queryKey: ["home"] })]);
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
