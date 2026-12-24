import { focusable, remote, shown } from "../ui/focusable";
import { across, edge, outward, type Handler } from "./direction";
import { cards, playable, remembered, shelfRow } from "./shelf";
import { tools } from "./toolbar";

export function verticalJumpBar(el: Element) {
  return getComputedStyle(el).flexDirection === "column";
}

/** The alphabet fixed beside a library's posters, while it's shown there. */
export function besideGrid() {
  const bar = document.querySelector<HTMLElement>(".jump-alphabet");
  return bar && verticalJumpBar(bar) ? bar : null;
}

/** Where a jump bar is entered: the letter being read, else its Tab stop. */
export function jumpStop(bar: Element) {
  return (
    bar.querySelector<HTMLElement>("[aria-current]:enabled") ??
    bar.querySelector<HTMLElement>("button[tabindex='0']") ??
    undefined
  );
}

export const library: Handler = ({ from, key, nearest, rail }) => {
  const jumps = from.closest(".jump-bar");
  if (jumps && across(key) !== verticalJumpBar(jumps)) {
    // Past the first of a horizontal bar, the sidebar.
    const first = jumps.querySelector("button:enabled");
    return outward(key) && from === first ? edge(key, rail) : "native";
  }
  const strip = from.closest(".library-sections");
  const page = from.closest(".library");
  if (page && key === "ArrowDown") {
    if (strip) {
      const sort = page.querySelector<HTMLElement>(".library-sort select");
      if (sort && shown(sort)) return sort;
      const bar = page.querySelector("[data-nav-toolbar]");
      const first = bar && tools(bar)[0];
      if (first) return first;
      // A desktop's arrows would stop in Sort, when it's the only one: on past it.
      if (bar && !remote()) {
        const past = [...page.querySelectorAll<HTMLElement>(focusable)].filter(
          (el) => !strip.contains(el) && !bar.contains(el) && shown(el),
        );
        return nearest(past) ?? "handled";
      }
    }
    if (from.closest(".filter-tools") && !page.querySelector(".filter-panel:not([hidden]), .filter-chips")) {
      const bar = page.querySelector<HTMLElement>(".jump-bar");
      if (bar && !verticalJumpBar(bar)) return jumpStop(bar);
    }
  }
  const row = shelfRow(from);
  if (strip && across(key)) {
    const links = [...strip.querySelectorAll<HTMLAnchorElement>("a[href]")].filter((el) => el !== from && shown(el));
    return nearest(links) ?? edge(key, rail);
  }
  const link = !row && key === "ArrowUp" && from.matches(".shelf .heading a");
  if (!(strip && key === "ArrowDown") && !(row && key === "ArrowUp") && !link) return;
  const main = from.closest("main");
  const tab = main?.querySelector<HTMLElement>(".library-sections [aria-current]");
  if (!main || !tab || !shown(tab)) return;
  // Ignore shelves that contain only placeholders.
  for (const shelf of main.querySelectorAll(".poster-row")) {
    const all = cards(shelf);
    const first = all.find(playable) ?? all[0];
    if (!first) continue;
    if (strip) return remembered(shelf) ?? first;
    // The first shelf's own link (All, View collection) is one stop on the way up.
    if (link) return from.closest(".shelf")?.contains(shelf) ? tab : undefined;
    if (row !== shelf) return;
    // It comes first from the cards that reach it: the one below it, and a short row's last.
    const own = shelf.closest(".shelf")?.querySelector<HTMLElement>(".heading a");
    return (own && shown(own) ? nearest([own]) : null) ?? tab;
  }
};
