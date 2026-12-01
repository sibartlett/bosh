// The works waiting in Needs a match (specs/scanning.md#needs-match), for
// administrators: a work titled as its files' names say is waiting only
// once the provider has been asked and found no sure match; until then
// it's on its way to being matched, as it is for everyone else.
import { useQuery } from "@tanstack/react-query";
import { api, call } from "./api";

export const needsMatchQuery = {
  queryKey: ["settings", "needs-match"],
  queryFn: () => call(api.GET("/api/v1/libraries/needs-match")),
};

/**
 * Whether a work waits in Needs a match, as far as the list says: it
 * lists the newest 100, so one waiting beyond them reads as on its way,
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
 * The close calls (specs/scanning.md#needs-a-match): works matched
 * without a clear lead, listed under Needs a match for an administrator to
 * check. They aren't waiting: they play as matched, and the tab's count
 * leaves them out.
 */
export const closeCallsQuery = {
  queryKey: ["settings", "close-calls"],
  queryFn: () => call(api.GET("/api/v1/libraries/close-calls")),
};
