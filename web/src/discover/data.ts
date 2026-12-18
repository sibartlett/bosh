// Discover's rows and whether it's in the navigation
// (specs/catalog.md#discover): both the server's, for the signed-in
// profile. Asked again as the libraries, the profile's watching and where
// requests can go change (shell/events.tsx).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, call } from "../api";
import type { components } from "../schema";

export type DiscoverRow = components["schemas"]["DiscoverRowView"];
export type DiscoverCard = components["schemas"]["DiscoverCard"];

/** Every Discover query's key starts with this. */
export const DISCOVER = "discover";

export const discoverQuery = {
  queryKey: [DISCOVER, "page"],
  queryFn: () => call(api.GET("/api/v1/discover")),
  // Coming back to the window doesn't compose it again at once.
  staleTime: 60_000,
};

export const discoverShownQuery = {
  queryKey: [DISCOVER, "shown"],
  queryFn: () => call(api.GET("/api/v1/discover/shown")),
  // The day's lists change once a day; Access and arrivals ask again through events.
  staleTime: 5 * 60_000,
};

/** Whether Discover is in the navigation: it has enough to show. */
export function useDiscoverShown(): boolean {
  return !!useQuery(discoverShownQuery).data?.shown;
}

/** Keeps whether Discover is in the navigation in step with the page just fetched. */
export function useShownFromPage(rows: DiscoverRow[] | undefined) {
  const client = useQueryClient();
  const shown = rows ? rows.length > 0 : undefined;
  useEffect(() => {
    if (shown !== undefined) client.setQueryData(discoverShownQuery.queryKey, { shown });
  }, [client, shown]);
}
