// Whether Live TV is in the sidebar and the phones' menu (DESIGN.md#live-tv):
// once there's a lineup the profile may watch, for administrators too, who
// set Live TV up from Settings.

/** How long after a provider is added the shell looks for its lineup. */
const LOOK_FOR = 2 * 60_000;
/** How often it looks, meanwhile. */
const EVERY = 3_000;

let lookingUntil = 0;

/**
 * A provider was added: its lineup is read as a job, with no event when
 * it's done, so the shell asks for the groups again for a while, until
 * there are some.
 */
export function lookForLineup(now = Date.now()) {
  lookingUntil = now + LOOK_FOR;
}

/** For a page newly loaded (tests). */
export function stopLookingForLineup() {
  lookingUntil = 0;
}

/** How soon the shell asks for the groups again: while it looks and there are none. */
export function lineupInterval(groups: number | undefined, now = Date.now()): number | false {
  return (groups ?? 0) === 0 && now < lookingUntil ? EVERY : false;
}
