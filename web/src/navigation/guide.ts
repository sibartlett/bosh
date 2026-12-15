import { shown } from "../ui/focusable";
import type { Handler } from "./direction";

export const guidePanel = (el: Element) => el.closest("[data-lv-guide]");

// The virtualized guide owns channels and time. Only Up from the first
// channel returns to the page, regardless of which rows are mounted.
export const guide: Handler = ({ from, key }) => {
  if (!guidePanel(from) || !from.matches("[data-key]")) return;
  return key === "ArrowUp" && from.closest('[role=row][aria-rowindex="1"]') ? "exit" : "native";
};

export function enterGuide(from: Element, found: HTMLElement, key: string) {
  if (key !== "ArrowDown" || guidePanel(from)) return;
  const stop = guidePanel(found)?.querySelector<HTMLElement>("[data-key][tabindex='0']");
  if (stop && shown(stop)) return stop;
}
