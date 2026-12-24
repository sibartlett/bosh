// The works waiting in Needs a match (specs/scanning.md#needs-match), for
// administrators: a work titled as its files' names say is waiting only
// once the provider has been asked and found no sure match; until then
// it's on its way to being matched, as it is for everyone else.
import { useQuery } from "@tanstack/react-query";
import { api, call } from "./api";

/** Every Needs a match query starts with this key: what changes the list asks them all again. */
export const needsMatchKey = ["settings", "needs-match"] as const;

/** The most a page of a list holds (specs/api.md#listings). */
const pageMost = 200;

/**
 * The newest works waiting, one page of the most a page holds: what a
 * work's page reads to tell whether it waits. Settings' list pages in
 * apart from it.
 */
export const needsMatchQuery = {
  queryKey: [...needsMatchKey, "newest"],
  queryFn: () => call(api.GET("/api/v1/libraries/needs-match", { params: { query: { limit: pageMost } } })),
};

/**
 * Whether a work waits in Needs a match, as far as the list says: it
 * reads the newest 200, so one waiting beyond them reads as on its way,
 * as every work does when the list can't be had. Undefined while it's
 * asked for, so nothing is said that changes once it comes; never, for
 * anyone but an administrator.
 */
export function useWaiting(admin: boolean): (work: string) => boolean | undefined {
  const waiting = useQuery({ ...needsMatchQuery, enabled: admin });
  const items = waiting.data?.items;
  // Failing (and asked again), or paused offline: it isn't waited for.
  if (admin && waiting.isPending && waiting.failureCount === 0 && waiting.fetchStatus === "fetching")
    return () => undefined;
  return (work) => !!items?.some((item) => item.id === work);
}

/**
 * Whether a work may wait there, for an administrator's Choose the match:
 * it's in the list, or the list can't say (it goes on past what's read, or
 * can't be had).
 */
export function useMayWait(): (work: string) => boolean {
  const { data } = useQuery(needsMatchQuery);
  const waiting = useWaiting(true);
  return (work) => {
    const known = waiting(work);
    return known === true || (known === false && (!data || !!data.next));
  };
}
