// Forms and lists of settings (`[data-nav-rows]`): controls are met in the
// rows they're drawn in. Up and Down go to the row above or below, Left
// and Right along the row, so every control can be reached and none is
// passed over, whatever the distances between them.
import { focusable, level, shown } from "../ui/focusable";
import { controlDirection, isRadio } from "./controls";
import { across, outward, type Handler } from "./direction";
import { enter } from "./enter";
import { scrollStep } from "./scroll";

/** One that can take focus and be used now. */
export const usable = (el: HTMLElement) => !el.matches(":disabled, [aria-disabled=true]") && shown(el);

/** The area you're in, in the list of areas beside a page. */
export function currentList() {
  const link = document.querySelector<HTMLElement>("[data-tv=list] a[aria-current]");
  return link && usable(link) ? link : undefined;
}

/** Into tabs or a set of choices: the one that's current, not the nearest. */
export function currentOf<T extends HTMLElement | undefined>(start: T): T | HTMLElement {
  const group = start?.matches("nav a, input[type=radio]") && start.closest("nav, [role=radiogroup], fieldset");
  if (!group) return start;
  // A radio's own set, by its name: a fieldset can hold several.
  const own =
    start instanceof HTMLInputElement
      ? `input[type=radio][name="${CSS.escape(start.name)}"]:checked`
      : "a[aria-current]";
  return [...group.querySelectorAll<HTMLElement>(own)].find(usable) || start;
}

/** Sideways or down into a set of choices `from` isn't one of: its current one. */
export const landOn = (from: Element, to: HTMLElement) =>
  to.closest("nav, [role=radiogroup], fieldset")?.contains(from) ? to : currentOf(to);

const clips = (value: string) => value === "auto" || value === "scroll" || value === "hidden";

/**
 * Whether a scrolling box el sits in, and from doesn't, has it out of view.
 * `boxes` remembers each box's edges (none for one that doesn't clip) while
 * many controls are asked about at once.
 */
export function scrolledAway(from: Element, el: Element, boxes = new Map<Element, DOMRect | null>()) {
  const r = el.getBoundingClientRect();
  for (let box = el.parentElement; box && !box.matches("main, dialog, body"); box = box.parentElement) {
    if (box.contains(from)) return false;
    let b = boxes.get(box);
    if (b === undefined) {
      const style = box.matches(".poster-row") ? undefined : getComputedStyle(box);
      b = !style || clips(style.overflowX) || clips(style.overflowY) ? box.getBoundingClientRect() : null;
      boxes.set(box, b);
    }
    if (!b || !b.width || !b.height) continue;
    if (r.right <= b.left || r.left >= b.right || r.bottom <= b.top || r.top >= b.bottom) return true;
  }
  return false;
}

type Box = { el: HTMLElement; r: DOMRect; drawn: Element | null; stays: number };

/** A dialog's title and its foot stay in view, over what scrolls: its first row and its last, wherever it has scrolled. */
const stays = (el: Element) => (el.closest(".dialog-head") ? -1 : el.closest(".dialog-save, .lv-rule-foot") ? 1 : 0);

function rowsOf(area: Element, from: Element): Box[][] {
  const clipping = new Map<Element, DOMRect | null>();
  const boxes = [...area.querySelectorAll<HTMLElement>(focusable)]
    .filter(
      (el) =>
        el === from || (el.closest("[data-nav-rows]") === area && usable(el) && !scrolledAway(from, el, clipping)),
    )
    // A scrolling box that can take focus isn't a stop of its own: what's in it is.
    .filter((el, _, all) => el === from || !all.some((other) => other !== el && el.contains(other)))
    .map((el) => ({ el, r: el.getBoundingClientRect(), drawn: el.closest("[data-nav-row]"), stays: stays(el) }))
    .sort((a, b) => a.stays - b.stays || a.r.top - b.r.top || a.r.left - b.r.left);
  const rows: Box[][] = [];
  for (const box of boxes) {
    // In the row it's marked as part of (a card whose controls sit at
    // different heights), else the one whose first control it mostly sits level with.
    const row = rows.find(([first]) => {
      if (box.stays !== first!.stays) return false;
      if (box.drawn || first!.drawn) return box.drawn === first!.drawn;
      return level(first!.r, box.r);
    });
    if (row) row.push(box);
    else rows.push([box]);
  }
  for (const row of rows) row.sort((a, b) => a.r.left - b.r.left || a.r.right - b.r.right);
  return rows.sort((a, b) => a[0]!.stays - b[0]!.stays || a[0]!.r.top - b[0]!.r.top);
}

// Up after Down returns to where Down began, and the other way round.
const cameFrom = new WeakMap<Element, { key: string; el: HTMLElement }>();
const opposite: Record<string, string> = { ArrowUp: "ArrowDown", ArrowDown: "ArrowUp" };

/** The part of the page `el` moves by rows in. "off" leaves one with columns of its own (a profile's limits) to distances. */
export function rowsArea(el: Element) {
  const area = el.closest("[data-nav-rows]");
  return area?.getAttribute("data-nav-rows") === "off" ? null : area;
}

export const rows: Handler = ({ from, key, pad, nearest, rail }) => {
  const area = rowsArea(from);
  if (!area || !(from instanceof HTMLElement)) return;
  const overlay = area.closest("dialog, [role=dialog]");
  // A question over a dialog (Discard changes?) isn't one of its rows: it moves by distance, among its own.
  const open = from.closest("dialog, [role=dialog]");
  if (open && open !== overlay) return;
  const all = rowsOf(area, from);
  // From a heading or a box that holds controls: into what's below it, or above.
  if (!from.matches(focusable) || all.some((row) => row.some((box) => box.el !== from && from.contains(box.el)))) {
    // A box of its own (Logs' lines) keeps the keys it takes; Left still reaches the list.
    if (from.matches(focusable)) {
      const own = controlDirection(from, key, pad);
      if (own !== "exit") return own;
    }
    if (across(key)) {
      // A page's heading (where focus goes when what it had is gone) finds the page's start, as anywhere.
      if (from.matches("h1")) return;
      return outward(key) && !overlay ? (currentList() ?? rail() ?? "handled") : "handled";
    }
    const top = from.getBoundingClientRect().top;
    const others = all.map((row) => row.filter((box) => box.el !== from)).filter((row) => row.length);
    const to =
      key === "ArrowDown"
        ? others.find((row) => row[0]!.r.top >= top - 1)
        : [...others].reverse().find((row) => row[0]!.r.bottom <= top + 1);
    if (to) return to[0]!.el;
    if (!overlay) return "exit";
    scrollStep(from, key);
    return "handled";
  }
  const at = all.findIndex((row) => row.some((box) => box.el === from));
  const row = all[at]!;
  const i = row.findIndex((box) => box.el === from);
  const next = across(key) ? row[i + (key === "ArrowRight" ? 1 : -1)]?.el : undefined;
  // Radios are met one by one, side by side or one above another.
  if (!isRadio(from)) {
    const own = controlDirection(from, key, pad);
    if (own !== "exit") return own;
  }
  if (across(key)) {
    if (next) return landOn(from, next);
    if (!outward(key) || overlay) return "handled";
    return currentList() ?? rail() ?? "handled";
  }
  const back = cameFrom.get(from);
  const to = all[at + (key === "ArrowDown" ? 1 : -1)];
  if (!to) {
    if (overlay) {
      scrollStep(from, key);
      return "handled";
    }
    // Below the last row there may be a part that keeps its own columns.
    if (key === "ArrowDown") return "exit";
    const bar = [...document.querySelectorAll<HTMLElement>("[data-tv=bar] :is(a[href], button, input)")].filter(shown);
    return nearest(bar) ?? "handled";
  }
  const c = from.getBoundingClientRect();
  const returned = back && back.key === opposite[key] && to.find((box) => box.el === back.el);
  // Else the one most in line, then the nearest.
  const score = ({ r }: Box) => {
    const overlap = Math.min(r.right, c.right) - Math.max(r.left, c.left);
    return overlap > 0 ? -overlap / Math.min(r.width, c.width) : Math.abs(r.left - c.left) + 1;
  };
  const found = (returned || to.reduce((best, box) => (score(box) < score(best) ? box : best))).el;
  let target = returned ? found : landOn(from, found);
  target = enter({ from, found: target, key, among: to.map((box) => box.el) }) ?? target;
  cameFrom.set(target, { key, el: from });
  return target;
};
