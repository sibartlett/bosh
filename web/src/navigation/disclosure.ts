import { focusable, shown } from "../ui/focusable";
import type { Handler } from "./direction";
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
 * end is in sight, and Up goes back the way it came.
 */
export const disclosure: Handler = ({ from, key, nearest }) => {
  const down = key === "ArrowDown";
  if (!down && key !== "ArrowUp") return;
  const opened = contents(from);
  if (!opened) return;
  const stops = [...opened.querySelectorAll<HTMLElement>(focusable)].filter((el) => el !== from && shown(el));
  // A form's rows (rows.ts) already take what's opened in turn.
  if (stops.length) return down && !from.closest("[data-nav-rows]") ? (nearest(stops) ?? undefined) : undefined;
  return outOfSight(down ? opened : from, down) && scrollStep(from, key) ? "handled" : undefined;
};
