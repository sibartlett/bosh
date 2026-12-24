import { drawnScale, shown, focusable } from "../ui/focusable";
import { across, edge, forward as toward, type Handler } from "./direction";
import type { EntryHandler } from "./enter";

// A poster, a Continue Watching card, or a face in a work's Cast & crew.
const card = ".entry,.resume-card,.face";
/** An unavailable title is a stop as well: its page, or pressing it, says why it can't play, and it can be removed. */
export const stops = (el: HTMLElement) => el.matches(focusable) && !el.matches(":disabled") && shown(el);
export const playable = (el: HTMLElement) => !el.matches("[aria-disabled=true]");

/** The shelf's row of cards it's in: it scrolls sideways by itself. */
export const shelfRow = (el: Element) => el.closest(".poster-row");

/** Scrolls a shelf sideways, and nothing else, until `card` shows: `toStart`, as its first. */
export function showInShelf(card: HTMLElement, toStart: boolean) {
  const row = shelfRow(card);
  if (!(row instanceof HTMLElement)) return;
  const scale = drawnScale(row);
  const style = getComputedStyle(row);
  const inset = parseFloat(style.paddingInlineStart) || 0;
  const at = card.getBoundingClientRect();
  const box = row.getBoundingClientRect();
  const left = (at.left - box.left) / scale - inset;
  const right = (at.right - box.right) / scale + inset;
  const by = toStart ? (style.direction === "rtl" ? right : left) : Math.min(0, left) || Math.max(0, right);
  if (by) row.scrollBy({ left: by, behavior: "instant" });
}

export function cards(row: Element) {
  return [...row.querySelectorAll<HTMLElement>(card)].filter(stops);
}

// The row owns its last stop. Removing a row discards its memory.
const lastCard = new WeakMap<Element, HTMLElement>();

export function remembered(row: Element | null | undefined) {
  if (!row) return null;
  const card = lastCard.get(row);
  return card && row.contains(card) && stops(card) ? card : null;
}

export function rememberCard(previous: Element | null) {
  const row = previous && shelfRow(previous);
  if (row && previous instanceof HTMLElement && previous.matches(card)) lastCard.set(row, previous);
}

/** Up or down into a shelf: the last card visited there. */
export const shelfEntry: EntryHandler = ({ from, found, key, among }) => {
  const row = across(key) ? null : shelfRow(found);
  if (!row || row.contains(from) || !found.matches(card)) return;
  const saved = remembered(row);
  return saved && among.includes(saved) ? saved : undefined;
};

export const shelf: Handler = ({ from, key, nearest, rail }) => {
  if (!across(key) || !from.matches(card)) return;
  const row = shelfRow(from);
  if (!row) return;
  // Desktop posters and Continue Watching wrap the link with secondary
  // actions. Check the neighboring slot before measuring the whole row.
  const slot = from.closest(".poster-row > *");
  if (slot && (slot === from || slot.matches(".card, .resume-item"))) {
    const forward = toward(row, key);
    const sibling = forward ? slot.nextElementSibling : slot.previousElementSibling;
    const adjacent = sibling?.matches(card) ? sibling : sibling?.querySelector(`:scope > :is(${card})`);
    if (adjacent instanceof HTMLElement && stops(adjacent) && nearest([adjacent])) return adjacent;
  }
  const next = nearest(cards(row).filter((el) => el !== from));
  return next ?? edge(key, rail);
};

// Up reaches All directly above, or from the last card that's a stop in a short row.
export function shelfHeading(from: Element, to: Element, key: string, overlap: number) {
  if (!to.matches(".shelf .heading a")) return;
  if (key === "ArrowDown") return "skip";
  if (key !== "ArrowUp" || overlap > 0) return;
  const row = shelfRow(from);
  const at = from.getBoundingClientRect();
  const link = to.getBoundingClientRect();
  const beyond = row && (toward(row, "ArrowRight") ? link.left >= at.right : link.right <= at.left);
  return beyond && to.closest(".shelf")?.contains(row) && cards(row).at(-1) === from ? "prefer" : "skip";
}
