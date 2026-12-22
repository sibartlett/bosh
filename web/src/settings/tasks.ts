// Shared by the bell and the corresponding Settings pages.
import { api, call } from "../api";
import { pagedQuery } from "../queries";

export const connectionsQuery = {
  queryKey: ["settings", "connections"],
  queryFn: () => call(api.GET("/api/v1/connections")),
};
export const problemsQuery = pagedQuery(["settings", "problems"], (from) =>
  call(api.GET("/api/v1/libraries/problems", { params: { query: from ? { after: from } : {} } })),
);
