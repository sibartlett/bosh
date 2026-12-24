// Who's signed in, and signing in: what sign-in, setup and the pages
// behind them share.
import { useMutation, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, call, Failure, type Me } from "../api";
import { profileTakenUp, takeUp, takingUp } from "../askedAs";
import { carryOutFirst } from "../downloads/gone";
import { settleWatching } from "../live/watch";
import { deviceId } from "../profile";
import { closeLive, closePlayer, lastPosition } from "../player/store";
import { forgetCastStops } from "../live/cast";
import { showProfileLook } from "../shell/look";

export const setupQuery = {
  queryKey: ["setup"],
  queryFn: () => call(api.GET("/api/v1/auth/setup")),
};

export const meQuery = {
  queryKey: ["me"],
  queryFn: ({ client }: { client: QueryClient }) => askWho(client),
  retry: false,
};

/**
 * Who's signed in now, taken up before anything shows them: the first a
 * page hears of, or, switched to in another tab, as a switch here would
 * be. An answer from before a switch made here meanwhile isn't who it is
 * now, so it's asked again.
 */
export async function askWho(client: QueryClient): Promise<Me> {
  for (;;) {
    const round = takingUp();
    const me = await call(api.GET("/api/v1/me"));
    const taken = profileTakenUp();
    if (round !== takingUp() && taken !== me.profile.id) continue;
    if (taken === null) takeUp(me.profile.id);
    else if (taken !== me.profile.id) nowWatching(client, me);
    return me;
  }
}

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
      takeUp(me.profile.id);
      client.setQueryData(setupQuery.queryKey, { needed: false });
      client.setQueryData(meQuery.queryKey, me);
      return done(me);
    },
  });
}

/** Reasons a session ended without its person, said even to a page load that never saw it in use. */
const endedForEveryone = new Set(["server_restored", "two_step_required"]);

/**
 * What the sign-in page is told on the way there: why a session that was
 * in use ended (the server's `details.reason`, if it gives one); nothing
 * when there was no session to end.
 */
export function endedState(me: { data?: unknown; error: unknown }): SignedOutState | undefined {
  const reason = me.error instanceof Failure ? me.error.reason : undefined;
  // A restore, or two-step sign-in coming to be required, ended a session this browser had,
  // though this page load never saw it in use.
  if (typeof reason === "string" && endedForEveryone.has(reason)) return { signedOut: reason };
  if (!me.data) return undefined;
  return { signedOut: reason || true };
}

/** The account's profiles, for "Who's watching?" and the user menu: each with whether switching to it asks for its PIN. */
export const picksQuery = {
  queryKey: ["account", "picks"],
  queryFn: () => call(api.GET("/api/v1/account/profiles")),
};

export type Pick = Awaited<ReturnType<typeof picksQuery.queryFn>>[number];

/** What stays known across a switch of profile: who's signed in, and the server. */
const kept = new Set(["me", "setup", "server"]);

/** Where this browser keeps which profile was last used here, past signing out. */
const LAST_USED = "bosh-last-profile";

/** The profile last chosen on this browser, for "Who's watching?" to mark. */
export function lastUsedHere(): string | null {
  try {
    return localStorage.getItem(LAST_USED);
  } catch {
    return null;
  }
}

/** Remembers `profile` as the one last chosen on this browser. */
export function usedHere(profile: string) {
  try {
    localStorage.setItem(LAST_USED, profile);
  } catch {
    // Not kept: nothing is marked next time.
  }
}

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
    onMutate: takingUp,
    mutationFn: async ({ profile, pin }: { profile: string; pin?: string }) => {
      // The server stops this device's channel once switched, as the
      // profile that watched it; refused (a wrong PIN), it plays on.
      // What was removed on Downloads goes first, as the one who removed it.
      await Promise.all([settleWatching(), carryOutFirst(client)]);
      return call(
        api.POST("/api/v1/auth/switch", {
          body: { profile, pin: pin || null, playback: lastPosition(), device: deviceId() },
        }),
      );
    },
    onSuccess: (me, _, round) => {
      usedHere(me.profile.id);
      // Taken up already where another request was refused before this was answered.
      if (round === takingUp() || profileTakenUp() !== me.profile.id) nowWatching(client, me);
      done?.(me);
    },
  });
}

/**
 * Someone else is watching now: another profile, or another account. What
 * plays stops, and everything asked as the one before is forgotten, so
 * nothing it saw shows to the one now.
 */
export function nowWatching(client: QueryClient, me: Me) {
  takeUp(me.profile.id);
  closePlayer();
  closeLive();
  forgetCastStops();
  // Drawn in the new profile's look at once, before anything of it shows.
  if (me.profile.appearance) showProfileLook(me.profile.id, me.profile.appearance);
  client.setQueryData(meQuery.queryKey, me);
  // Answers on their way for the one before are dropped rather than shown, or kept, as the new one's.
  const before = (query: { queryKey: readonly unknown[] }) => !kept.has(String(query.queryKey[0]));
  void client.cancelQueries({ predicate: before });
  void client.resetQueries({ predicate: before });
}
