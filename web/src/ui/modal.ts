// A `<dialog>` shown as a modal and closed, where the browser can (jsdom
// can't: it only has the `open` attribute), which of what's open over the
// page was opened last (the one Escape, Back and the arrows are for), and
// where focus goes back to when one closes.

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

/** Shows a `<dialog>` as a modal (jsdom has no showModal). */
export function showModal(element: HTMLDialogElement) {
  const from = document.activeElement;
  // Shown again after the browser shut it, it keeps what first opened it.
  if (from && from !== document.body && !element.contains(from)) openers.set(element, from);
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
  queueMicrotask(() => {
    const from = openers.get(element);
    if (element.open) return;
    openers.delete(element);
    if (document.activeElement !== document.body) return;
    if (from instanceof HTMLElement && from.isConnected) from.focus();
  });
}
