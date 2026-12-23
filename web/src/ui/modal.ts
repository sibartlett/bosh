// A `<dialog>` shown as a modal and closed, where the browser can (jsdom
// can't: it only has the `open` attribute), and which of what's open over
// the page was opened last: the one Escape, Back and the arrows are for.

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

/** Shows a `<dialog>` as a modal (jsdom has no showModal). */
export function showModal(element: HTMLDialogElement) {
  if (typeof element.showModal === "function") element.showModal();
  else element.setAttribute("open", "");
  markOpened(element);
}

/** Closes a modal `<dialog>` (jsdom has no close). */
export function closeModal(element: HTMLDialogElement) {
  if (typeof element.close === "function") element.close();
  else element.removeAttribute("open");
}
