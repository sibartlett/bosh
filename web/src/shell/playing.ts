// How many sessions are playing, for Activity's sidebar entry.
import { fetchApi } from "../api";
import type { components } from "../schema";

/**
 * Asked without Confirm it's you (straight through `fetch`, not `api`), so
 * the sidebar never asks for the password; unconfirmed, there's no count.
 */
export const playingQuery = {
  queryKey: ["activity", "sessions", "count"],
  queryFn: async (): Promise<number | null> => {
    const request = new Request(new URL("/api/v1/activity/sessions/count", globalThis.location.origin), {
      headers: { "X-Requested-With": "web" },
      credentials: "same-origin",
    });
    const response = await fetchApi(request);
    // Refused until administration is confirmed: no count, and no asking every minute.
    if (response.status === 401 || response.status === 403) return null;
    if (!response.ok) return 0;
    const body = (await response.json()) as Partial<components["schemas"]["ActivitySessionsCount"]>;
    return body.count ?? 0;
  },
  staleTime: 30_000,
  refetchInterval: (query: { state: { data: number | null | undefined } }) =>
    // Refused: asked again now and then, for when administration is confirmed.
    query.state.data === null ? 300_000 : 60_000,
} as const;
