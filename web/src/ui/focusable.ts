// What can take focus: what a TV's remote moves between (shell/tv.ts), and
// what Show more hands focus on to (LoadMore.tsx).
export const focusable =
  'a[href], button:not([disabled]), input:not([type=hidden]):not([disabled]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';

/** Whether it's drawn and not hidden: somewhere focus can be seen. */
export function shown(el: Element): boolean {
  const r = el.getBoundingClientRect();
  if (!r.width || !r.height) return false;
  if (el.closest("[hidden], [inert], [aria-hidden=true]")) return false;
  // A closed disclosure can still report boxes for its hidden controls.
  for (
    let parent = el.parentElement?.closest("details:not([open])");
    parent;
    parent = parent.parentElement?.closest("details:not([open])")
  ) {
    if (!parent.querySelector(":scope > summary")?.contains(el)) return false;
  }
  return getComputedStyle(el).visibility !== "hidden";
}

/** Whether two boxes are side by side: level for more than half the shorter's height. */
export const level = (a: DOMRect, b: DOMRect) =>
  Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > Math.min(a.height, b.height) / 2;

/** Whether any of it is within the window, and within the dialog it's in, which scrolls by itself. */
export function inSight(el: Element): boolean {
  const r = el.getBoundingClientRect();
  const dialog = el.closest("dialog")?.getBoundingClientRect();
  return r.bottom > Math.max(0, dialog?.top ?? 0) && r.top < Math.min(window.innerHeight, dialog?.bottom ?? Infinity);
}

/** Where the page begins to show: below the top bar, and the server's own under it. */
export const topOfPage = () =>
  Math.max(0, ...[...document.querySelectorAll("[data-tv=bar]")].map((bar) => bar.getBoundingClientRect().bottom));

/** How much larger an element is drawn than the page's own sizes say: a TV's zoom scales what's measured. */
export const drawnScale = (el: HTMLElement) =>
  el.offsetHeight ? el.getBoundingClientRect().height / el.offsetHeight : 1;

/** With a TV's remote or a controller, whose OK opens a dropdown. A desktop's arrows are the dropdown's own. */
export const remote = () => document.documentElement.matches(".tv, [data-pad-focus]");
