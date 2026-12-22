// Confirming for administration (specs/accounts.md#confirming-for-administration):
// what the API's requests wait on when the server answers
// `confirmation_required`, and what the prompt (ConfirmAdmin) answers.
// Requests that are refused while the prompt is open wait on the same one.

type Asking = { answer: Promise<boolean>; settle: (confirmed: boolean) => void };

let asking: Asking | null = null;
/** How many times administration was confirmed, and the prompt cancelled, since the page loaded. */
let confirmations = 0;
let cancellations = 0;
/**
 * When the prompt was cancelled on the administration page shown, if it
 * was: what that page reads again by itself (a poll) doesn't open it
 * again. Until the person does something there, goes to another page or
 * confirms; and no longer than a confirmation lasts, as they may have
 * confirmed in another tab.
 */
let declinedAt: number | null = null;
const CONFIRMED_FOR_MS = 4 * 60 * 60 * 1000;
/** When the person last pressed or typed something: what's read just after is taken as asked for. */
let actedAt = -Infinity;
const ASKED_FOR_MS = 1000;
/** How many prompts are in the page to ask; with none, nothing can answer. */
let prompts = 0;
const listeners = new Set<() => void>();

function changed() {
  for (const listener of listeners) listener();
}

/** Where the asking stands, as a request is sent: to tell what was answered while it was on its way. */
export function answers(): { confirmations: number; cancellations: number } {
  return { confirmations, cancellations };
}

/**
 * Asks for the password, or joins the asking already open: whether it was
 * confirmed. False at once when there's no prompt in the page to ask.
 */
export function confirmAdministration(): Promise<boolean> {
  if (prompts === 0) return Promise.resolve(false);
  if (!asking) {
    let settle!: (confirmed: boolean) => void;
    const answer = new Promise<boolean>((resolve) => (settle = resolve));
    asking = { answer, settle };
    changed();
  }
  return asking.answer;
}

/**
 * The prompt's answer: confirmed, or cancelled. Every request waiting hears
 * it. A confirmation counts even when nothing is waiting any more (the
 * prompt was closed while the password was checked): the server has it.
 */
export function settleConfirmation(confirmedNow: boolean) {
  if (confirmedNow) {
    confirmations += 1;
    declinedAt = null;
  }
  if (!asking) return;
  if (!confirmedNow) {
    cancellations += 1;
    declinedAt = administering() ? Date.now() : null;
    // The cancelling itself asks for nothing.
    actedAt = -Infinity;
  }
  const { settle } = asking;
  asking = null;
  settle(confirmedNow);
  changed();
}

/** The page shown, as the prompt in it hears it, and the account signed in. */
let shown = globalThis.location?.pathname ?? "";
let shownTo: string | undefined;

/** The pages where administration is done: Settings (its users, moving in), Activity and setting up. */
const ADMINISTRATION = /^\/(settings|activity|setup)(\/|$)/;

/** The page shown now, from the prompt in it, and to whom. */
export function pageShown(pathname: string, account?: string) {
  if (pathname !== shown || account !== shownTo) declinedAt = null;
  shown = pathname;
  shownTo = account;
}

/** Whether the page shown is one where administration is done: where a read may ask too. */
export function administering(): boolean {
  return ADMINISTRATION.test(shown);
}

/** Whether a read the page shown sends now may open the prompt. */
export function readsAsk(): boolean {
  if (!administering()) return false;
  if (declinedAt === null || Date.now() - declinedAt >= CONFIRMED_FOR_MS) return true;
  return Date.now() - actedAt < ASKED_FOR_MS;
}

const acted = () => {
  actedAt = Date.now();
};
const ACTIONS = ["click", "keydown", "input", "change"] as const;

/** Whether a request is waiting on the password. */
export function isAsking(): boolean {
  return asking !== null;
}

/** Hears when asking starts or ends (for useSyncExternalStore). */
export function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** A prompt in the page, from mounting to unmounting. */
export function promptMounted(): () => void {
  if (prompts === 0) {
    declinedAt = null;
    // Before the page's own handlers, whose reads these are.
    for (const action of ACTIONS) globalThis.addEventListener?.(action, acted, true);
  }
  prompts += 1;
  return () => {
    prompts -= 1;
    if (prompts === 0) for (const action of ACTIONS) globalThis.removeEventListener?.(action, acted, true);
    // The last prompt gone: what waited on it is cancelled.
    if (prompts === 0) settleConfirmation(false);
  };
}
