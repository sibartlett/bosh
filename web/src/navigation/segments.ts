import { shown } from "../ui/focusable";
import { across, forward, outward, type Handler } from "./direction";

export const segmentInput = "[data-nav-segments] input[type=radio]";
export const segments: Handler = ({ from, key, pad, rail }) => {
  if (!(from instanceof HTMLInputElement) || !from.matches(segmentInput)) return;
  if (!across(key)) return "exit";
  const group = from.closest("[data-nav-segments]")!;
  const choices = [...group.querySelectorAll<HTMLInputElement>("input[type=radio]:enabled")].filter(shown);
  const next = choices[choices.indexOf(from) + (forward(group, key) ? 1 : -1)];
  // A controller moves focus and A commits. Native radios commit on movement.
  if (!next && outward(key)) return rail() ?? (pad ? "exit" : "native");
  return pad ? (next ?? "exit") : "native";
};
