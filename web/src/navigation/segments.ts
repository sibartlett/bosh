import { shown } from "../ui/focusable";
import type { Handler } from "./direction";

export const segmentInput = "[data-nav-segments] input[type=radio]";
export const segments: Handler = ({ from, key, pad, rail }) => {
  if (!(from instanceof HTMLInputElement) || !from.matches(segmentInput)) return;
  if (key !== "ArrowLeft" && key !== "ArrowRight") return "exit";
  const group = from.closest("[data-nav-segments]")!;
  const choices = [...group.querySelectorAll<HTMLInputElement>("input[type=radio]:enabled")].filter(shown);
  const step = (key === "ArrowRight" ? 1 : -1) * (getComputedStyle(group).direction === "rtl" ? -1 : 1);
  const next = choices[choices.indexOf(from) + step];
  // A controller moves focus and A commits. Native radios commit on movement.
  if (!next && key === "ArrowLeft") return rail() ?? (pad ? "exit" : "native");
  return pad ? (next ?? "exit") : "native";
};
