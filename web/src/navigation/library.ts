import { shown } from "../ui/focusable";
import type { Handler } from "./direction";
import { cards, remembered } from "./shelf";

export const library: Handler = ({ from, key, nearest, rail }) => {
  const strip = from.closest(".library-sections");
  const row = from.closest(".poster-row");
  if (strip && (key === "ArrowLeft" || key === "ArrowRight")) {
    const links = [...strip.querySelectorAll<HTMLAnchorElement>("a[href]")].filter((el) => el !== from && shown(el));
    return nearest(links) ?? (key === "ArrowLeft" ? (rail() ?? "exit") : "handled");
  }
  if (!(strip && key === "ArrowDown") && !(row && key === "ArrowUp")) return;
  const main = from.closest("main");
  const tab = main?.querySelector<HTMLElement>(".library-sections [aria-current]");
  if (!main || !tab || !shown(tab)) return;
  // Ignore shelves that contain only placeholders or unavailable items.
  for (const shelf of main.querySelectorAll(".poster-row")) {
    const first = cards(shelf)[0];
    if (!first) continue;
    if (strip) return remembered(shelf) ?? first;
    return row === shelf ? tab : undefined;
  }
};
