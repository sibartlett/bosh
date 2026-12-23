import { focusable, shown } from "../ui/focusable";
import { across as sideways, edge, outward, type Handler } from "./direction";
import { besideGrid, jumpStop } from "./library";

// A grid's stops: each card's poster, and the Request under a title that
// isn't here, a stop below its poster. Up and down reach a Request only
// in the focused card's column: a neighbor's would take the place of the
// poster below wherever this card has none (requested, or a kind the
// profile can't ask for).
const stop = ".entry, .rq-card .rq-control > button";
const request = ".rq-card .rq-control > button";

// VirtualList keeps adjacent rows mounted. Read their actual positions so
// resizing, RTL, missing films and a short last row need no column counts.
export const grid: Handler = ({ from, key, nearest, rail }) => {
  const more = from.matches("[data-load-more]") && key === "ArrowUp";
  const list = more ? from.closest("main")?.querySelector(".poster-grid") : from.closest(".poster-grid");
  if (!list || (!more && !from.matches(stop))) return;
  if (more && from.closest("main")?.querySelectorAll(".poster-grid").length !== 1) return;
  const origin = from.getBoundingClientRect();
  const across = sideways(key);
  const down = key === "ArrowDown";
  let distance = Infinity;
  const row: HTMLElement[] = [];
  for (const el of list.querySelectorAll<HTMLElement>(stop)) {
    if (el === from) continue;
    const rect = el.getBoundingClientRect();
    if (!across && !more && el.matches(request) && (rect.right <= origin.left || rect.left >= origin.right)) continue;
    const delta = rect.top - origin.top;
    const gap = down ? delta : -delta;
    // Rule a card out by its row before the costlier visibility check.
    if (across ? Math.abs(delta) >= 4 : gap <= 4 || gap > distance + 3) continue;
    if (!el.matches(focusable) || el.matches(":disabled,[aria-disabled=true]") || !shown(el)) continue;
    if (across) row.push(el);
    else {
      if (gap < distance - 3) row.length = 0;
      distance = Math.min(distance, gap);
      row.push(el);
    }
  }
  const next = nearest(row);
  if (next) return next;
  // Past the last poster in a row: the alphabet beside them, at the letter being read.
  const letters = across && !outward(key) && besideGrid();
  if (letters) return jumpStop(letters) ?? "handled";
  return across ? edge(key, rail) : "exit";
};

/**
 * Where focus goes once a card has left its grid: the card now in its
 * place, else the one before; with none left, `fallbacks` in turn (Clear
 * the search, the empty state's action), else the page's heading.
 */
export function focusAfterLeaving(grid: Element | null, at: number, fallbacks: string[]) {
  const page = grid?.closest("main") ?? document.querySelector("main") ?? document.body;
  const cards = grid?.isConnected ? [...grid.querySelectorAll<HTMLElement>(".card > a")] : [];
  const next = cards[Math.min(at, cards.length - 1)];
  if (next) return next.focus();
  for (const selector of fallbacks) {
    const found = page.querySelector<HTMLElement>(selector);
    if (found) return found.focus();
  }
  const heading = page.querySelector<HTMLElement>("h1, h2");
  if (heading) {
    heading.tabIndex = -1;
    heading.focus();
  }
}
