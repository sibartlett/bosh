// Past the last control that way: what's still out of sight there is
// scrolled to in steps, so it can be read, and nothing scrolls once it's
// all been seen.

const overlays = "dialog, [role=dialog], .p-queue";

/** One press's share of a box `height` tall. */
const step = (height: number) => Math.min(height * 0.4, 120);

/** How far `main`'s own content reaches past the window that way, its padding aside. */
function beyond(main: Element, down: boolean) {
  const box = main.getBoundingClientRect();
  const { paddingTop, paddingBottom } = getComputedStyle(main);
  return down
    ? box.bottom - (parseFloat(paddingBottom) || 0) - window.innerHeight
    : -(box.top + (parseFloat(paddingTop) || 0));
}

/**
 * Scrolls a step from `el`: the box holding it that still can, in its open
 * dialog or its page, else the page. Scrolled here, not by the browser,
 * which would change a radio's or a slider's value with the same key.
 * Whether anything scrolled.
 */
export function scrollStep(el: Element, key: string) {
  if (key !== "ArrowUp" && key !== "ArrowDown") return false;
  const down = key === "ArrowDown";
  // The sidebar, a page's list and the bars have nothing to read past their last link.
  const top = el.closest(overlays) ?? (el.closest("[data-tv]") ? null : el.closest("main"));
  for (let box: Element | null = el; box && top?.contains(box); box = box.parentElement) {
    if (box.scrollHeight <= box.clientHeight + 1) continue;
    const { overflowY } = getComputedStyle(box);
    if (overflowY !== "auto" && overflowY !== "scroll") continue;
    if (down ? box.scrollTop + box.clientHeight >= box.scrollHeight - 1 : box.scrollTop <= 0) continue;
    box.scrollBy({ top: (down ? 1 : -1) * step(box.clientHeight) });
    return true;
  }
  if (!top?.matches("main") || beyond(top, down) <= 1) return false;
  window.scrollBy({ top: (down ? 1 : -1) * step(window.innerHeight) });
  return true;
}

/** Whether any of `el` that way is out of sight: below or above the window, or a box that scrolls it. */
export function outOfSight(el: Element, down: boolean) {
  const r = el.getBoundingClientRect();
  for (let box = el.parentElement; box && !box.matches("body"); box = box.parentElement) {
    const { overflowY } = getComputedStyle(box);
    if (overflowY !== "auto" && overflowY !== "scroll") continue;
    const b = box.getBoundingClientRect();
    if (down ? r.bottom > b.bottom + 1 : r.top < b.top - 1) return true;
  }
  return down ? r.bottom > window.innerHeight + 1 : r.top < 0;
}
