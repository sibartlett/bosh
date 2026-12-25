// The profile's My List and its own ratings (specs/catalog.md#peoples-data):
// put in and taken out from a work's page, rated there with five stars
// (1 to 10, a half star a point), listed on My List's page and Home. What
// shows them is brought up to date after each, here or in another tab or
// a Jellyfin app (the event stream's `work_changed`, with `my_list` or
// `rating` among its fields).
import type { QueryClient } from "@tanstack/react-query";
import { api, call, workQuery, type WorkDetail } from "../api";
import { count } from "../format";
import { t } from "../i18n";
import { episodeAlerts } from "../notices";
import { putRight } from "../queries";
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

interface Cards {
  items?: { id: string; in_my_list?: boolean }[];
}

/** A page of a library's grid, with `work` put in or taken out of My List where it shows. */
function pageListed<Page extends Cards>(page: Page, work: string, listed: boolean): Page {
  if (!page.items?.some((item) => item.id === work)) return page;
  return { ...page, items: page.items.map((item) => (item.id === work ? { ...item, in_my_list: listed } : item)) };
}

/** What a library's grid asked for (`["works", …]`), its pages or its first alone, as {@link pageListed}. */
function withListed(data: unknown, work: string, listed: boolean): unknown {
  const was = data as (Cards & { pages?: Cards[] }) | undefined;
  if (!was?.pages) return was && pageListed(was, work, listed);
  const pages = was.pages.map((page) => pageListed(page, work, listed));
  return pages.some((page, i) => page !== was.pages![i]) ? { ...was, pages } : was;
}

/**
 * What shows a work's place in My List: the list, Home, its page, and the
 * lists whose cards' menus offer to add or remove it, Discover's too (pages kept a while,
 * specs/web.md#caching, would otherwise offer the old choice). A library's
 * grid, perhaps many pages deep, isn't asked for again: the work is put
 * right in it, by `listed` where it's known (a change made here), else by
 * its page asked for afresh (one from another tab or app), in an answer on
 * its way too, and the grid is asked for when next shown.
 */
export async function refreshList(client: QueryClient, work: string, listed?: boolean): Promise<unknown> {
  const grids = { queryKey: ["works"] };
  // One on its way may show it.
  const inGrid = () =>
    client.isFetching(grids) > 0 ||
    client.getQueriesData(grids).some(([, data]) => withListed(data, work, true) !== data);
  // Apart from the page's own read, and any for a change before this one: they may be from before it.
  const asked = () => {
    const queryKey = ["listed", work];
    // One for an earlier change fails, and no older answer is left for it to give.
    client.removeQueries({ queryKey });
    return client
      .fetchQuery({ ...workQuery(work), queryKey, staleTime: 0 })
      .then((detail) => detail.in_my_list)
      .catch(() => undefined);
  };
  const now = listed ?? (inGrid() ? await asked() : undefined);
  if (now !== undefined) putRight(client, grids.queryKey, (data) => withListed(data, work, now));
  return Promise.all([
    client.invalidateQueries({ queryKey: myListKey }),
    client.invalidateQueries({ queryKey: ["home"] }),
    client.invalidateQueries({ queryKey: ["work", work] }),
    client.invalidateQueries({ queryKey: ["library-home"] }),
    client.invalidateQueries({ ...grids, refetchType: "none" }),
    client.invalidateQueries({ queryKey: ["collection-works"] }),
    client.invalidateQueries({ queryKey: ["playlists"] }),
    client.invalidateQueries({ queryKey: ["search"] }),
    client.invalidateQueries({ queryKey: ["related"] }),
  ]);
}

/**
 * What a change to My List did to following a show, in words: adding one
 * follows it, and taking it out ends a follow that came from the list
 * alone. Nothing where the follow stayed as it was, or can't be read. Asked
 * after `refreshList`, whose read of the work it shares.
 */
export async function followedByList(client: QueryClient, work: string, was: boolean): Promise<string | undefined> {
  try {
    const { following } = await client.fetchQuery({ ...workQuery(work), staleTime: 0 });
    if (following == null || following === was) return undefined;
    return following ? t(`shell:nt.listed.${await episodeAlerts(client)}`) : t("shell:nt.unlisted");
  } catch {
    return undefined;
  }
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
