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
 * Whether the prompt was cancelled on the administration page shown: what
 * that page reads again by itself (a poll) doesn't open it again. Until
 * the person goes to another page, tries again or confirms.
 */
let declined = false;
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
    declined = false;
  }
  if (!asking) return;
  if (!confirmedNow) {
    cancellations += 1;
    declined = administering();
  }
  const { settle } = asking;
  asking = null;
  settle(confirmedNow);
  changed();
}

/** The page shown, as the prompt in it hears it. */
let shown = globalThis.location?.pathname ?? "";

/** The pages where administration is done: Settings (its users, moving in), Activity and setting up. */
const ADMINISTRATION = /^\/(settings|activity|setup)(\/|$)/;

/** The page shown now, from the prompt in it. */
export function pageShown(pathname: string) {
  if (pathname !== shown) declined = false;
  shown = pathname;
}

/** Whether the page shown is one where administration is done: where a read may ask too. */
export function administering(): boolean {
  return ADMINISTRATION.test(shown);
}

/** Whether a read the page shown makes by itself may open the prompt. */
export function readsAsk(): boolean {
  return administering() && !declined;
}

/** The person asked to try again: what's read for that may ask, though they cancelled before. */
export function triedAgain() {
  declined = false;
}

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
  // A new page, or someone else signing in: nothing here was cancelled yet.
  if (prompts === 0) declined = false;
  prompts += 1;
  return () => {
    prompts -= 1;
    // The last prompt gone: what waited on it is cancelled.
    if (prompts === 0) settleConfirmation(false);
  };
}
