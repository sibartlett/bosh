// Choices side by side (radios): Left and Right go along them as they're
// drawn, and past their ends as past any row's, never round to the other end
// as the browser's own keys do.
import { choiceBeside, isRadio, levelWith } from "./controls";
import { across, edge, outward, type Handler } from "./direction";
import { currentList, landOn } from "./rows";

export const segmentInput = "[data-nav-segments] input[type=radio]";
export const segments: Handler = ({ from, key, keyboard, rail }) => {
  if (!isRadio(from)) return;
  if (!across(key)) return from.matches(segmentInput) ? "exit" : undefined;
  // A desktop's own keys are the browser's, but toward the sidebar from the first.
  if (keyboard) return outward(key) && !choiceBeside(from, key) ? (rail() ?? "native") : "native";
  const next = choiceBeside(from, key);
  if (next) return next;
  // One above another: left as any control is.
  if (!choiceBeside(from, key === "ArrowRight" ? "ArrowLeft" : "ArrowRight")) return;
  const area = from.closest("dialog, [role=dialog], main");
  const beside = area && levelWith(from, key, area);
  if (beside && !beside.closest("[data-tv=list]")) return landOn(from, beside);
  // A page with columns of its own (a profile's limits) goes by distance, as from its other controls.
  if (from.closest("[data-nav-rows]")?.getAttribute("data-nav-rows") === "off") return;
  return area?.matches("main") ? edge(key, () => currentList() ?? rail()) : "handled";
};
