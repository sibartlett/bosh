// The profile the page's requests are for (specs/api.md#the-profile-a-request-is-for).
// Every tab of a browser shares one session, which another tab may have
// switched to another profile: each request names the profile it was begun
// for, and the server refuses it once the session is on another. api.ts
// names them as they're sent; here's what they're named, and who asks who
// is signed in once one is refused.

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

export function profileTakenUp(): string | null {
  return takenUp;
}

/** Which taking up it is: to tell whether one came while an answer was on its way. */
export function takingUp(): number {
  return round;
}

export function takeUp(profile: string) {
  takenUp = profile;
  round += 1;
}

/** For tests: a page just loaded, which has taken up no profile yet. */
export function forgetTakenUp() {
  takenUp = null;
  round += 1;
}

/** Whether `profile`, whose request it was, isn't the page's any more. */
export function movedOnFrom(profile: string): boolean {
  return takenUp !== null && takenUp !== profile;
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
