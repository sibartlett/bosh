// A `<dialog>` shown as a modal and closed, where the browser can (jsdom
// can't: it only has the `open` attribute).

/** Shows a `<dialog>` as a modal (jsdom has no showModal). */
export function showModal(element: HTMLDialogElement) {
  if (typeof element.showModal === "function") element.showModal();
  else element.setAttribute("open", "");
}

/** Closes a modal `<dialog>` (jsdom has no close). */
export function closeModal(element: HTMLDialogElement) {
  if (typeof element.close === "function") element.close();
  else element.removeAttribute("open");
}
