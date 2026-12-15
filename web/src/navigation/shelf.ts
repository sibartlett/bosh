import { shown, focusable } from "../ui/focusable";
import type { Handler } from "./direction";

const card = ".entry,.resume-card";
function playable(el: HTMLElement) {
  return el.matches(focusable) && !el.matches(":disabled, [aria-disabled=true], .unavailable") && shown(el);
}

export function cards(row: Element) {
  return [...row.querySelectorAll<HTMLElement>(card)].filter(playable);
}

// The row owns its last stop. Removing a row discards its memory.
const lastCard = new WeakMap<Element, HTMLElement>();

export function remembered(row: Element | null | undefined) {
  if (!row) return null;
  const card = lastCard.get(row);
  return card && row.contains(card) && !card.matches(":disabled, [aria-disabled=true], .unavailable") && shown(card)
    ? card
    : null;
}

export function rememberCard(previous: Element | null) {
  const row = previous?.closest(".poster-row");
  if (row && previous instanceof HTMLElement && previous.matches(card)) lastCard.set(row, previous);
}

export function enterShelf(from: Element, to: Element) {
  const row = to.closest(".poster-row");
  return row && !row.contains(from) && to.matches(card) ? remembered(row) : null;
}

export const shelf: Handler = ({ from, key, nearest, rail }) => {
  if ((key !== "ArrowLeft" && key !== "ArrowRight") || !from.matches(card)) return;
  const row = from.closest(".poster-row");
  if (!row) return;
  // Most shelves are a flat strip. Check the adjacent card before
  // measuring every poster. Wrapped cards and gaps use the full search.
  if (from.parentElement === row) {
    const forward = (key === "ArrowRight") !== (getComputedStyle(row).direction === "rtl");
    const adjacent = forward ? from.nextElementSibling : from.previousElementSibling;
    if (adjacent instanceof HTMLElement && adjacent.matches(card) && playable(adjacent) && nearest([adjacent]))
      return adjacent;
  }
  const next = nearest(cards(row).filter((el) => el !== from));
  return next ?? (key === "ArrowLeft" ? (rail() ?? "exit") : "handled");
};

// Up reaches All directly above, or from the last playable card in a short row.
export function shelfHeading(from: Element, to: Element, key: string, overlap: number, beyond: boolean) {
  if (!to.matches(".shelf .heading a")) return;
  if (key === "ArrowDown") return "skip";
  if (key !== "ArrowUp" || overlap > 0) return;
  const row = from.closest(".poster-row");
  return beyond && row && to.closest(".shelf")?.contains(row) && cards(row).at(-1) === from ? "prefer" : "skip";
}
