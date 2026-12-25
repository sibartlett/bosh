import { focusable, shown } from "../ui/focusable";
import { fieldOwns } from "./fields";
import { commit } from "./menus";
import { across, forward, outward, type Direction } from "./direction";

export const isRadio = (el: Element): el is HTMLInputElement => el instanceof HTMLInputElement && el.type === "radio";

/** Whether both are choices of one set. */
export const sameSet = (a: Element, b: Element) => isRadio(a) && isRadio(b) && a.name === b.name && a.form === b.form;

/** The nearest control level with `from` that way, in `area`. */
export function levelWith(from: Element, key: string, area: ParentNode) {
  const c = from.getBoundingClientRect();
  let next: HTMLElement | undefined;
  let nearest = Infinity;
  for (const el of area.querySelectorAll<HTMLElement>(focusable)) {
    if (el === from || !shown(el) || el.closest("[data-nav-skip]")) continue;
    const r = el.getBoundingClientRect();
    if (Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top) <= Math.min(r.height, c.height) / 2) continue;
    const away = key === "ArrowRight" ? r.left - c.right : c.left - r.right;
    if (away < -4 || away >= nearest) continue;
    [next, nearest] = [el, away];
  }
  return next;
}

/** The next choice of `from`'s set that way, drawn beside it with nothing else to stop at between them. */
export function choiceBeside(from: Element, key: string) {
  const next = levelWith(from, key, from.closest("fieldset, [role=radiogroup]") ?? document);
  return next && sameSet(from, next) ? next : undefined;
}

// Browser controls need an explicit value change for synthetic keys.
// A custom widget receives the original key once, through its own handler.
export function controlDirection(el: Element, key: string, pad: boolean): Direction {
  if (fieldOwns(el, key, pad)) return pad ? "handled" : "native";
  if (el.closest("[data-tv-arrows]") && !outward(key)) return "native";
  if (!across(key)) return "exit";
  if (el.closest("[role=tablist]")) return "native";
  // Choices side by side are gone along as they're drawn. At their ends, and
  // from those one above another, the arrow leaves as it does any control:
  // the browser's own keys would go round to the first.
  if (isRadio(el)) return choiceBeside(el, key) ?? "exit";
  if (!el.matches("[role=slider],input[type=range]")) return "exit";
  if (!pad) return "native";
  const increase = forward(el, key);
  if (el instanceof HTMLInputElement && el.type === "range") {
    const before = el.value;
    if (increase) el.stepUp();
    else el.stepDown();
    if (el.value === before) return "exit";
    commit(el);
    return "handled";
  }
  const value = Number(el.getAttribute("aria-valuenow") ?? NaN);
  const bound = Number(el.getAttribute(increase ? "aria-valuemax" : "aria-valuemin") ?? NaN);
  return (increase ? value >= bound : value <= bound) ? "exit" : "native";
}
