// The profile's My List and its own ratings (specs/catalog.md#peoples-data):
// put in and taken out from a work's page, rated there with five stars
// (1 to 10, a half star a point), listed on My List's page and Home. What
// shows them is brought up to date after each, here or in another tab or
// a Jellyfin app (the event stream's `work_changed`, with `my_list` or
// `rating` among its fields).
import type { QueryClient } from "@tanstack/react-query";
import { api, call, type WorkDetail } from "../api";
import { count } from "../format";
import { t } from "../i18n";
import type { components } from "../schema";

export type ListState = components["schemas"]["ListState"];
export type RatingState = components["schemas"]["RatingState"];

/** How many works a page of My List asks for. */
export const PAGE = 60;

export const myListKey = ["my-list"] as const;

export function myListPage(after: string) {
  return call(api.GET("/api/v1/my-list", { params: { query: { limit: PAGE, ...(after ? { after } : {}) } } }));
}

export function setListed(work: string, listed: boolean): Promise<ListState> {
  return call(api.PUT("/api/v1/works/{id}/my-list", { params: { path: { id: work } }, body: { listed } }));
}

export function setRating(work: string, rating: number | null): Promise<RatingState> {
  return call(api.PUT("/api/v1/works/{id}/rating", { params: { path: { id: work } }, body: { rating } }));
}

/** The work's page, with what a change left it as, until it's asked for again. */
export function patchWork(
  client: QueryClient,
  work: string,
  patch: Partial<Pick<WorkDetail, "in_my_list" | "rating">>,
) {
  client.setQueryData<WorkDetail>(["work", work], (was) => was && { ...was, ...patch });
}

/**
 * What shows a work's place in My List: the list, Home, its page, and the
 * lists whose cards' menus offer to add or remove it (pages kept a while,
 * specs/web.md#caching, would otherwise offer the old choice).
 */
export function refreshList(client: QueryClient, work: string): Promise<unknown> {
  return Promise.all([
    client.invalidateQueries({ queryKey: myListKey }),
    client.invalidateQueries({ queryKey: ["home"] }),
    client.invalidateQueries({ queryKey: ["work", work] }),
    client.invalidateQueries({ queryKey: ["library-home"] }),
    // A library's grid, perhaps many pages deep: asked for again when it's next shown, not now.
    client.invalidateQueries({ queryKey: ["works"], refetchType: "none" }),
    client.invalidateQueries({ queryKey: ["collection-works"] }),
    client.invalidateQueries({ queryKey: ["playlists"] }),
    client.invalidateQueries({ queryKey: ["search"] }),
  ]);
}

/**
 * What shows a work's rating: its page. Cards carry it too, but none shows
 * it yet, so lists aren't asked for again.
 */
export function refreshRating(client: QueryClient, work: string): Promise<unknown> {
  return client.invalidateQueries({ queryKey: ["work", work] });
}

/** The rating in words: "4 and a half stars", "Half a star", "Not rated". */
export function starWords(rating: number): string {
  if (!rating) return t("myList:rating.notRated");
  const whole = Math.floor(rating / 2);
  if (!whole) return t("myList:rating.half");
  return rating % 2
    ? t("myList:rating.andHalf", { count: whole, shown: count(whole) })
    : t("myList:rating.whole", { count: whole, shown: count(whole) });
}

/** The rating as the button shows it: "4½", "5", "½". */
export function starShort(rating: number): string {
  const whole = Math.floor(rating / 2);
  const shown = whole ? count(whole) : "";
  return rating % 2 ? t("myList:rating.short", { whole: shown }) : shown;
}
