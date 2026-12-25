// Shared by the bell and the corresponding Settings pages.
import { api, BACKGROUND, call } from "../api";
import { pagedQuery } from "../queries";

/** The services requests go to, by their integrations' ids: their connections are in Automation. */
export type Service = "radarr" | "sonarr";
export function isService(id: string | undefined): id is Service {
  return id === "radarr" || id === "sonarr";
}

/** Why a connection is offline while Radarr or Sonarr answers that it's busy or failing. */
export const FAILING = "fulfiller.failing";

export const connectionsQuery = {
  queryKey: ["settings", "connections"],
  queryFn: () => call(api.GET("/api/v1/connections")),
};
/**
 * The same, as an open page asks again by itself for the notice about DNS:
 * never opening the prompt to confirm. Under the page's key, so what
 * refreshes one refreshes both.
 */
export const connectionsPolledQuery = {
  queryKey: [...connectionsQuery.queryKey, "polled"],
  queryFn: () => call(api.GET("/api/v1/connections", { headers: { [BACKGROUND]: "1" } })),
  refetchInterval: 30_000,
};
export const problemsQuery = pagedQuery(["settings", "problems"], (from) =>
  call(api.GET("/api/v1/libraries/problems", { params: { query: from ? { after: from } : {} } })),
);
