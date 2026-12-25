// Past the last control that way: what's still out of sight there is
// scrolled to in steps, so it can be read, and nothing scrolls once it's
// all been seen. Back the other way, the control read from comes into
// sight again before focus moves on from it.
import { drawnScale, topOfPage } from "../ui/focusable";
import { across, type Handler } from "./direction";

// A panel over the page (the player's details, its queue) too: what's read in it is its own.
const overlays = "dialog, [role=dialog], [data-tv=panel]";

/** One press's share of a box `height` tall. */
const step = (height: number) => Math.min(height * 0.4, 120);

const scrolls = (box: Element) => /auto|scroll/.test(getComputedStyle(box).overflowY);

/**
 * Whether anything written or drawn in `el` lies past `edge`. A page's box
 * says nothing: it fills the window, and on a TV more. Last first (or first
 * first), and only into what crosses the edge, so it's found or ruled out soon.
 */
function past(el: Element, edge: number, down: boolean): boolean {
  const r = el.getBoundingClientRect();
  const sized = r.width > 1 && r.height > 1;
  const crosses = down ? r.bottom > edge + 1 : r.top < edge - 1;
  if (sized && !crosses) return false;
  const drawn = !el.childElementCount || [...el.childNodes].some((n) => n.nodeType === 3 && n.nodeValue?.trim());
  if (drawn) return sized && getComputedStyle(el).visibility !== "hidden";
  const inside = [...el.children];
  if (down) inside.reverse();
  return inside.some((child) => past(child, edge, down));
}

/** Scrolls a box that stays put beside the page no further than shows from `top` to the end of `el`, with room for a ring, or `under` it. */
export function scrollBox(box: HTMLElement, el: Element, top = el, under = 12) {
  const edges = box.getBoundingClientRect();
  const scale = drawnScale(box);
  const above = (top.getBoundingClientRect().top - edges.top) / scale - 12;
  const below = (el.getBoundingClientRect().bottom - edges.bottom) / scale + under;
  box.scrollTop += Math.min(0, above) || Math.max(0, below);
}

/** Scrolls a page's list of areas to `link`: with its group's name above a group's first, some of the next one under it, and to the list's own ends from its first and last. */
export function showInAreaList(link: HTMLElement) {
  const list = link.closest<HTMLElement>("[data-tv=list]");
  if (!list) return;
  const links = list.querySelectorAll("a");
  if (link === links[0]) list.scrollTop = 0;
  else if (link === links[links.length - 1]) list.scrollTop = list.scrollHeight;
  else {
    const group = link.closest("ul");
    const name = group?.querySelector("a") === link ? group.previousElementSibling : null;
    scrollBox(list, link, name ?? link, parseFloat(getComputedStyle(list).paddingBottom) || 12);
  }
}

// What had focus as the page last scrolled past its controls.
let readFrom: Element | null = null;

/**
 * Scrolls a step from `el`: the box holding it that still can, in its open
 * dialog or its page, else the page. Scrolled here, not by the browser,
 * which would change a radio's or a slider's value with the same key.
 * Whether anything scrolled.
 */
export function scrollStep(el: Element, key: string) {
  if (across(key)) return false;
  const down = key === "ArrowDown";
  const by = (height: number) => ({ top: (down ? 1 : -1) * step(height) });
  // The sidebar and a page's list have nothing to read past their last link.
  // From the bar at the top there's the page, one with nothing to focus.
  const bar = el.closest("[data-tv=bar]") && document.querySelector("main");
  const top = el.closest(overlays) ?? bar ?? (el.closest("[data-tv]") ? null : el.closest("main"));
  const canScroll = (box: Element) =>
    box.scrollHeight > box.clientHeight + 1 &&
    scrolls(box) &&
    (down ? box.scrollTop + box.clientHeight < box.scrollHeight - 1 : box.scrollTop > 0);
  // The window's own part, where the page's styles may say nothing of scrolling.
  const page = document.documentElement;
  const more = down ? window.scrollY + window.innerHeight < page.scrollHeight - 1 : window.scrollY > 0;
  let box: Element | null = el;
  while (box && top?.contains(box) && !canScroll(box)) box = box.parentElement;
  if (box && top?.contains(box)) box.scrollBy(by(box.clientHeight));
  else if (more && top?.matches("main") && past(top, down ? window.innerHeight : topOfPage(), down))
    window.scrollBy(by(window.innerHeight));
  else return false;
  readFrom = el;
  return true;
}

/** Whether any of `el` that way is out of sight: past the window, a box that scrolls it, or what stays over a dialog's end. */
export function outOfSight(el: Element, down: boolean) {
  const r = el.getBoundingClientRect();
  const kept = el.closest(overlays)?.querySelector(down ? ".dialog-save" : ".dialog-head");
  if (kept && !kept.contains(el)) {
    const k = kept.getBoundingClientRect();
    if (down ? r.bottom > k.top + 1 : r.top < k.bottom - 1) return true;
  }
  for (let box = el.parentElement; box && !box.matches("body"); box = box.parentElement) {
    if (!scrolls(box)) continue;
    const b = box.getBoundingClientRect();
    if (down ? r.bottom > b.bottom + 1 : r.top < b.top - 1) return true;
  }
  if (el.closest(overlays)) return false;
  return down ? r.bottom > window.innerHeight + 1 : r.top < topOfPage() - 1;
}

/** Back toward the control reading began from, scrolled out of sight since. */
export const readBack = (from: Element, key: string) =>
  from === readFrom && !across(key) && outOfSight(from, key === "ArrowDown") && scrollStep(from, key);
export const reading: Handler = ({ from, key }) => (readBack(from, key) ? "handled" : undefined);
