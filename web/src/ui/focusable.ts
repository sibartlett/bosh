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
