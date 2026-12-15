import { focusable, shown } from "../ui/focusable";
import type { Handler } from "./direction";

// VirtualList keeps adjacent rows mounted. Read their actual positions so
// resizing, RTL, missing films and a short last row need no column counts.
export const grid: Handler = ({ from, key, nearest, rail }) => {
  const more = from.matches("[data-load-more]") && key === "ArrowUp";
  const list = more ? from.closest("main")?.querySelector(".poster-grid") : from.closest(".poster-grid");
  if (!list || (!more && !from.matches(".entry"))) return;
  if (more && from.closest("main")?.querySelectorAll(".poster-grid").length !== 1) return;
  const origin = from.getBoundingClientRect();
  const across = key === "ArrowLeft" || key === "ArrowRight";
  const down = key === "ArrowDown";
  let distance = Infinity;
  const row: HTMLElement[] = [];
  for (const el of list.querySelectorAll<HTMLElement>(".entry")) {
    if (el === from || !el.matches(focusable) || el.matches(":disabled,[aria-disabled=true]") || !shown(el)) continue;
    const delta = el.getBoundingClientRect().top - origin.top;
    const gap = down ? delta : -delta;
    if (across) {
      if (Math.abs(delta) < 4) row.push(el);
    } else if (gap > 4 && gap <= distance + 3) {
      if (gap < distance - 3) row.length = 0;
      distance = Math.min(distance, gap);
      row.push(el);
    }
  }
  const next = nearest(row);
  if (next) return next;
  if (key === "ArrowRight") return "handled";
  if (key === "ArrowLeft") return rail() ?? "exit";
  return "exit";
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
