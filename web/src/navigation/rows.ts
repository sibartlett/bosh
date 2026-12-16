// Forms and lists of settings (`[data-nav-rows]`): controls are met in the
// rows they're drawn in. Up and Down go to the row above or below, Left
// and Right along the row, so every control can be reached and none is
// passed over, whatever the distances between them.
import { focusable, shown } from "../ui/focusable";
import { controlDirection } from "./controls";
import { across, forward, type Handler } from "./direction";
import { segmentInput } from "./segments";

const usable = (el: HTMLElement) => !el.matches(":disabled, [aria-disabled=true]") && shown(el);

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

/**
 * Past an open dialog's first or last control: a box holding el that can
 * still scroll that way takes a step, so what's below the controls can be
 * read. Scrolled here, not by the browser, which would change a radio's or
 * a slider's value with the same key. Whether it scrolled.
 */
export function scrollOverlay(el: Element, key: string) {
  if (key !== "ArrowUp" && key !== "ArrowDown") return false;
  const top = el.closest("dialog, [role=dialog], .p-queue");
  for (let box = el.parentElement; box && top?.contains(box); box = box.parentElement) {
    if (box.scrollHeight <= box.clientHeight + 1) continue;
    const { overflowY } = getComputedStyle(box);
    if (overflowY !== "auto" && overflowY !== "scroll") continue;
    const down = key === "ArrowDown";
    if (down ? box.scrollTop + box.clientHeight >= box.scrollHeight - 1 : box.scrollTop <= 0) continue;
    box.scrollBy({ top: (down ? 1 : -1) * Math.min(box.clientHeight * 0.4, 120) });
    return true;
  }
  return false;
}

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

type Box = { el: HTMLElement; r: DOMRect; drawn: Element | null };

function rowsOf(area: Element, from: Element): Box[][] {
  const clipping = new Map<Element, DOMRect | null>();
  const boxes = [...area.querySelectorAll<HTMLElement>(focusable)]
    .filter(
      (el) =>
        el === from || (el.closest("[data-nav-rows]") === area && usable(el) && !scrolledAway(from, el, clipping)),
    )
    // A scrolling box that can take focus isn't a stop of its own: what's in it is.
    .filter((el, _, all) => el === from || !all.some((other) => other !== el && el.contains(other)))
    .map((el) => ({ el, r: el.getBoundingClientRect(), drawn: el.closest("[data-nav-row]") }))
    .sort((a, b) => a.r.top - b.r.top || a.r.left - b.r.left);
  const rows: Box[][] = [];
  for (const box of boxes) {
    // In the row it's marked as part of (a card whose controls sit at
    // different heights), else the one whose first control it mostly sits level with.
    const row = rows.find(([first]) => {
      if (box.drawn || first!.drawn) return box.drawn === first!.drawn;
      const overlap = Math.min(first!.r.bottom, box.r.bottom) - Math.max(first!.r.top, box.r.top);
      return overlap > Math.min(first!.r.height, box.r.height) / 2;
    });
    if (row) row.push(box);
    else rows.push([box]);
  }
  for (const row of rows) row.sort((a, b) => a.r.left - b.r.left || a.r.right - b.r.right);
  return rows.sort((a, b) => a[0]!.r.top - b[0]!.r.top);
}

// Up after Down returns to where Down began, and the other way round.
const cameFrom = new WeakMap<Element, { key: string; el: HTMLElement }>();
const opposite: Record<string, string> = { ArrowUp: "ArrowDown", ArrowDown: "ArrowUp" };

const radio = (el: Element): el is HTMLInputElement => el instanceof HTMLInputElement && el.type === "radio";

export const rows: Handler = ({ from, key, pad, nearest, rail }) => {
  const area = from.closest("[data-nav-rows]");
  // "off" leaves a part with columns of its own (a profile's limits) to distances.
  if (!area || area.getAttribute("data-nav-rows") === "off" || !(from instanceof HTMLElement)) return;
  // A segmented control's own handler takes Left and Right.
  if (across(key) && from.matches(segmentInput)) return;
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
      return key === "ArrowLeft" && !overlay ? (currentList() ?? rail() ?? "handled") : "handled";
    }
    const top = from.getBoundingClientRect().top;
    const others = all.map((row) => row.filter((box) => box.el !== from)).filter((row) => row.length);
    const to =
      key === "ArrowDown"
        ? others.find((row) => row[0]!.r.top >= top - 1)
        : [...others].reverse().find((row) => row[0]!.r.bottom <= top + 1);
    if (to) return to[0]!.el;
    if (!overlay) return "exit";
    scrollOverlay(from, key);
    return "handled";
  }
  const at = all.findIndex((row) => row.some((box) => box.el === from));
  const row = all[at]!;
  const i = row.findIndex((box) => box.el === from);
  const next = across(key) ? row[i + (forward(area, key) ? 1 : -1)]?.el : undefined;
  // Radios side by side keep Left and Right. One above another are left
  // with them, as any other control is: OK chooses.
  const beside = radio(from) && next && radio(next) && next.name === from.name;
  if (!radio(from) || beside) {
    const own = controlDirection(from, key, pad);
    if (own !== "exit") return own;
  }
  if (across(key)) {
    if (next) return next;
    if (key !== "ArrowLeft" || overlay) return "handled";
    return currentList() ?? rail() ?? "handled";
  }
  const back = cameFrom.get(from);
  const to = all[at + (key === "ArrowDown" ? 1 : -1)];
  if (!to) {
    if (overlay) {
      scrollOverlay(from, key);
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
  let target = (returned || to.reduce((best, box) => (score(box) < score(best) ? box : best))).el;
  if (!returned && !target.closest("nav, [role=radiogroup], fieldset")?.contains(from)) target = currentOf(target);
  cameFrom.set(target, { key, el: from });
  return target;
};
