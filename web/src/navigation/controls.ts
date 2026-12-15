import { fieldOwns } from "./fields";
import { adjustSelect } from "./menus";
import type { Direction } from "./direction";

// Browser controls need an explicit value change for synthetic keys.
// A custom widget receives the original key once, through its own handler.
export function controlDirection(el: Element, key: string, pad: boolean): Direction {
  if (fieldOwns(el, key, pad)) return pad ? "handled" : "native";
  if (el.closest("[data-tv-arrows]") && key !== "ArrowLeft") return "native";
  if (key !== "ArrowLeft" && key !== "ArrowRight") return "exit";
  if (el.closest("[role=tablist]")) return "native";
  if (!pad && el.matches("input[type=radio], [role=radiogroup] *")) return "native";
  if (el instanceof HTMLSelectElement && pad)
    return adjustSelect(el, key === "ArrowRight" ? 1 : -1) ? "handled" : "exit";
  if (!el.matches("[role=slider],input[type=range]")) return "exit";
  if (!pad) return "native";
  const increase = (key === "ArrowRight") !== (getComputedStyle(el).direction === "rtl");
  if (el instanceof HTMLInputElement && el.type === "range") {
    const before = el.value;
    if (increase) el.stepUp();
    else el.stepDown();
    if (el.value === before) return "exit";
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    return "handled";
  }
  const value = Number(el.getAttribute("aria-valuenow") ?? NaN);
  const bound = Number(el.getAttribute(increase ? "aria-valuemax" : "aria-valuemin") ?? NaN);
  return (increase ? value >= bound : value <= bound) ? "exit" : "native";
}
