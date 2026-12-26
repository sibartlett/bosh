// Who's signed in, and signing in: what sign-in, setup and the pages
// behind them share.
import { useMutation, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { landing } from "../account/quickConnectLink";
import { answerLost, api, call, Failure, mayBeDone, type Me, noAnswer, wasUnsent } from "../api";
import {
  goingHere,
  movedOnFrom,
  noteDropped,
  overtakeSaves,
  PROFILE,
  profileTakenUp,
  settleSaves,
  stopWaiting,
  switchedInAnotherTab,
  SWITCHED,
  takenUpElsewhere,
  takeUp,
  takingUp,
} from "../askedAs";
import { endAsking } from "../confirm/confirmation";
import { anothersHere, showNoOthers, signedInHere } from "../downloads/collector";
import { forgetGone, goneOf } from "../downloads/gone";
import { forgetRefusal } from "../downloads/push";
import { t } from "../i18n";
import { settleWatching } from "../live/watch";
import { deviceId } from "../profile";
import { readPressed } from "../queries";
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

/** The switches made here whose answers were lost, each by what's called once it's known whether it was made. */
const unanswered = new Set<() => void>();

/** Whether a switch made here may have been made though its answer was lost: who's watching isn't known until the server says. */
export const isUnanswered = () => unanswered.size > 0;

/** What became of `switches` is known: a profile of theirs found later is another tab's switch. */
function known(switches: Iterable<() => void>) {
  for (const gone of [...switches]) {
    unanswered.delete(gone);
    gone();
  }
}

/**
 * Who's signed in now, taken up before anything shows them: the first a
 * page hears of, or, switched to in another tab, as a switch here would
 * be. An answer from before a switch made here meanwhile isn't who it is
 * now, so it's asked again.
 */
export async function askWho(client: QueryClient): Promise<Me> {
  for (;;) {
    const round = takingUp();
    const maybe = [...unanswered];
    const asked = () => call(api.GET("/api/v1/me"));
    let me = await asked();
    // Another account than was here: asked once more, as an answer that was on its way since
    // before another tab's sign-in would undo it.
    if (anothersHere(me)) me = await asked();
    const taken = profileTakenUp();
    if (round !== takingUp() && taken !== me.profile.id) continue;
    signedInHere(me);
    if (taken === null) takeUp(me.profile.id);
    else if (taken !== me.profile.id) nowWatching(client, me, switchedInAnotherTab(me.profile.id));
    known(maybe);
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

/** Sign-ins left before they were answered, and what comes of them. */
let leaving: Promise<unknown> = Promise.resolve();
const left = new WeakSet<Promise<unknown>>();
export const wasLeft = (answer: Promise<unknown>) => left.has(answer);

/**
 * A sign-in left before its `answer`: once it comes, the session it made
 * is signed out, tried once more if that fails. The next sign-in here
 * waits for that, as the browser holds one session at a time.
 */
export function leaveSignIn(answer: Promise<unknown>) {
  left.add(answer);
  const signOut = () => call(api.POST("/api/v1/auth/sign-out"));
  const over = answer
    .then(
      () => true,
      (error) => mayBeDone(error),
    )
    .then((made) => (made ? signOut().catch(signOut) : undefined))
    .catch(() => undefined);
  leaving = Promise.all([leaving, over]);
}

/**
 * Sends a form's fields; once signed in, keeps who it is, then `done`,
 * which may take a while (it's still signing in until it's done). One left
 * before waits its turn out first (`leaveSignIn`).
 */
export function useSignIn<T>(send: (fields: T) => Promise<Me>, done: (me: Me) => void | Promise<unknown>) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (fields: T) => {
      await leaving;
      return send(fields);
    },
    onSuccess: (me) => {
      // First, so a profile this page had in use before isn't taken as chosen again.
      takeUp(me.profile.id);
      signedInHere(me);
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

/**
 * Whether "Who's watching?" comes first for someone who's in: the account has
 * more than one profile. Fails with no answer, for the press that waits for
 * it to say.
 */
export async function hasChoice(client: QueryClient): Promise<boolean> {
  const picks = await readPressed(client, { ...picksQuery, staleTime: 0 }).catch((error: unknown) => {
    if (noAnswer(error)) throw error;
    return [];
  });
  return picks.length > 1;
}

/** Who's signed in now, for a press that waits for it. */
const whoNow = (client: QueryClient) =>
  readPressed(client, { ...meQuery, staleTime: 0 }).catch((error: unknown) => {
    // Signed out meanwhile: the pages hear of it by their own read.
    if (signedOut(error)) void client.invalidateQueries({ queryKey: meQuery.queryKey });
    throw error;
  });

/**
 * The way in, for a press that changed what let nobody in yet (the password
 * to choose, two-step sign-in to set up): where to, and who's signed in read
 * again, which would otherwise ask for it still. Fails where either has no
 * answer, for the press to say.
 */
export async function goIn(client: QueryClient): Promise<string> {
  // One on its way may be from before what was changed.
  await client.cancelQueries({ queryKey: meQuery.queryKey });
  const [choose] = await Promise.all([hasChoice(client), whoNow(client)]);
  return choose ? "/profiles" : landing();
}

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
 * new one. What the page is saving is saved first; the switch isn't made
 * if that fails, and says why. A change of several requests that takes too
 * long is left behind, and that's said.
 *
 * To the profile the page has already, after one whose answer was lost, the
 * server is asked who's signed in first: that one goes on as it was, and is
 * switched back to only if the other was made.
 */
export function useSwitchProfile(done?: (me: Me) => void) {
  const client = useQueryClient();
  return useMutation({
    onMutate: takingUp,
    mutationFn: async ({ profile, pin }: { profile: string; pin?: string }) => {
      if (isUnanswered() && profile === profileTakenUp()) {
        const me = await whoNow(client);
        if (me.profile.id === profile) return { me, dropped: false, gone: null };
      }
      const [by, heard] = [profileTakenUp(), takenUpElsewhere()];
      await Promise.all([settleWatching(), saved()]);
      // Another tab switched to someone else as it waited: whoever asked for this one has left the page.
      if (takenUpElsewhere() !== heard && movedOnFrom(by) && movedOnFrom(profile))
        throw new Error(t("server.switched"));
      const gone = goingHere(profile);
      try {
        return { ...(await switchTo(profile, pin)), gone };
      } catch (error) {
        if (answerLost(error)) unanswered.add(gone);
        else gone();
        // One whose answer was lost, this or one before it, may have been made all the same: asked at once,
        // if the server can be. Until it's known, nothing's removed on Downloads.
        if (unanswered.size && !wasUnsent(error)) void askWho(client).catch(() => undefined);
        throw error;
      }
    },
    onSuccess: ({ me, dropped, gone }, _, round) => {
      usedHere(me.profile.id);
      // No switch was needed.
      if (!gone) return done?.(me);
      // Taken up already where another request was refused before this was answered.
      if (round === takingUp() || profileTakenUp() !== me.profile.id) nowWatching(client, me);
      // Made after any before it.
      known([gone, ...unanswered]);
      if (dropped) noteDropped(true);
      done?.(me);
    },
  });
}

/** How long a switch waits for the page to finish saving. */
const SAVED_WITHIN_MS = 10_000;

/** What the page is saving is saved, or left behind; else it says why it isn't, as itself rather than a refusal of the switch. */
async function saved() {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<void>((goAhead, refuse) => {
    timer = setTimeout(() => {
      if (stopWaiting()) goAhead();
      else refuse(new Error(t("server.unreachable")));
    }, SAVED_WITHIN_MS);
  });
  try {
    await Promise.race([settleSaves(), late]);
  } catch (error) {
    throw new Error((error as Error).message);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * The switch. The server stops this device's channel once switched, as the
 * profile that watched it, and removes what that one removed on Downloads,
 * Undo still offered; refused (a wrong PIN), the channel plays on and Undo
 * stays. `dropped`: another tab switched first, so they weren't removed.
 */
async function switchTo(profile: string, pin: string | undefined): Promise<{ me: Me; dropped: boolean }> {
  const from = profileTakenUp();
  const gone = goneOf(from);
  const some = gone.removed.length + gone.canceled.length > 0;
  const ask = async (removing: boolean): Promise<Me> => {
    const answer = api.POST("/api/v1/auth/switch", {
      body: {
        profile,
        pin: pin || null,
        playback: lastPosition(),
        device: deviceId(),
        ...(removing ? gone : {}),
      },
      // Whose removals they are, so they're never carried out as another's.
      ...(from && removing ? { headers: { [PROFILE]: from } } : {}),
    });
    // Whether there was a connection is noted as it's sent.
    const heard = call(answer);
    heard.catch(() => undefined);
    // Made, though the page heard of it from another request first.
    const made = await answer.then(
      ({ data }) => data,
      () => undefined,
    );
    return made ?? heard;
  };
  try {
    return { me: await ask(some), dropped: false };
  } catch (error) {
    if (!some || !(error instanceof Failure && error.code === SWITCHED)) throw error;
    // They can't be removed as the one who removed them any more.
    return { me: await ask(false), dropped: true };
  }
}

/**
 * Someone else is watching now: another profile, or another account. What
 * plays stops, and everything asked as the one before is forgotten, so
 * nothing it saw shows to the one now. `inAnotherTab`: the switch was made
 * there, so what was removed on Downloads, Undo still offered, is dropped.
 * What waits on the password is too, and the prompt for it closes. Made
 * here, a change it didn't wait out is said not to be saved.
 */
export function nowWatching(client: QueryClient, me: Me, inAnotherTab = false) {
  const last = profileTakenUp();
  takeUp(me.profile.id, inAnotherTab);
  if (forgetGone()) noteDropped();
  if (!inAnotherTab && last !== me.profile.id) overtakeSaves();
  showNoOthers(me.profile.id);
  endAsking();
  forgetRefusal();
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
