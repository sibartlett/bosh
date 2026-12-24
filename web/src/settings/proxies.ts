import { useQuery, type QueryClient } from "@tanstack/react-query";
import type { components } from "../schema";
import { api, BACKGROUND, call } from "../api";
import { addressQuery } from "./address/data";
import { t as translate } from "../i18n";
import { useFollowed } from "./followed";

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

/** The proxies, for the page: its own read, then what the top bar's finds each minute (the owner's). */
export function useProxies() {
  useFollowed(proxiesQuery, proxiesInBarQuery);
  return useQuery(proxiesQuery);
}

/** Where an address is, inside a sentence: "on this network". */
export const placeIn = (place: components["schemas"]["ProxyPlace"]) =>
  translate(`settings:network.proxies.placeIn.${place}`);

/** Trusts the one proxy at `address`, as the checks of Bosh's address ask: never one on the internet. */
export async function trustProxy(client: QueryClient, address: string) {
  proxiesChanged(client, await call(api.POST("/api/v1/network/proxies", { body: { add: address, internet: false } })));
}

/** Trusting or removing a proxy can change this browser's home network flag, and what the checks of Bosh's address say. */
export function proxiesChanged(client: QueryClient, answer: components["schemas"]["TrustedProxies"]) {
  void client.cancelQueries({ queryKey: proxiesQuery.queryKey });
  client.setQueryData(proxiesQuery.queryKey, answer);
  client.setQueryData(proxiesInBarQuery.queryKey, answer);
  void client.invalidateQueries({ queryKey: ["me"] });
  void client.invalidateQueries({ queryKey: addressQuery.queryKey });
}
