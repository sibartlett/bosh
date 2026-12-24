// What Settings → Network → Address asks the server (specs/remote.md#one-address),
// and where its checks stand.
import type { QueryClient } from "@tanstack/react-query";
import { api, call } from "../../api";
import type { components } from "../../schema";

export type AddressView = components["schemas"]["AddressView"];
export type Way = components["schemas"]["Way"];
export type AwayCheck = components["schemas"]["AwayCheckView"];
export type HomeCheck = components["schemas"]["HomeReport"];
export type SuggestedProxy = components["schemas"]["SuggestedProxy"];

export const addressQuery = {
  queryKey: ["settings", "network", "address"],
  queryFn: () => call(api.GET("/api/v1/network/address")),
};

/** Keeps what a change or a check answered. A read begun before it would put the last one back. */
export function keepAddress(client: QueryClient, view: AddressView) {
  void client.cancelQueries({ queryKey: addressQuery.queryKey });
  client.setQueryData(addressQuery.queryKey, view);
}

/** The ways, in the order they're offered. The away relay isn't, until it's built. */
export const WAYS: Way[] = ["home", "home_https", "tailscale", "funnel", "proxy"];

/** Whether a way puts the sign-in on the internet. */
export const onInternet = (way: Way) => way === "funnel" || way === "proxy";
/** Whether a way plays away from home, so the check from away applies. */
export const playsAway = (way: Way) => way === "tailscale" || way === "funnel" || way === "proxy";
/** How many a way reaches: at home only, devices with Tailscale, everyone. */
export const reach = (way: Way) => ({ home: 0, home_https: 0, tailscale: 1, funnel: 2, proxy: 2 })[way];

/** The website's guide for each way. */
export const GUIDES: Record<Exclude<Way, "home">, string> = {
  home_https: "managing-your-server/away-from-home/#https-at-home-only",
  tailscale: "managing-your-server/away-from-home/#tailscale",
  funnel: "managing-your-server/away-from-home/#tailscale-funnel",
  proxy: "managing-your-server/away-from-home/#your-own-domain",
};
export const guideUrl = (anchor: string) => `https://bosh.media/docs/${anchor}`;

/** Where each check stands, as Network's summary and the page's pills say it. */
export type Standing = "passed" | "pending" | "failed";

/** Whether a result says only that Bosh can't tell where the phone was: neither passed nor failed. */
export const cantTell = (check: AwayCheck) =>
  check.in_doubt || check.outcome === "untrusted_proxy" || check.outcome === "proxy_silent";

/** The check open whose code shows: not one whose phone came through a proxy that hid it, which its result says. */
export const showing = (view: AddressView) => (view.open?.phase === "through_proxy" ? null : (view.open ?? null));

/** The proxy the check from away asks about: none over a pass that stands, or a failure and its fixes. */
export function awayAsks(view: AddressView): SuggestedProxy | null {
  if (!playsAway(view.way) || showing(view)) return null;
  const open = !view.away || view.away.in_doubt || view.away.outcome === "untrusted_proxy";
  return (open && view.untrusted) || null;
}

export function awayStanding(view: AddressView): Standing {
  if (!playsAway(view.way)) return "passed";
  const check = view.away;
  if (view.open || !check || check.outcome === "elsewhere" || cantTell(check)) return "pending";
  return check.outcome === "passed" || check.outcome === "slow" ? "passed" : "failed";
}

export function homeStanding(view: AddressView): Standing {
  const outcome = view.home?.outcome;
  if (!outcome) return "pending";
  // Devices at home that came the long way this week fail it, though this browser came directly.
  if (view.home?.long_way?.length) return "failed";
  if (outcome === "proxy_silent") return "pending";
  return outcome === "passed" || outcome === "tailscale" ? "passed" : "failed";
}

/** Both checks together: checked, a check failed, or not checked. */
export function checksStanding(view: AddressView): Standing {
  const both = [awayStanding(view), homeStanding(view)];
  if (both.includes("failed")) return "failed";
  return both.every((s) => s === "passed") ? "passed" : "pending";
}
