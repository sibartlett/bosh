import { shown } from "../ui/focusable";
import { across, edge, type Handler } from "./direction";
import { cards, remembered } from "./shelf";

export const library: Handler = ({ from, key, nearest, rail }) => {
  const strip = from.closest(".library-sections");
  const row = from.closest(".poster-row");
  if (strip && across(key)) {
    const links = [...strip.querySelectorAll<HTMLAnchorElement>("a[href]")].filter((el) => el !== from && shown(el));
    return nearest(links) ?? edge(key, rail);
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
    if (row !== shelf) return;
    // A shelf's own link (All, View collection) comes first from the cards
    // that reach it: the one below it, and a short row's last.
    const link = shelf.closest(".shelf")?.querySelector<HTMLElement>(".heading a");
    return (link && shown(link) ? nearest([link]) : null) ?? tab;
  }
};
