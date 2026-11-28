// Who's signed in, and signing in: what sign-in, setup and the pages
// behind them share.
import { useMutation, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, call, Failure, type Me } from "../api";
import { stopWatching } from "../live/watch";
import { closeLive, closePlayer, lastPosition } from "../player/store";
import { forgetCastStops } from "../live/cast";
import { showProfileLook } from "../shell/look";

export const setupQuery = {
  queryKey: ["setup"],
  queryFn: () => call(api.GET("/api/v1/auth/setup")),
};

export const meQuery = {
  queryKey: ["me"],
  queryFn: () => call(api.GET("/api/v1/me")),
  retry: false,
};

/** What the server is (public): its name, once setup or Settings names it. */
export const serverQuery = {
  queryKey: ["server"],
  queryFn: () => call(api.GET("/api/v1/server")),
};

/** Whether `error` says the session is over (or there's none). */
export function signedOut(error: unknown): boolean {
  return error instanceof Failure && error.status === 401;
}

/** What the sign-in page is told when a session ended while it was in use. */
export type SignedOutState = { signedOut: string | true };

/**
 * Sends a form's fields; once signed in, keeps who it is, then `done`,
 * which may take a while (it's still signing in until it's done).
 */
export function useSignIn<T>(send: (fields: T) => Promise<Me>, done: (me: Me) => void | Promise<unknown>) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: send,
    onSuccess: (me) => {
      client.setQueryData(setupQuery.queryKey, { needed: false });
      client.setQueryData(meQuery.queryKey, me);
      return done(me);
    },
  });
}

/**
 * What the sign-in page is told on the way there: why a session that was
 * in use ended (the server's `details.reason`, if it gives one); nothing
 * when there was no session to end.
 */
export function endedState(me: { data?: unknown; error: unknown }): SignedOutState | undefined {
  if (!me.data) return undefined;
  return { signedOut: (me.error instanceof Failure && me.error.reason) || true };
}

/** The account's profiles, for "Who's watching?" and the user menu: each with whether switching to it asks for its PIN. */
export const picksQuery = {
  queryKey: ["account", "picks"],
  queryFn: () => call(api.GET("/api/v1/account/profiles")),
};

export type Pick = Awaited<ReturnType<typeof picksQuery.queryFn>>[number];

/** What stays known across a switch of profile: who's signed in, and the server. */
const kept = new Set(["me", "setup", "server"]);

/**
 * Switches this session to another profile of the account, with its PIN
 * where it asks for one (accounts.md#switching-profile). What the player
 * plays stops, its place kept for the profile that watched; everything
 * asked as the old profile is forgotten, so nothing it saw shows as the
 * new one.
 */
export function useSwitchProfile(done?: (me: Me) => void) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async ({ profile, pin }: { profile: string; pin?: string }) => {
      // A channel stops as the profile watching it: after, it isn't theirs to stop.
      await stopWatching();
      return call(api.POST("/api/v1/auth/switch", { body: { profile, pin: pin || null, playback: lastPosition() } }));
    },
    onSuccess: (me) => {
      nowWatching(client, me);
      done?.(me);
    },
    // Refused (a wrong PIN, say): the channel stopped all the same, so its player goes too.
    onError: () => closeLive(),
  });
}

/**
 * Someone else is watching now: another profile, or another account. What
 * plays stops, and everything asked as the one before is forgotten, so
 * nothing it saw shows to the one now.
 */
export function nowWatching(client: QueryClient, me: Me) {
  closePlayer();
  closeLive();
  forgetCastStops();
  // Drawn in the new profile's look at once, before anything of it shows.
  if (me.profile.appearance) showProfileLook(me.profile.id, me.profile.appearance);
  client.setQueryData(meQuery.queryKey, me);
  void client.resetQueries({ predicate: (query) => !kept.has(String(query.queryKey[0])) });
}
