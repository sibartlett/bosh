// Forms and lists of settings (`[data-nav-rows]`): controls are met in the
// rows they're drawn in. Up and Down go to the row above or below, Left
// and Right along the row, so every control can be reached and none is
// passed over, whatever the distances between them.
import { focusable, shown } from "../ui/focusable";
import { controlDirection } from "./controls";
import { across, forward, type Handler } from "./direction";
import { segmentInput } from "./segments";

/** Whether a scrolling box el sits in, and from doesn't, has it out of view. */
export function scrolledAway(from: Element, el: Element) {
  const r = el.getBoundingClientRect();
  for (let box = el.parentElement; box && !box.matches("main, dialog, body"); box = box.parentElement) {
    if (box.contains(from)) return false;
    if (!box.matches(".poster-row")) {
      const style = getComputedStyle(box);
      const clips = (value: string) => value === "auto" || value === "scroll" || value === "hidden";
      if (!clips(style.overflowX) && !clips(style.overflowY)) continue;
    }
    const b = box.getBoundingClientRect();
    if (!b.width || !b.height) continue;
    if (r.right <= b.left || r.left >= b.right || r.bottom <= b.top || r.top >= b.bottom) return true;
  }
  return false;
}

type Box = { el: HTMLElement; r: DOMRect };

function rowsOf(area: Element, from: Element): Box[][] {
  const boxes = [...area.querySelectorAll<HTMLElement>(focusable)]
    .filter(
      (el) =>
        el === from ||
        (!el.matches(":disabled, [aria-disabled=true]") &&
          el.closest("[data-nav-rows]") === area &&
          shown(el) &&
          !scrolledAway(from, el)),
    )
    // A scrolling box that can take focus isn't a stop of its own: what's in it is.
    .filter((el, _, all) => el === from || !all.some((other) => other !== el && el.contains(other)))
    .map((el) => ({ el, r: el.getBoundingClientRect() }))
    .sort((a, b) => a.r.top - b.r.top || a.r.left - b.r.left);
  const rows: Box[][] = [];
  const drawn = (box: Box) => box.el.closest("[data-nav-row]");
  for (const box of boxes) {
    // In the row it's marked as part of (a card whose controls sit at
    // different heights), else the one whose first control it mostly sits level with.
    const mine = drawn(box);
    const row = rows.find(([first]) => {
      const theirs = drawn(first!);
      if (mine || theirs) return mine === theirs;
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
  const all = rowsOf(area, from);
  // From a heading or a box that holds controls: into what's below it, or above.
  if (!from.matches(focusable) || all.some((row) => row.some((box) => box.el !== from && from.contains(box.el)))) {
    if (across(key)) return "handled";
    const top = from.getBoundingClientRect().top;
    const others = all.map((row) => row.filter((box) => box.el !== from)).filter((row) => row.length);
    const to =
      key === "ArrowDown"
        ? others.find((row) => row[0]!.r.top >= top - 1)
        : [...others].reverse().find((row) => row[0]!.r.bottom <= top + 1);
    return to?.[0]!.el ?? (overlay ? "handled" : "exit");
  }
  const at = all.findIndex((row) => row.some((box) => box.el === from));
  const row = all[at]!;
  const i = row.findIndex((box) => box.el === from);
  const next = across(key) ? row[i + (forward(area, key) ? 1 : -1)]?.el : undefined;
  // Radios side by side keep Left and Right. One above another are left
  // with them, as any other control is: OK chooses.
  const beside = radio(from) && next && radio(next) && next.name === from.name;
  // A controller's A opens a dropdown, so its Left and Right are free to move on.
  if (!(radio(from) && !beside) && !(pad && from instanceof HTMLSelectElement && across(key))) {
    const own = controlDirection(from, key, pad);
    if (own !== "exit") return own;
  }
  if (across(key)) {
    if (next) return next;
    if (key !== "ArrowLeft" || overlay) return "handled";
    const list = document.querySelector<HTMLElement>("[data-tv=list] a[aria-current]");
    return (list && shown(list) ? list : rail()) ?? "handled";
  }
  const back = cameFrom.get(from);
  const to = all[at + (key === "ArrowDown" ? 1 : -1)];
  if (!to) {
    if (overlay) return "handled";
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
  if (!returned) {
    // Into tabs or a set of choices: the one that's current, not the nearest.
    const group = target.closest("nav, [role=radiogroup], fieldset");
    const current =
      group && to.find(({ el }) => group.contains(el) && el.matches("[aria-current], input[type=radio]:checked"));
    if (current && !group.contains(from) && (radio(target) || target.matches("nav a"))) target = current.el;
  }
  cameFrom.set(target, { key, el: from });
  return target;
};
