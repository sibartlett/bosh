// Single sign-on's data (specs/accounts.md#single-sign-on, specs/api.md):
// the ways in the sign-in page offers, the owner's provider, an account's
// links, and the trip through the provider and back. Every trip but
// signing in starts with a `POST` answered with the provider's address;
// the provider sends the browser back to the page it left, `sso` in its
// query saying how it went. What the trip was for is kept for this tab
// while it's away, so the page it comes back to knows whose answer it is.
import type { QueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { api, call } from "../api";
import { callWithReason } from "../settings/common";
import type { components } from "../schema";

export type Way = components["schemas"]["SignInWayView"];
export type Provider = components["schemas"]["ProviderSettingsView"];
export type Link = components["schemas"]["LinkInfo"];
export type Tried = components["schemas"]["TriedView"];
export type Starting = components["schemas"]["StartingView"];

/** The one kind the settings set up; Tailscale's ways are another kind's. */
export const OIDC = "oidc";

/** The providers that are on, for the sign-in page's buttons and Account → Sign-in. */
export const waysQuery = {
  queryKey: ["sso", "ways"],
  queryFn: () => call(api.GET("/api/v1/auth/sso")).then((answer) => answer.ways),
  staleTime: 60_000,
};

/** The OpenID Connect provider that's on, if one is. */
export function oidcWay(ways: Way[] | undefined): Way | undefined {
  return ways?.find((way) => way.kind === OIDC);
}

/** The provider's settings' address: `/sign-in/providers/oidc`. */
export const providerPath = { params: { path: { kind: OIDC } } };

type ProviderAnswer = components["schemas"]["MaybeProvider"];

const providerAnswerQuery = {
  queryKey: ["sso", "provider"],
  queryFn: () => call(api.GET("/api/v1/sign-in/providers/{kind}", providerPath)),
};

/** The owner's provider, as Settings → Users → Sign-in shows it; null until one is set up. */
export const providerQuery = {
  ...providerAnswerQuery,
  select: (answer: ProviderAnswer): Provider | null => answer.provider ?? null,
};

/** Who can't sign in, as the provider they're linked through isn't used now. */
export const strandedQuery = { ...providerAnswerQuery, select: (answer: ProviderAnswer) => answer.stranded };

/** The provider as last read, or changed. */
export function providerNow(client: QueryClient): Provider | null | undefined {
  return client.getQueryData<ProviderAnswer>(providerAnswerQuery.queryKey)?.provider;
}

/** A change's answer is the provider as it is now: kept at once, and the sign-in page's ways asked again. */
export function providerChanged(client: QueryClient, answer: Provider | null) {
  client.setQueryData<ProviderAnswer>(providerAnswerQuery.queryKey, (old) => ({
    stranded: old?.stranded ?? [],
    provider: answer,
  }));
  void client.invalidateQueries({ queryKey: waysQuery.queryKey });
}

/** Account → Sign-in: whether the account has a password, and its links. */
export const ownSignInQuery = {
  queryKey: ["account", "sign-in"],
  queryFn: () => call(api.GET("/api/v1/account/sign-in")),
};

/** An address without the slashes it ends with. */
export const trimSlash = (address: string) => address.trim().replace(/\/+$/, "");

/** What a trip through the provider is for, as the page it comes back to reads it. */
/**
 * `confirm_only`: confirming where the password was refused (an
 * administrator by the provider's group); `password` and `unlink`: Account →
 * Sign-in's, confirming first. The server knows each of these as `confirm`.
 */
export type Purpose =
  "sign_in" | "invitation" | "link" | "confirm" | "confirm_only" | "password" | "email" | "unlink" | "try";
const onServer = (purpose: Purpose) =>
  purpose === "confirm_only" || purpose === "password" || purpose === "unlink" ? "confirm" : purpose;

const KEY = "bosh.sso";
/** A trip lasts 10 minutes at most (the server's flow). */
const KEPT_FOR = 10 * 60_000;

function remember(purpose: Purpose, prefill?: string) {
  try {
    sessionStorage.setItem(KEY, JSON.stringify({ purpose, prefill, at: Date.now() }));
  } catch {
    // Storage refused (a private window): the page goes by the answer alone.
  }
}

function recalled(): Pick<Arrival, "purpose" | "prefill"> | undefined {
  try {
    const kept = JSON.parse(sessionStorage.getItem(KEY) ?? "null") as {
      purpose?: Purpose;
      prefill?: string;
      at?: number;
    } | null;
    sessionStorage.removeItem(KEY);
    return kept && typeof kept.at === "number" && Date.now() - kept.at < KEPT_FOR
      ? { purpose: kept.purpose, prefill: kept.prefill }
      : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Back from the provider with the browser's Back button, the page may be
 * shown again just as it was left (the back/forward cache): `reset` takes
 * the button that went off "Opening…".
 */
export function useShownAgain(reset: () => void) {
  const latest = useRef(reset);
  latest.current = reset;
  useEffect(() => {
    const shown = (event: PageTransitionEvent) => {
      if (event.persisted) latest.current();
    };
    globalThis.addEventListener("pageshow", shown);
    return () => globalThis.removeEventListener("pageshow", shown);
  }, []);
}

/** Where the browser goes: the provider. Tests stand in their own. */
export const browser = {
  go(address: string) {
    window.location.assign(address);
  },
};

/** The sign-in page's button: a link it follows, the trip remembered first. */
export function signInAddress(provider: string, again = false): string {
  const query = new URLSearchParams({ provider, return_to: "/sign-in?sso=in" });
  if (again) query.set("again", "true");
  return `/api/v1/auth/sso/start?${query}`;
}

export function rememberSignIn() {
  remember("sign_in");
}

/**
 * Goes through the provider for `purpose`, coming back to `returnTo`.
 * Refused before it leaves (another address, the provider unreachable,
 * administration to confirm first), it throws.
 */
export async function goThrough(
  provider: string,
  purpose: Purpose,
  options: { returnTo: string; invitation?: string; prefill?: string; again?: boolean },
) {
  const { returnTo } = options;
  const answer = await callWithReason(
    api.POST("/api/v1/auth/sso/start", {
      body: {
        provider,
        purpose: onServer(purpose),
        return_to: returnTo,
        invitation: options.invitation ?? null,
        again: options.again ?? false,
      },
    }),
  );
  remember(purpose, options.prefill);
  browser.go(answer.address);
}

/** How a trip through the provider went, as the page it came back to has it. */
export type Arrival = { code: string; purpose?: Purpose; prefill?: string };

let arrival: (Arrival & { page: string }) | null | undefined;

/** The answer in the address the page loaded with, once, and only on the page it came back to. */
function arrived(location: { pathname: string; search: string }): Arrival | null {
  if (arrival === undefined) {
    const code = new URLSearchParams(location.search).get("sso");
    arrival = code ? { code, ...recalled(), page: location.pathname } : null;
  }
  return arrival?.page === location.pathname ? arrival : null;
}

/** For tests: a page loaded afresh. */
export function forgetArrival() {
  arrival = undefined;
}

/**
 * The provider's answer, for the part of the page whose trip it was
 * (`mine`): taken once that part is on the page (a render React drops, as
 * when the page waits for its words, leaves it for the next), and the
 * address loses its `sso`, so a reload doesn't say it again.
 */
export function useArrival(mine: (arrival: Arrival) => boolean): Arrival | null {
  const location = useLocation();
  const navigate = useNavigate();
  const [seen] = useState(() => {
    const now = arrived(location);
    return now && mine(now) ? now : null;
  });
  useEffect(() => {
    if (!seen) return;
    if (arrival === seen) arrival = null;
    const query = new URLSearchParams(location.search);
    query.delete("sso");
    const rest = query.toString();
    navigate(`${location.pathname}${rest ? `?${rest}` : ""}`, { replace: true, state: location.state });
    // Once, for the answer seen.
  }, [seen]);
  return seen;
}
