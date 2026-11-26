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

/**
 * Everything that shows `work`'s watched mark or place, asked for again;
 * done once they're back. A change to its place alone (`fields` of only
 * `progress`) touches the work and Home, which show it, not the lists.
 */
export function refreshWatchState(client: QueryClient, work: string, fields?: readonly string[]): Promise<unknown> {
  const asked = [client.invalidateQueries({ queryKey: ["work", work] }), client.invalidateQueries({ queryKey: ["home"] })];
  if (!fields || fields.some((field) => field !== "progress")) {
    // Libraries' lists, search and people's pages show the watched badge.
    asked.push(client.invalidateQueries({ queryKey: ["works"] }));
    asked.push(client.invalidateQueries({ queryKey: ["search"] }));
    asked.push(client.invalidateQueries({ queryKey: ["person"] }));
  }
  return Promise.all(asked);
}
