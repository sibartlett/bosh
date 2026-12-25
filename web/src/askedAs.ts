// The profile the page's requests are for (specs/api.md#the-profile-a-request-is-for).
// Every tab of a browser shares one session, which another tab may have
// switched to another profile: each request names the profile it was begun
// for, and the server refuses it once the session is on another. api.ts
// names them as they're sent; here's what they're named, and who asks who
// is signed in once one is refused.
import type { paths } from "./schema";

/** Sent with a request: the profile it's for. */
export const PROFILE = "X-Bosh-Profile";

/** The server's code for a request whose session is on another profile. */
export const SWITCHED = "profile_switched";

/**
 * The profile this page took up last: the first it was shown, then each
 * one signed in or switched to here, or found switched to elsewhere
 * (`nowWatching`).
 */
let takenUp: string | null = null;
/** Moves on each time one is taken up, the same one again too. */
let round = 0;
/** Moves on each time one is taken up as another tab switched to it. */
let elsewhere = 0;
/**
 * Where the switch was made that the page has its profile from, once it may
 * have dropped a change and nothing of that was said yet: in another tab, or
 * here, without waiting any longer for one.
 */
let unsaid: "elsewhere" | "here" | null = null;
/** Whether the page has its profile from a switch made here, and nothing the last one was changing is said yet to have failed. */
let switchedHere = false;
/** The profile a switch made here is going to, while it's asked for. */
let goingTo: string | null = null;
const goingWatchers = new Set<() => void>();
function setGoingTo(profile: string | null) {
  goingTo = profile;
  goingWatchers.forEach((changed) => changed());
}

export function profileTakenUp(): string | null {
  return takenUp;
}

/** Which taking up it is: to tell whether one came while an answer was on its way. */
export function takingUp(): number {
  return round;
}

/** Which switch made in another tab the page has heard of last: to tell whether one came while something was waited for. */
export function takenUpElsewhere(): number {
  return elsewhere;
}

/** The page has `profile` now; `inAnotherTab`: found switched to it in another tab. */
export function takeUp(profile: string, inAnotherTab = false) {
  takenUp = profile;
  round += 1;
  if (inAnotherTab) elsewhere += 1;
  unsaid = inAnotherTab ? "elsewhere" : null;
  // Not of signing in, which leaves nothing of theirs behind.
  switchedHere = !inAnotherTab && goingTo === profile;
  goneHere(profile);
  // Chosen here, or signed in: whoever did has nothing of theirs dropped.
  if (!inAnotherTab) showDropped(false);
}

/**
 * A switch to `profile` is asked for here, until it's `goneHere`: heard of
 * first from another request, it's still not another tab's.
 */
export function goingHere(profile: string) {
  setGoingTo(profile);
}

/** The switch here to `profile` was answered, or it's here. */
export function goneHere(profile: string) {
  if (goingTo === profile) setGoingTo(null);
}

/**
 * Whether a switch made here is asked for and not answered: what's done as
 * the profile now may no longer be. While its answer is lost, until who's
 * signed in is known.
 */
export const isSwitching = () => goingTo !== null;
/** Hears of `isSwitching` (for useSyncExternalStore). */
export function onSwitching(changed: () => void): () => void {
  goingWatchers.add(changed);
  return () => void goingWatchers.delete(changed);
}

/** Whether `profile`, found signed in, was switched to in another tab. */
export function switchedInAnotherTab(profile: string): boolean {
  return goingTo !== profile;
}

/** For tests: a page just loaded, which has taken up no profile yet. */
export function forgetTakenUp() {
  takenUp = null;
  round += 1;
  unsaid = null;
  switchedHere = false;
  setGoingTo(null);
  saves.clear();
  showDropped(false);
}

/** Whether `profile`, whose request it was, isn't the page's any more. */
export function movedOnFrom(profile: string | null | undefined): boolean {
  return !!profile && takenUp !== null && takenUp !== profile;
}

/** Which dropped change is being said, by number: 0, none. */
let droppedShown = 0;
/** Whether it was dropped by a switch made here. */
let droppedHere = false;
let droppedCount = 0;
/** The page it was said on last. */
let droppedSaidOn: string | null = null;
const watchers = new Set<() => void>();

function showDropped(on: boolean, here = false) {
  if (!on && !droppedShown) return;
  // Another while one is said is said afresh, on the page it's on by then.
  droppedShown = on ? ++droppedCount : 0;
  droppedHere = here;
  droppedSaidOn = null;
  watchers.forEach((changed) => changed());
}

/**
 * A change the person made for the profile the page had was dropped, as
 * another tab switched profile: said once (shell/Dropped.tsx), to whoever
 * is there now, and nothing more of it. Not where the profile now was
 * switched to here, unless `before` that another tab had switched too, or
 * the switch went ahead without it (`overtakeSaves`).
 */
export function noteDropped(before = false) {
  if (!unsaid && !before) return;
  const here = unsaid === "here" && !before;
  unsaid = null;
  switchedHere = false;
  showDropped(true, here);
}

/**
 * A change of `profile`'s failed once the page had another, with nobody left
 * to hear why: said as `noteDropped` does, and, where the switch was made
 * here, though it wasn't known to leave anything behind, once for each.
 */
export function noteIfFailedAfter(profile: string | null | undefined) {
  if (!movedOnFrom(profile)) return;
  if (unsaid || !switchedHere) return noteDropped();
  switchedHere = false;
  showDropped(true, true);
}

/** Some of what `profile` was changing wasn't sent, as the page has another now: said as `noteDropped` does. */
export function noteIfMovedOn(profile: string | null | undefined) {
  if (movedOnFrom(profile)) noteDropped();
}

/**
 * Whether it's read by the time they're on `page`: said on another before,
 * unless they were `sentOn` from there, as from a page the profile hasn't.
 */
export const isDroppedRead = (page: string, sentOn: boolean) =>
  !sentOn && droppedSaidOn !== null && droppedSaidOn !== page;

/** They've opened `page`, which may not say it: said on another before, it's read. */
export function openedPage(page: string, sentOn: boolean) {
  if (isDroppedRead(page, sentOn)) showDropped(false);
}

/** They're on `page`: it says it, or it's read. */
export function droppedOn(page: string, sentOn: boolean) {
  if (!droppedShown) return;
  openedPage(page, sentOn);
  if (droppedShown) droppedSaidOn = page;
}

/** Which dropped change is to be said (0, none), and hearing of it (for useSyncExternalStore). */
export const whichDropped = () => droppedShown;
export const isDropped = () => droppedShown !== 0;
/** Whether it was dropped by a switch made here, rather than in another tab. */
export const isDroppedHere = () => droppedHere;
export function onDropped(changed: () => void): () => void {
  watchers.add(changed);
  return () => void watchers.delete(changed);
}

/** A change of several requests on its way. */
interface Save {
  whose: string | null;
  /** Whether some of it is still to be sent; null where a switch is never made without it. */
  left: (() => boolean) | null;
  /** A switch waited for it as long as one does. */
  waited: boolean;
}
const saves = new Map<Promise<unknown>, Save>();

/**
 * A change of several requests: a switch of profile made here waits for it,
 * so none of it is left unsent, and isn't made if it fails. One that takes
 * too long stops the switch once, saying why; given `left`, the switch goes
 * ahead without it instead, which is said (`overtakeSaves`).
 */
export function savedBeforeSwitching<T>(
  save: Promise<T>,
  left: (() => boolean) | null = null,
  whose = profileNow(),
): Promise<T> {
  saves.set(save, { whose, left, waited: false });
  save.then(
    () => void saves.delete(save),
    (error: unknown) => {
      saves.delete(save);
      // After a switch made without it, nobody else is there to say why it failed. One answered or
      // refused as the last profile's isn't said here: it was made, or api.ts said it.
      if (left && unsaid === "here" && (error as { code?: unknown }).code !== SWITCHED) noteIfMovedOn(whose);
    },
  );
  return save;
}

/**
 * What `begin` does, once `before` is over, for this moment's profile: one of
 * several requests that wait for each other, which a switch made here waits
 * for too (`savedBeforeSwitching`).
 */
export function sentAfter<T>(before: Promise<unknown>, begin: () => Promise<T>): Promise<T> {
  const bound = forNow(begin);
  let begun = false;
  const send = () => {
    begun = true;
    return bound();
  };
  return savedBeforeSwitching(before.then(send, send), () => !begun);
}

/** Those on their way are done, and what each led to at once; fails as the first that failed did. */
export async function settleSaves(): Promise<void> {
  for (;;) {
    const waitedFor = [...saves].filter(([, { waited }]) => !waited);
    if (!waitedFor.length) return;
    await Promise.all(
      waitedFor.map(([save, { whose }]) =>
        save.catch((error: unknown) => {
          // Dropped by another tab's switch, which says so: not why this one can't be made.
          if (!movedOnFrom(whose)) throw error;
        }),
      ),
    );
    // One queued behind it starts a moment after it's answered.
    await new Promise((soon) => setTimeout(soon, 0));
  }
}

/** Those on their way are waited for no more, so one that never ends doesn't hold up every switch. Whether this one goes ahead without them. */
export function stopWaiting(): boolean {
  const waitedFor = [...saves.values()].filter(({ waited }) => !waited);
  for (const save of waitedFor) save.waited = true;
  // What another tab's switch dropped holds up nobody.
  return waitedFor.every(({ left, whose }) => left !== null || movedOnFrom(whose));
}

/** The page went to another profile by a switch made here: what those before were still changing is said not to be saved, now or once it's refused. */
export function overtakeSaves() {
  const theirs = [...saves].filter(([, { whose, left }]) => left && movedOnFrom(whose));
  if (!theirs.length) return;
  unsaid = "here";
  const cut = theirs.filter(([, { left }]) => left!());
  if (!cut.length) return;
  noteDropped();
  // Said: the next switch says nothing of them.
  for (const [save] of cut) saves.delete(save);
}

/** Whose the request being begun is, while `begunFor` begins it; null, the page's. */
let beginning: string | null = null;

/**
 * Begins what `begin` does for `profile` (null: the page's): it names the
 * requests made before `begin` first waits for anything.
 */
export function begunFor<R>(profile: string | null, begin: () => R): R {
  const was = beginning;
  beginning = profile;
  try {
    return begin();
  } finally {
    beginning = was;
  }
}

/** The profile a request begun now is for. */
export function profileNow(): string | null {
  return beginning ?? takenUp;
}

/**
 * `begin`, begun for this moment's profile however much later it's called:
 * for a change that waits (behind another request, on an Undo), so it's
 * never sent as the next profile's.
 */
export function forNow<A extends unknown[], R>(begin: (...args: A) => R): (...args: A) => R {
  const profile = profileNow();
  return (...args) => begunFor(profile, () => begin(...args));
}

/**
 * What a request can't be refused by, as it's how the page hears who is
 * signed in, or what changes it: who's signed in, the server's own
 * (public), and signing in and out, setting up and switching. Confirming
 * for administration is one profile's. Nor does an address with a key of
 * its own (a stream's subtitles), which takes no session.
 */
function namesNone(path: string): boolean {
  if (path === "/api/v1/me" || path === "/api/v1/server" || path.startsWith("/api/v1/streams/")) return true;
  return path.startsWith("/api/v1/auth/") && path !== "/api/v1/auth/confirm";
}

/**
 * What the page sends by itself, though it isn't a read: what plays and is
 * watched, this device's word on itself and its downloads, its push
 * subscription (downloads/push.ts says what became of that), and what only
 * asks. Dropped as the profile was switched, none of it is a change lost.
 */
const UNASKED: [method: string, path: keyof paths][] = [
  ["POST", "/api/v1/play"],
  ["POST", "/api/v1/play/ahead"],
  ["POST", "/api/v1/playback/{id}/report"],
  ["POST", "/api/v1/live/channels/{id}/watch"],
  ["DELETE", "/api/v1/live/sessions/{id}"],
  ["POST", "/api/v1/live/sessions/{id}/report"],
  ["POST", "/api/v1/live/sessions/{id}/smaller"],
  // What the device says it is; a person names it (PATCH) or removes it.
  ["PUT", "/api/v1/devices/{id}"],
  ["PUT", "/api/v1/devices/{id}/downloads/{download}"],
  ["POST", "/api/v1/devices/{id}/played"],
  ["POST", "/api/v1/notifications/push"],
  ["DELETE", "/api/v1/notifications/push"],
  ["POST", "/api/v1/notifications/read"],
  ["POST", "/api/v1/network/address/offer"],
  ["POST", "/api/v1/network/address/home-check"],
  ["POST", "/api/v1/network/address/home-check/{nonce}"],
  ["POST", "/api/v1/network/address/away-check/told"],
  ["POST", "/api/v1/rules/count"],
  ["POST", "/api/v1/connections/fulfiller/test"],
  ["POST", "/api/v1/quick-connect/lookup"],
  ["POST", "/api/v1/account/passkeys/challenge"],
  // Made as setting two-step up shows them.
  ["POST", "/api/v1/account/two-step/app"],
  ["POST", "/api/v1/account/two-step/recovery-codes/due"],
  ["POST", "/api/v1/auth/confirm"],
];

/** Whether `request` changes something the person asked to have changed. */
export function asksAChange({ method, url }: Request): boolean {
  if (method === "GET" || method === "HEAD") return false;
  const at = new URL(url).pathname.split("/");
  const matches = (path: string) => {
    const parts = path.split("/");
    return parts.length === at.length && parts.every((part, n) => part === at[n] || part.startsWith("{"));
  };
  return !UNASKED.some(([by, path]) => by === method && matches(path));
}

type Step<T> = (last?: unknown) => Promise<T>;

/**
 * A change of several requests: `steps`, one after another, each begun for
 * the profile that makes the change now and given the last one's answer,
 * until one fails. With some still to come as the page has another profile,
 * they aren't sent, which is said as `noteIfMovedOn` does: not of the last,
 * which was made or says so itself. A switch made here waits for all of it
 * (`savedBeforeSwitching`). What it reads first to make the change
 * is a step too. A step that waits before it sends binds what it sends
 * (`forNow`): it's begun for the profile only until then.
 */
export function inTurn<A, T>(steps: readonly [() => Promise<A>, (last: A) => Promise<T>]): Promise<T>;
export function inTurn<T>(steps: readonly [...Step<unknown>[], Step<T>]): Promise<T>;
export function inTurn(steps: readonly Step<unknown>[]): Promise<unknown>;
export function inTurn(steps: readonly Step<unknown>[]): Promise<unknown> {
  const run: Run = { left: steps.length - 1, within: [] };
  const outer = running;
  outer?.within.push(run);
  const change = sendInTurn(steps, run);
  // The outermost answers for those within it.
  return outer ? change : savedBeforeSwitching(change, () => isLeft(run));
}

/** An `inTurn` under way: how many steps come after the one it's at, and those its steps began. */
interface Run {
  left: number;
  within: Run[];
}
const isLeft = (run: Run): boolean => run.left > 0 || run.within.some(isLeft);
/** The one whose step is being begun. */
let running: Run | null = null;

async function sendInTurn(steps: readonly Step<unknown>[], run: Run): Promise<unknown> {
  const whose = profileNow();
  let last: unknown;
  // `running` only until the step first waits: what others begin meanwhile isn't within it.
  const begin = (step: Step<unknown>) => {
    const outer = running;
    running = run;
    try {
      return begunFor(whose, () => step(last));
    } finally {
      running = outer;
    }
  };
  for (const [n, step] of steps.entries()) {
    run.left = steps.length - 1 - n;
    run.within = [];
    try {
      last = await begin(step);
    } catch (error) {
      if (n < steps.length - 1) noteIfMovedOn(whose);
      throw error;
    }
  }
  return last;
}

/** Names on `request` the profile it's for, unless it does already; the name, or null for none. */
export function nameOn(request: Request): string | null {
  const named = request.headers.get(PROFILE);
  if (named) return named;
  const profile = profileNow();
  if (!profile || namesNone(new URL(request.url).pathname)) return null;
  request.headers.set(PROFILE, profile);
  return profile;
}

/** `path`, an address the browser opens by itself (an event stream), named for `profile`. */
export function streamFor(profile: string | null | undefined, path: string): string {
  if (!profile) return path;
  return `${path}${path.includes("?") ? "&" : "?"}for_profile=${encodeURIComponent(profile)}`;
}

let ask: (() => Promise<unknown>) | null = null;
let asking: Promise<void> | null = null;

/** Who asks who's signed in, and takes them up, once a request is refused (RemoteLink). Returns what stops it. */
export function onSwitchedElsewhere(asks: () => Promise<unknown>): () => void {
  ask = asks;
  return () => {
    if (ask === asks) ask = null;
  };
}

/** Asks who's signed in now, once for every request refused meanwhile. Never fails: the page says why it can't. */
export function hearWhoItIs(): Promise<void> {
  asking ??= Promise.resolve(ask?.())
    .then(
      () => undefined,
      () => undefined,
    )
    .finally(() => {
      asking = null;
    });
  return asking;
}
