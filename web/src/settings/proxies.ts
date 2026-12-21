import type { QueryClient } from "@tanstack/react-query";
import type { components } from "../schema";
import { api, call } from "../api";

export const proxiesQuery = {
  queryKey: ["settings", "network", "proxies"],
  queryFn: () => call(api.GET("/api/v1/network/proxies")),
};

/** Trusting or removing a proxy can change this browser's home network flag. */
export function proxiesChanged(client: QueryClient, answer: components["schemas"]["TrustedProxies"]) {
  void client.cancelQueries({ queryKey: proxiesQuery.queryKey });
  client.setQueryData(proxiesQuery.queryKey, answer);
  void client.invalidateQueries({ queryKey: ["me"] });
}
