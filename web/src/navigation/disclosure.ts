import { focusable, shown } from "../ui/focusable";
import type { Handler } from "./direction";
import { rowsArea, usable } from "./rows";
import { outOfSight, scrollStep } from "./scroll";

/** What a disclosure has opened, below it on the page: not a menu or a panel over it. */
function contents(from: Element) {
  if (from.matches("details[open] > summary")) return from.parentElement;
  if (from.getAttribute("aria-expanded") !== "true") return null;
  const opened = document.getElementById(from.getAttribute("aria-controls") ?? "");
  const below = opened && from.compareDocumentPosition(opened) & Node.DOCUMENT_POSITION_FOLLOWING;
  return below && !opened.matches("dialog, [role=dialog], [data-tv]") && shown(opened) ? opened : null;
}

/**
 * Down from an open disclosure goes into what it opened before passing it.
 * With nothing to focus there (a table, a paragraph), it scrolls until its
 * end is in sight.
 */
export const disclosure: Handler = ({ from, key, nearest }) => {
  const opened = key === "ArrowDown" && contents(from);
  if (!opened) return;
  const stop = (el: HTMLElement) => el !== from && usable(el);
  const inside = [...opened.querySelectorAll<HTMLElement>(focusable)];
  if (inside.some(stop)) {
    // Rows already take what's opened in turn.
    return rowsArea(from) ? undefined : (nearest(inside.filter(stop)) ?? undefined);
  }
  return outOfSight(opened, true) && scrollStep(from, key) ? "handled" : undefined;
};
