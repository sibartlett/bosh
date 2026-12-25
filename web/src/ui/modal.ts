// A `<dialog>` shown as a modal and closed, where the browser can (jsdom
// can't: it only has the `open` attribute), which of what's open over the
// page was opened last (the one Escape, Back and the arrows are for), and
// where focus goes back to when one closes.

import { useEffect, type RefObject } from "react";

/** A dialog's card, and the page dimmed behind it. */
export const dialogSurface = "border border-dialog-line bg-raised text-ink shadow-lg backdrop:bg-dialog-dim";

const openedAt = new WeakMap<Element, number>();
let openings = 0;

/** Notes that a menu, a panel or a dialog has just opened, over whatever else is open. Also the `ref` of one that's open while it's drawn. */
export function markOpened(element: Element | null) {
  if (element) openedAt.set(element, ++openings);
}

/** The last opened of those `selector` finds; one that didn't say when is older than any that did. */
export function lastOpened<T extends Element = HTMLElement>(selector: string): T | undefined {
  const at = (element: T) => openedAt.get(element) ?? 0;
  return [...document.querySelectorAll<T>(selector)].reduce<T | undefined>(
    (last, element) => (last && at(last) > at(element) ? last : element),
    undefined,
  );
}

/** Whether a modal is open: it has the keys, wherever focus is (a press on its plain text leaves it nowhere). */
export const modalOpen = () => document.querySelector("dialog[open]") !== null;

/**
 * Whether a `<dialog>`'s cancel or close is its own: React hands it those
 * of a dialog drawn in it too, which the browser doesn't.
 */
export const isOwn = (event: { target: EventTarget; currentTarget: EventTarget }) =>
  event.target === event.currentTarget;

const listeners = new Set<(opened: boolean) => void>();

/** Hears of each modal opening (true) and closing (false). */
export function onModals(listener: (opened: boolean) => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

const say = (opened: boolean) => listeners.forEach((listener) => listener(opened));
const shut = () => say(false);

/** What had focus as each opened. */
const openers = new WeakMap<Element, Element>();

/** Notes what has focus as `element` opens, before it takes it. */
function noteOpener(element: Element) {
  const from = document.activeElement;
  // Opened again before it was gone, it keeps what first opened it.
  if (from && from !== document.body && !element.contains(from)) openers.set(element, from);
}

/** What opened a dialog that's still open, `from` or something in it, is about to go: focus goes back to `to` instead. */
export function passOpener(from: Element, to: Element) {
  for (const dialog of document.querySelectorAll("dialog[open]")) {
    const opener = openers.get(dialog);
    if (opener && from.contains(opener)) openers.set(dialog, to);
  }
}

type Back = Element | null | undefined;

/** To the first of `to` still there, unless focus is somewhere other than `leaving`. */
function focusBack(to: Back[], leaving: Element | null, options?: FocusOptions) {
  const at = document.activeElement;
  if (at && at !== document.body && at !== leaving) return;
  to.find((el): el is HTMLElement => el instanceof HTMLElement && el.isConnected)?.focus(options);
}

/**
 * Gives focus back as something that has it closes: to the first of `to`
 * still there. Said before closing it, so focus that closing it puts
 * somewhere itself (where what was chosen leads) stays there.
 */
export function giveBack(to: Back[], options?: FocusOptions) {
  const leaving = document.activeElement;
  queueMicrotask(() => focusBack(to, leaving, options));
}

/** Gives focus back to what opened `element`, unless it's open again by then. */
function giveBackFrom(element: Element, options?: FocusOptions) {
  queueMicrotask(() => {
    if (element instanceof HTMLDialogElement ? element.open : element.isConnected) return;
    const from = openers.get(element);
    openers.delete(element);
    focusBack([from], null, options);
  });
}

/** For a dialog that isn't a `<dialog>`, open while it's drawn: focus goes to `first` in it, and back to what opened it once it goes. */
export function useOpenedOver(box: RefObject<HTMLElement | null>, first: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const element = box.current!;
    markOpened(element);
    noteOpener(element);
    first.current?.focus();
    return () => giveBackFrom(element, { preventScroll: true });
  }, [box, first]);
}

/** Shows a `<dialog>` as a modal (jsdom has no showModal). */
export function showModal(element: HTMLDialogElement) {
  noteOpener(element);
  if (typeof element.showModal === "function") element.showModal();
  else element.setAttribute("open", "");
  markOpened(element);
  // Also closed by the browser itself (a second Escape).
  element.addEventListener("close", shut);
  say(true);
}

/**
 * Closes a modal `<dialog>` (jsdom has no close). Focus goes back to what
 * opened it: the browser does that, but not where another over it closes
 * in the same breath ("Discard changes?"), which takes focus with it.
 * Focus the page has put somewhere itself stays there.
 */
export function closeModal(element: HTMLDialogElement) {
  if (typeof element.close === "function") {
    element.close();
    // Safari lets nothing on the page take focus if the dialog goes before
    // the page is laid out without it: reading a size does that now.
    void element.offsetWidth;
  } else element.removeAttribute("open");
  shut();
  giveBackFrom(element);
}
