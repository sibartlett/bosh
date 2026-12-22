// Shared by the bell and the corresponding Settings pages.
import { api, BACKGROUND, call } from "../api";
import { pagedQuery } from "../queries";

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
