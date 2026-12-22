import type { QueryClient } from "@tanstack/react-query";
import type { components } from "../schema";
import { api, BACKGROUND, call } from "../api";

export const proxiesQuery = {
  queryKey: ["settings", "network", "proxies"],
  queryFn: () => call(api.GET("/api/v1/network/proxies")),
};

/**
 * The same, as the top bar asks again by itself, every minute: never
 * opening the prompt to confirm. Kept apart from the page's, whose own read
 * does ask and mustn't be answered with this one's refusal; under its key,
 * so what refreshes one refreshes both.
 */
export const proxiesInBarQuery = {
  queryKey: [...proxiesQuery.queryKey, "bar"],
  queryFn: () => call(api.GET("/api/v1/network/proxies", { headers: { [BACKGROUND]: "1" } })),
  refetchInterval: 60_000,
};

/** Trusting or removing a proxy can change this browser's home network flag. */
export function proxiesChanged(client: QueryClient, answer: components["schemas"]["TrustedProxies"]) {
  void client.cancelQueries({ queryKey: proxiesQuery.queryKey });
  client.setQueryData(proxiesQuery.queryKey, answer);
  client.setQueryData(proxiesInBarQuery.queryKey, answer);
  void client.invalidateQueries({ queryKey: ["me"] });
}
