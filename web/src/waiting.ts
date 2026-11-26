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
 * lists the newest 100, so one waiting beyond them reads as on its way.
 * Never, for anyone but an administrator.
 */
export function useWaiting(admin: boolean): (work: string) => boolean {
  const waiting = useQuery({ ...needsMatchQuery, enabled: admin });
  const items = waiting.data?.items;
  return (work) => !!items?.some((item) => item.id === work);
}
