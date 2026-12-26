// TV browsers (Samsung's and LG's): a remote's arrows move focus to the
// nearest control that way, and Back closes a menu or goes back a page
// (DESIGN.md#focus-and-keyboard, "A TV's remote"; mockups/web/tv.js).
// The profile menu sets a browser preference. URL overrides and controllers
// apply to the tab. Styles are tv.css, under html.tv.
import { openPlayer, playerQueue, playerDirection } from "../navigation/player";
import { guidePanel } from "../navigation/guide";
import { controlDirection, sameSet } from "../navigation/controls";
import {
  editParts,
  fieldExit,
  forgetField,
  leaveWhenStuck,
  selecting,
  rememberField,
  rememberResult,
} from "../navigation/fields";
import { rememberCard, shelfHeading, shelfRow } from "../navigation/shelf";
import { enter } from "../navigation/enter";
import { markedStart, startRow } from "../navigation/start";
import { navigate } from "../navigation";
import { across, outward } from "../navigation/direction";
import { besideGrid } from "../navigation/library";
import { currentList, currentOf, scrolledAway } from "../navigation/rows";
import { readBack, scrollBox, scrollStep, showInAreaList } from "../navigation/scroll";
import { segmentInput } from "../navigation/segments";
import { useEffect, useSyncExternalStore } from "react";
import { useLocation } from "react-router";
import { drawnScale, focusable, shown, topOfPage } from "../ui/focusable";
import { showMenu } from "../ui/Menu";
import { matches, PHONE, prefersStill } from "../ui/media";
import { afterRestore, isRestoring } from "./scrollPlace";
import { activeMenu, dismissMenu, selectKey } from "../navigation/menus";
import "./tv.css";

const TV_KEY = "bosh-tv";
// Keep the current choice even when the browser refuses storage.
let turnedOff = false;

function savedLayout() {
  const asked = new URLSearchParams(globalThis.location?.search).get("tv");
  if (asked !== null) {
    const value = asked === "0" ? "0" : "1";
    try {
      sessionStorage.setItem(TV_KEY, value);
    } catch {
      // This page only.
    }
    return value;
  }
  try {
    const tab = sessionStorage.getItem(TV_KEY);
    if (tab !== null) return tab;
  } catch {
    // The browser preference may still be available.
  }
  try {
    return localStorage.getItem(TV_KEY);
  } catch {
    return null;
  }
}

/** Where the arrows can go: the open menu or dialog, else the page. */
function scope(): ParentNode {
  return activeMenu() ?? playerQueue() ?? document;
}

function candidates(from: Element | null): HTMLElement[] {
  // The skip link stays first in Tab order. Its clipped box would catch
  // Up from the first row before the remote can reach the top bar.
  // `data-nav-skip` is for the pointer and Tab: a shelf's paging buttons,
  // a card's ⋯.
  return [...scope().querySelectorAll<HTMLElement>(focusable)].filter(
    (el) => el !== from && !el.matches('a[href="#content"]') && !el.closest("[data-nav-skip]") && shown(el),
  );
}

type Part = "rail" | "bar" | "panel" | "list" | "page";

/**
 * The sidebar and the top bar stay put while the page scrolls under them,
 * so Up and Down keep to the part focus is in: the sidebar is reached
 * with Left, the top bar with Up from the top of the page. A panel over
 * the page (the player's details) keeps Up and Down to itself, too. So
 * does a list of a section's pages beside them (Settings' areas): Left
 * reaches it from the page, on the page you're in, and Right returns.
 */
function part(el: Element): Part {
  const name = el.closest("[data-tv=rail], [data-tv=bar], [data-tv=panel], [data-tv=list]")?.getAttribute("data-tv");
  return (name as Part | undefined) ?? "page";
}

function reachable(from: Element, key: string, all: HTMLElement[]): HTMLElement[][] {
  const here = part(from);
  const of = (...parts: Part[]) => all.filter((el) => parts.includes(part(el)));
  if (across(key)) {
    const out = outward(key);
    // Sideways never climbs into the top bar: Up from the top of the page does.
    // Along its own strip: the server's bar under the top bar never climbs into it.
    if (here === "bar") {
      const strip = from.closest("[data-tv=bar]");
      return [all.filter((el) => strip?.contains(el)), out ? of("rail") : []];
    }
    if (here === "panel") return [all];
    if (out) return here === "page" ? [of("page", "list", "rail")] : [of("rail")];
    return here === "rail" ? [of("list", "page", "panel")] : [of("page", "panel")];
  }
  if (here === "panel") return [of(here)];
  // The server's own bar under the top bar (a newer version, out of reach) is the bar's too.
  if (here === "bar") return key === "ArrowUp" ? [of("bar")] : [of("bar"), of("page"), of("list")];
  if (key !== "ArrowUp") return [of(here)];
  // Up meets the server's bar under the top bar first, while one shows.
  const top = document.querySelector("[data-tv=bar]");
  return [of(here), of("bar").filter((el) => !top?.contains(el)), of("bar")];
}

// Right from the expanded rail returns to the item it covered.
let railReturn: HTMLElement | null = null;
// And from a list of areas, to the control Left came from.
let listReturn: HTMLElement | null = null;
/** Finds, in the page now shown, the control to keep focus on; none for the page's own start. */
type Landing = (main: Element) => HTMLElement | undefined;
// Set by where focus last was, for when choosing there changes the page
// under it. From anywhere but the page itself: the area you're in, in the
// list beside it.
let landing: Landing = currentList;

/** Where focus stays once `here` changes the page: on the area, tab or choice it is. */
function landingFrom(here: Element): Landing {
  const inPage = !here.closest("[data-tv=list]") && !!here.closest("main");
  let same: Landing | undefined;
  if (here instanceof HTMLInputElement && here.type === "radio" && here.name) {
    const { name } = here;
    same = (main) =>
      [...main.querySelectorAll<HTMLInputElement>("input[type=radio]:checked")].find(
        (el) => el.name === name && available(el),
      );
  } else if (inPage && here.closest("main nav")) {
    // Only the page a tab chose keeps focus on its tab, not one Back returned to.
    const href = here.getAttribute("href");
    same = (main) => {
      const tabs = main.querySelectorAll<HTMLElement>("nav:not([data-tv=list]) a[aria-current=page]");
      const current = [...tabs].find(available);
      return current?.getAttribute("href") === href ? current : undefined;
    };
  }
  return (main) => (inPage ? undefined : currentList()) ?? same?.(main);
}

/** Forgets where focus was, as a new session of arrows would. */
function forgetPlace() {
  railReturn = listReturn = null;
  landing = currentList;
  following?.();
  standIn = null;
}
/**
 * The nearest target that way, preferring ones in line with focus. Into
 * the sidebar from the page, focus lands where you are, not on whatever
 * sits level with focus.
 */
function nearest(from: Element, key: string, skipped = new Set<HTMLElement>()): HTMLElement | null {
  // The alphabet beside a library's posters is reached with Right (or Tab),
  // never by going up or down among them.
  const out = outward(key);
  const into = across(key) && !out;
  const letters = into ? null : besideGrid();
  const beside = letters?.contains(from) ? null : letters;
  const all = candidates(from).filter((el) => !skipped.has(el) && !el.closest(".rail-head") && !beside?.contains(el));
  if (into && part(from) === "rail") {
    // Back to the item the sidebar covered. Without one that can still take
    // focus (a card's Remove hides with its card): the list beside the
    // page, else where the page starts, never whatever is level.
    const back = railReturn && all.includes(railReturn) ? currentOf(railReturn) : (currentList() ?? pageStart());
    if (back && all.includes(back)) return back;
  }
  // Down from the top bar, beside a list of areas: the area you're in, not the page's first field.
  if (key === "ArrowDown" && part(from) === "bar") {
    const list = currentList();
    const below = from.getBoundingClientRect().bottom;
    const strip = all.some((el) => part(el) === "bar" && el.getBoundingClientRect().top >= below);
    if (list && !strip && all.includes(list)) return list;
  }
  const vertical = key === "ArrowUp" || key === "ArrowDown";
  // The sidebar is one column. Its list scrolls under the foot, so what's drawn nearest isn't always what's next.
  if (vertical && part(from) === "rail") {
    const way = key === "ArrowDown" ? Node.DOCUMENT_POSITION_FOLLOWING : Node.DOCUMENT_POSITION_PRECEDING;
    const ahead = all.filter((el) => part(el) === "rail" && from.compareDocumentPosition(el) & way);
    return ahead.at(key === "ArrowDown" ? 0 : -1) ?? null;
  }
  for (const set of reachable(from, key, all)) {
    let found = closest(from, key, set);
    // Never onto what a shelf or a list has scrolled out of view.
    // Nor sideways onto a part of the page that isn't in sight.
    const unseen = (el: HTMLElement) => {
      if (vertical || part(el) !== "page") return false;
      const r = el.getBoundingClientRect();
      return r.bottom <= 0 || r.top >= window.innerHeight;
    };
    for (let rest = set; found && (scrolledAway(from, found) || unseen(found)); found = closest(from, key, rest)) {
      const hidden = found;
      rest = rest.filter((el) => el !== hidden);
    }
    if (!found) continue;
    const entered = enter({ from, found, key, among: set });
    if (entered) return entered;
    const to = part(found);
    if (out && part(from) !== to && (to === "rail" || to === "list")) {
      const here = document.querySelector<HTMLElement>(`[data-tv=${to}] [aria-current]`);
      return here && all.includes(here) ? here : found;
    }
    // Right from the list goes to the page's start, not whatever is level.
    if (into && part(from) === "list" && to === "page") {
      const start = listReturn && all.includes(listReturn) ? currentOf(listReturn) : pageStart();
      return start && all.includes(start) ? start : found;
    }
    return found;
  }
  return null;
}

function closest(from: Element, key: string, set: HTMLElement[]): HTMLElement | null {
  const c = from.getBoundingClientRect();
  const cx = c.left + c.width / 2;
  const cy = c.top + c.height / 2;
  // A button set inside a card goes back to its card: with Down from the
  // card's upper half, with Up from its lower half (touch screens put
  // Continue Watching's Remove beside the title).
  if (key === "ArrowDown" || key === "ArrowUp") {
    const card = set.find((el) => {
      const r = el.getBoundingClientRect();
      if (r.top > c.top || r.left > c.left || r.right < c.right || r.bottom < c.bottom) return false;
      return (key === "ArrowDown") === cy < r.top + r.height / 2;
    });
    if (card) return card;
  }
  let best: HTMLElement | null = null;
  let bestScore = Infinity;
  for (const el of set) {
    // The full-width carousel is one vertical stop, even from a far-right card.
    const hero = (key === "ArrowUp" || key === "ArrowDown") && el.closest("[data-nav-vertical]");
    const r = (hero || el).getBoundingClientRect();
    const rx = r.left + r.width / 2;
    const ry = r.top + r.height / 2;
    // Across, a target lies wholly past focus. Up and down, its middle
    // need only be past focus's middle, so a button in a card's corner
    // is reached with Up.
    let primary: number;
    let offset: number;
    let overlap: number;
    if (key === "ArrowRight") {
      if (r.left < c.right - 4) continue;
      [primary, offset, overlap] = [
        r.left - c.right,
        Math.abs(ry - cy),
        Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top),
      ];
    } else if (key === "ArrowLeft") {
      if (r.right > c.left + 4) continue;
      [primary, offset, overlap] = [
        c.left - r.right,
        Math.abs(ry - cy),
        Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top),
      ];
    } else if (key === "ArrowDown") {
      if (ry <= cy + 4 || r.top <= c.top + 4) continue;
      [primary, offset, overlap] = [
        r.top - c.bottom,
        Math.abs(rx - cx),
        Math.min(r.right, c.right) - Math.max(r.left, c.left),
      ];
    } else {
      if (ry >= cy - 4 || r.bottom >= c.bottom - 4) continue;
      [primary, offset, overlap] = [
        c.top - r.bottom,
        Math.abs(rx - cx),
        Math.min(r.right, c.right) - Math.max(r.left, c.left),
      ];
    }
    const heading = shelfHeading(from, el, key, overlap);
    if (heading === "prefer") return el;
    if (heading === "skip") continue;
    const score = Math.max(0, primary) + (overlap > 0 ? 0 : offset * 2);
    if (score < bestScore) {
      bestScore = score;
      best = el;
    }
  }
  return best;
}

function move(el: HTMLElement, key: string) {
  const previous = document.activeElement;
  rememberResult(previous);
  rememberCard(previous);
  el.focus({ preventScroll: true });
  rememberField(previous);
  if (document.activeElement !== el) return;
  // A page that fits the screen (Logs) but for the lines it scrolls to stays at its top otherwise.
  const lines = el.closest("[data-tv-arrows]");
  const fits = onTv() && !lines && !el.closest("dialog");
  if (fits && previous?.closest("[data-nav-fits]")) window.scrollTo(0, 0);
  const rail = el.closest<HTMLElement>("[data-tv=rail]");
  if (rail) {
    if (previous instanceof HTMLElement && !rail.contains(previous)) railReturn = previous;
    // Scrolling the whole page moves the content behind this sticky rail.
    const list = el.closest<HTMLElement>(".rail-nav");
    if (list) scrollBox(list, el);
    scrollBox(rail, el);
    return;
  }
  railReturn = null;
  if (part(el) === "list") {
    if (previous instanceof HTMLElement && part(previous) === "page") listReturn = previous;
    // On a TV the list scrolls, and the page stays where it is.
    if (onTv()) return showInAreaList(el);
  } else listReturn = null;
  const panel = guidePanel(el);
  if (panel) {
    panel.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    return;
  }
  // A menu by its trigger stays in sight, clear of the top bar (Menu): its
  // own choices scroll, and the page moves only if the menu went under the bar.
  const menu = el.closest<HTMLElement>("[data-menu]");
  if (menu) {
    showMenu(menu);
    el.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    return;
  }
  if (fits && el.closest("[data-nav-fits]")) return showWhole(el);
  // With what's under them (Jump to newest).
  if (lines && onTv()) lines.parentElement?.scrollIntoView?.({ block: "nearest", behavior: "instant" });
  const vertical = key === "ArrowUp" || key === "ArrowDown";
  // Remotes may send a fresh keydown for every step, even while held.
  const skipAnimation = prefersStill() || (!vertical && shelfRow(el));
  // Level with focus isn't always in sight: the top bar covers the page's top.
  const box = el.getBoundingClientRect();
  const bar = topOfPage();
  const hidden = !!el.closest("main") && (box.top < bar || box.bottom > window.innerHeight);
  el.scrollIntoView?.({
    block: !lines && (vertical || (hidden && !shelfRow(el))) ? "center" : "nearest",
    inline: "nearest",
    behavior: skipAnimation ? "instant" : "smooth",
  });
}

/**
 * Moves from `here` to `to`. A remote chooses along a row of choices as it
 * goes, as the browser's own keys do: once the page has heard the key, as
 * Appearance waits for the theme an arrow settles on. A controller's A chooses.
 */
function moveOn(here: Element, to: HTMLElement, key: string, pad: boolean) {
  move(to, key);
  if (pad || !across(key) || !sameSet(here, to)) return;
  setTimeout(() => {
    if (document.activeElement === to) to.click();
  });
}

/** Nowhere in particular: the page, or a title focus went to as the page changed. */
function nowhere(el: Element | null): boolean {
  return !el || el === document.body || el.matches("main, h1");
}

/** A controller is driving focus (gamepad.ts sets the attribute). */
function padFocus() {
  return document.documentElement.hasAttribute("data-pad-focus");
}

export function directional() {
  return onTv() || padFocus() || (desktopArrows && !!desktopPage());
}

let pending: MutationObserver | undefined;
function cancelPending() {
  pending?.disconnect();
  pending = undefined;
}

// Only observe loading while a directional start is outstanding. A lazy route
// can mount its main after the shell, and a retry can replace the whole list.
function waitForContent(root: Element, key?: string) {
  pending = new MutationObserver(() => focusFirst(key));
  pending.observe(root, { childList: true, subtree: true, attributeFilter: ["aria-busy"] });
}

function available(el: HTMLElement) {
  return !el.matches(":disabled, [aria-disabled=true], [data-nav-skip]") && shown(el);
}

function currentRail() {
  const rail = document.querySelector<HTMLElement>("[data-tv=rail] a[aria-current]");
  return rail && available(rail) ? rail : undefined;
}

function pageControls(main: Element) {
  return candidates(null).filter(
    (el) => main.contains(el) && part(el) === "page" && available(el) && !el.closest("[aria-busy=true]"),
  );
}

/** Where a page starts: its preferred action, else its first control. */
function pageStart() {
  const main = document.querySelector("main");
  if (!main) return;
  return currentOf(markedStart(main, available) ?? pageControls(main)[0]);
}

/** Calls `then` once the person acts: a key, a click (a controller's A sends only that), a wheel or a touch. Returns how to stop waiting. */
function onceActed(then: () => void) {
  const acts = ["keydown", "pointerdown", "click", "wheel", "touchstart"] as const;
  const stop = () => {
    for (const type of acts) window.removeEventListener(type, acted, true);
  };
  const acted = () => {
    stop();
    then();
  };
  for (const type of acts) window.addEventListener(type, acted, { capture: true, passive: true });
  return stop;
}

// Where focus waits, in the sidebar or the top bar, while the page has
// nothing for it: nobody chose it, so the page that comes takes it from there.
let standIn: Element | null = null;

/** How far an element's focus ring reaches past it, as drawn (a TV's zoom draws it larger). */
export function ringOf(el: HTMLElement) {
  const { outlineWidth, outlineOffset } = getComputedStyle(el);
  return Math.max(0, (parseFloat(outlineWidth) || 0) + (parseFloat(outlineOffset) || 0)) * drawnScale(el);
}

/**
 * Scrolls the page no further than shows `el` and its ring whole below the top bar, and above `foot`, so what's at its
 * top (its heading) stays.
 */
export function showWhole(el: HTMLElement, foot = window.innerHeight) {
  const box = el.getBoundingClientRect();
  const ring = ringOf(el);
  const below = Math.ceil(box.bottom + ring - foot);
  const above = Math.floor(box.top - ring - topOfPage());
  // Its top, where it's taller than the room.
  const by = above < 0 ? above : Math.max(0, Math.min(below, above));
  if (by) window.scrollBy?.({ top: by, behavior: "instant" });
}

/** Whether it's in the list of areas on a TV, which scrolls on its own beside the page. */
const ownScroll = (el: Element) => onTv() && part(el) === "list";

/** Shows what keeps focus on a new page: the page scrolls to it, or a TV's list of areas does. */
function showKept(el: HTMLElement) {
  if (ownScroll(el)) showInAreaList(el);
  else showWhole(el);
}

/**
 * A page scrolled to its start can leave a control above it (the link back)
 * cut by the top bar: it goes on until that's under the bar whole, as far as
 * the start stays in sight.
 */
function clearTheBar(main: Element, start: HTMLElement) {
  if (window.scrollY <= 0) return;
  const bar = topOfPage();
  let by = 0;
  // Measured first: few of a page's controls are cut, and the rest needn't be looked at further.
  for (const el of main.querySelectorAll<HTMLElement>(focusable)) {
    const box = el.getBoundingClientRect();
    if (box.top < bar && box.bottom > bar && part(el) === "page" && available(el))
      by = Math.max(by, Math.ceil(box.bottom - bar));
  }
  if (by && start.getBoundingClientRect().top - ringOf(start) - by >= bar)
    window.scrollBy?.({ top: by, behavior: "instant" });
}

/** Brings where a page starts into sight, with the row it sits in; again once its words have their own font. */
function reveal(main: Element, start: HTMLElement) {
  const row = startRow(start);
  const show = () => {
    if (document.activeElement !== start) return;
    (row ?? start).scrollIntoView?.({ block: "nearest", inline: "nearest", behavior: "instant" });
    showWhole(start);
    clearTheBar(main, start);
  };
  show();
  if (row) void document.fonts?.ready.then(show);
}

let following: (() => void) | undefined;

/** A page that scrolls itself to a section after opening leaves a focused link behind: follow it. */
function followScroll(kept: HTMLElement, sight: (el: HTMLElement) => boolean, next: () => HTMLElement | undefined) {
  following?.();
  const moved = () => {
    if (document.activeElement !== kept) return stop();
    if (sight(kept)) return;
    stop();
    next()?.focus({ preventScroll: true });
  };
  const stop = () => {
    window.removeEventListener("scroll", moved);
    unheard();
    clearTimeout(timer);
    following = undefined;
  };
  window.addEventListener("scroll", moved, { passive: true });
  // Until the person acts, or for 10 s: a page can scroll itself once its data arrives.
  const unheard = onceActed(stop);
  // A slow page's own scroll comes within seconds; a scroll much later isn't one.
  const timer = setTimeout(stop, 10_000);
  following = stop;
}

function shellStart() {
  const rail = currentList() ?? currentRail();
  if (rail) return rail;
  const controls = candidates(null).filter(available);
  return (
    controls.find((el) => part(el) === "bar") ?? controls.find((el) => part(el) === "rail" && !el.closest(".rail-head"))
  );
}

/** Resolve entry, recovery and first input without taking focus from a user or an overlay. */
function focusFirst(key?: string) {
  cancelPending();
  following?.();
  const here = document.activeElement;
  if (!(nowhere(here) || here === standIn) || isRestoring()) return;
  if (scope() !== document) {
    candidates(null).find(available)?.focus({ preventScroll: true });
    return;
  }
  const main = document.querySelector("main");
  if (!main) {
    if (!openPlayer()) waitForContent(document.body, key);
    return;
  }
  // Arriving from elsewhere starts on the list too: on the area you're in, never in its first field.
  const kept = landing(main);
  const sight = (el: HTMLElement) => {
    // A TV's list stays put as the page scrolls: it's the page's own start that goes out of sight.
    const box = ((ownScroll(el) && main.querySelector("h1")) || el).getBoundingClientRect();
    return box.top >= topOfPage() && box.bottom <= window.innerHeight;
  };
  const page = () => pageControls(main);
  // A page scrolled down (come back to its place): the first thing in
  // sight, below the top bar.
  const inSight = () => {
    const top = topOfPage();
    // A horizontally scrolled shelf can have many cards at the same height.
    const visible = page().filter((el) => {
      const row = shelfRow(el)?.getBoundingClientRect();
      if (!row) return true;
      const rect = el.getBoundingClientRect();
      return rect.left >= row.left && rect.right <= row.right;
    });
    const box = (el: HTMLElement) => el.getBoundingClientRect();
    return (
      visible.find((el) => box(el).top >= top && box(el).bottom <= window.innerHeight) ??
      visible.find((el) => box(el).bottom > top && box(el).top < window.innerHeight)
    );
  };
  // A page opened part-way down (Appearance) starts on what's in sight instead.
  if (kept && (sight(kept) || window.scrollY === 0)) {
    kept.focus({ preventScroll: true });
    showKept(kept);
    followScroll(kept, sight, inSight);
    return;
  }
  // Something still loading may change where the page starts (a first scan's
  // strip on Home, another way to sign in): wait to hear of it, but not once
  // a key asks to move.
  if (!key && main.querySelector("[data-start-wait]")) return waitForContent(main);
  // A title's sheet starts on Play (or Resume), not the link back above it.
  const first = markedStart(main, available);
  // Wait for earlier content (profiles above Sign out). A later busy
  // region such as a guide row needn't hold up the page's first control.
  const busy = main.querySelector("[aria-busy=true]:not([data-load-more]), [data-nav-wait], :scope > [data-spinner]");
  const to = first ?? currentOf(page()[0]);
  if (!first && busy && (!to || busy.compareDocumentPosition(to) & Node.DOCUMENT_POSITION_FOLLOWING)) {
    const exit = key && outward(key) && shellStart();
    if (exit) move(exit, "ArrowLeft");
    else waitForContent(main, key);
    return;
  }
  // A shelf can still be settling when Enter opens a title. A few pixels
  // of scroll there must not put focus on Back instead of Play.
  const play = (desktopArrows || padFocus()) && first && startRow(first) && first.getBoundingClientRect().bottom > 0;
  const start = window.scrollY > 0 && !play ? inSight() : undefined;
  if (start) return start.focus({ preventScroll: true });
  if (!to) {
    const fallback = shellStart();
    if (fallback) {
      move(fallback, "ArrowLeft");
      standIn = fallback;
      onceActed(() => (standIn = null));
    }
    // With nothing better than the top bar, the page takes focus once it has something.
    if (fallback && part(fallback) === "bar") {
      pending = new MutationObserver(() => {
        if (document.activeElement !== fallback) return cancelPending();
        // Cheap first: most changes while a page loads add nothing to land on.
        const start = currentList() ?? (main.querySelector(focusable) ? pageStart() : undefined);
        if (!start) return;
        cancelPending();
        start.focus({ preventScroll: true });
        // Someone reading down the page meanwhile keeps their place.
        if (window.scrollY === 0) reveal(main, start);
      });
      pending.observe(main, { childList: true, subtree: true });
    }
    return;
  }
  to.focus({ preventScroll: true });
  // Play may sit below a tall title: brought into sight from the top.
  if (to === first && (play || window.scrollY === 0)) reveal(main, to);
}

const backKeys = new Set(["GoBack", "BrowserBack"]);
const arrows = new Set(["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]);

/** What had focus as the key was pressed, before any control heard it. */
let focusBefore: Element | null = null;

function onKey(e: KeyboardEvent) {
  focusBefore = document.activeElement;
  if (e.altKey || e.ctrlKey || e.metaKey) return;
  const pad = fromPad.has(e);
  // Listening for a controller alone (the layout left off): its keys only.
  if (!pad && !onTv()) return;
  const here = document.activeElement;
  if (selectKey(here, e)) return;
  // Samsung's Back is 10009; LG's 461.
  const back = backKeys.has(e.key) || e.keyCode === 10009 || e.keyCode === 461;
  const escape = () =>
    (here ?? document.body).dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", repeat: e.repeat, bubbles: true, cancelable: true }),
    );
  const player = openPlayer();
  if (player) {
    // Back does what Escape does there: closes a panel, then leaves.
    if (back) {
      e.preventDefault();
      escape();
      return;
    }
    if (!arrows.has(e.key) || !here) return;
    const control = playerDirection(player, here, e.key, pad);
    if (control === "native") return;
    e.stopImmediatePropagation();
    if (control === "handled") {
      e.preventDefault();
      return;
    }
    e.preventDefault();
    if (readBack(here, e.key)) return;
    const next = control === "exit" ? nearest(here, e.key) : control;
    if (next) moveOn(here, next, e.key, pad);
    else scrollStep(here, e.key);
    return;
  }
  if (back) {
    e.preventDefault();
    if (!dismissMenu(escape)) history.back();
    return;
  }
  // A remote has no Space: OK ticks a checkbox and chooses a radio.
  if (e.key === "Enter" && !pad && here instanceof HTMLInputElement && /^(checkbox|radio)$/.test(here.type)) {
    e.preventDefault();
    if (!e.repeat) here.click();
    return;
  }
  if (e.key === "Enter" && editParts(here, e.repeat, pad)) {
    e.preventDefault();
    return;
  }
  if (!arrows.has(e.key) || (!pad && selecting(here, e))) return;
  moveByArrow(e, here, pad);
  arrowsMoved();
}

function moveByArrow(e: KeyboardEvent, here: Element | null, pad: boolean) {
  const overlay = scope() !== document;
  // The browser has the key. In a text box it may have nowhere to go with it.
  const native = () => {
    if (!e.isComposing)
      leaveWhenStuck(here, e.key, () => {
        moveByArrow(e, here, pad);
        arrowsMoved();
      });
  };
  if (here) {
    const input = {
      from: here,
      key: e.key,
      pad,
      keyboard: !pad && !onTv(),
      nearest: (within: HTMLElement[]) => closest(here, e.key, within),
      rail: currentRail,
    };
    let result = navigate(input, overlay);
    if (result === "exit") result = controlDirection(here, e.key, pad);
    if (result === "native") return native();
    if (result !== "exit") {
      e.preventDefault();
      if (result === "handled") e.stopImmediatePropagation();
      else moveOn(here, result, e.key, pad);
      return;
    }
  }
  if (!here || nowhere(here)) {
    e.preventDefault();
    focusFirst(e.key);
    return;
  }
  const skipped = new Set<HTMLElement>();
  let next = nearest(here, e.key, skipped);
  if (!next) {
    // Nowhere to go: what's left to read scrolls into sight, and a radio keeps
    // its choice. Arrows that haven't moved focus yet are still the browser's.
    const radio = here.matches("input[type=radio]");
    if (!overlay && !radio && (across(e.key) || !directional())) return;
    e.preventDefault();
    scrollStep(here, e.key);
    return;
  }
  e.preventDefault();
  // A slider or a tab left with Up or Down doesn't also take the key.
  if (here.matches("[role=slider], [role=tab]")) e.stopImmediatePropagation();
  while (next) {
    move(next, e.key);
    if (document.activeElement !== here || skipped.has(next)) break;
    skipped.add(next);
    next = nearest(here, e.key, skipped);
  }
}

// Desktop arrows share the remote's geometry, without changing the layout.
// Listen on bubble so controls with their own keyboard handling go first.
let desktopArrows = false;
let desktopStop: HTMLElement | null = null;
// A click since the stop was kept: Tab then starts from the click.
let clicked = false;

/** A directional selection leaves the sidebar ready for another move. */
export function keepSidebarFocus() {
  const here = document.activeElement;
  if (!directional() || !(here instanceof HTMLElement)) return false;
  if (here.matches("[data-tv=rail] a[aria-current=page]")) return true;
  // So does a list of areas, a tab or a choice that's still there on the new page.
  if (!here.closest("main") || !here.matches("nav a, input[type=radio]") || !available(here)) return false;
  // The new page starts at its top, which can leave an area low in the list below the window's foot.
  if (part(here) === "list") showKept(here);
  return true;
}

function desktopPage() {
  return !matches(PHONE) && document.querySelector("main[data-browse]");
}

/** Whether a keyboard's or a remote's arrows moved focus last, for the styles: a card under a resting pointer isn't marked too (tv.css). */
function arrowFocus(on: boolean) {
  document.documentElement.toggleAttribute("data-arrow-focus", on);
}

/** After an arrow: marked if focus went anywhere, not for a slider's value or the end of a row. */
function arrowsMoved() {
  if (document.activeElement !== focusBefore) arrowFocus(true);
}

let pointerX: number | undefined;
let pointerY: number | undefined;

function leaveArrows(e?: PointerEvent) {
  if (e) {
    // The player sends a pointermove itself to reveal its controls.
    if (e.type === "pointermove" && e.target instanceof Element && e.target.matches(".player") && !e.isTrusted) return;
    // WebKit fires pointermove as rows scroll beneath a stationary mouse.
    // Track the position even before the first arrow. A click always counts.
    if (e.type === "pointermove" && e.clientX === pointerX && e.clientY === pointerY) return;
    pointerX = e.clientX;
    pointerY = e.clientY;
  }
  arrowFocus(false);
  // Tab starts from a click, as the browser's would; the next arrow still starts from the stop.
  if (!e) desktopStop = null;
  else if (e.type === "pointerdown") clicked = true;
  if (e?.type !== "pointermove") {
    forgetField();
    cancelPending();
  }
  const pad = padFocus();
  if (!desktopArrows && !pad) return;
  if (pad) document.documentElement.removeAttribute("data-pad-focus");
  desktopArrows = false;
  railReturn = listReturn = null;
  if (onTv()) return;
  cancelPending();
  // Tab keeps native focus. A pointer hides the arrow ring without losing
  // the starting point for the next arrow. Leave fields and dialogs alone.
  const here = document.activeElement;
  if (
    e &&
    here instanceof HTMLElement &&
    here.matches("a, button, summary") &&
    !here.closest(".player, form") &&
    scope() === document
  ) {
    desktopStop = here;
    // A click that hid it starts Tab from the click.
    clicked = e.type === "pointerdown";
    here.blur();
  }
}

function resumeArrows(key?: string) {
  const stop = desktopStop;
  desktopStop = null;
  if (scope() === document && stop?.isConnected && stop.matches(focusable) && available(stop)) {
    const box = stop.getBoundingClientRect();
    const top = topOfPage();
    const row = shelfRow(stop)?.getBoundingClientRect();
    if (
      box.bottom > (stop.closest("main") ? top : 0) &&
      box.top < window.innerHeight &&
      box.right > (row?.left ?? 0) &&
      box.left < (row?.right ?? window.innerWidth)
    ) {
      stop.focus({ preventScroll: true });
      if (row) stop.scrollIntoView?.({ block: "nearest", inline: "nearest", behavior: "instant" });
      if (document.activeElement === stop) return;
    }
  }
  focusFirst(key);
}

function desktopKey(e: KeyboardEvent) {
  if (e.key === "Tab") {
    // The pointer hid the arrows' stop by blurring it. WebKit would start
    // Tab over from the top of the page: start it from that stop instead.
    const stop = clicked ? null : desktopStop;
    leaveArrows();
    if (
      stop?.isConnected &&
      nowhere(document.activeElement) &&
      scope() === document &&
      stop.matches(focusable) &&
      available(stop)
    )
      stop.focus({ preventScroll: true });
  }
  // A control with arrows of its own (the guide, Logs' lines) moved focus itself.
  if (arrows.has(e.key)) arrowsMoved();
  if (
    !arrows.has(e.key) ||
    e.defaultPrevented ||
    e.isComposing ||
    e.altKey ||
    e.ctrlKey ||
    e.metaKey ||
    e.shiftKey ||
    onTv() ||
    fromPad.has(e) ||
    !desktopPage()
  )
    return;
  const here = document.activeElement;
  const area = scope();
  if (area !== document && !(area instanceof Element && area.matches('[data-tv=panel]:is(dialog, [role="dialog"])')))
    return;
  const exit = fieldExit(here) || (desktopArrows && here?.matches(segmentInput));
  if (
    (!exit && here?.closest("form, input")) ||
    here?.closest(
      "textarea, select, [contenteditable], [role=slider], [role=combobox], [role=listbox], [role=radiogroup], [role=tablist], [data-tv-arrows], .player",
    )
  )
    return;
  if (nowhere(here) && area === document) {
    desktopArrows = true;
    e.preventDefault();
    resumeArrows(e.key);
    arrowsMoved();
    rememberField(here);
    return;
  }
  // In particular, a focusable scroll region keeps native scrolling.
  if (here && guidePanel(here) && !here.matches("[data-key]")) return;
  const heading = area !== document && here?.matches('h2[tabindex="-1"]');
  if (!exit && !heading && !here?.matches("a[href], button, summary, [aria-current]")) return;
  moveByArrow(e, here, false);
  if (e.defaultPrevented) desktopArrows = true;
  arrowsMoved();
}

let started = false;

function listen() {
  if (started) return;
  started = true;
  // Before the page's own listeners, React's among them, so the player's
  // keys (the seek bar's Up and Down) are kept from it where the arrows
  // move between its buttons. A control keeps what `controlDirection` calls native.
  document.addEventListener("keydown", onKey, true);
  document.addEventListener("keydown", desktopKey);
  document.addEventListener("pointermove", leaveArrows);
  document.addEventListener("pointerdown", leaveArrows, true);
}

let firstFrame: number | undefined;
/** Whether TV mode is on (`html.tv`): false where there is no page, as in a test without one. */
export function onTv(): boolean {
  return typeof document !== "undefined" && document.documentElement.classList.contains("tv");
}
const tvWatchers = new Set<() => void>();

/** Notify subscribers when the layout changes. */
export function watchTv(changed: () => void): () => void {
  tvWatchers.add(changed);
  return () => void tvWatchers.delete(changed);
}

/** Subscribe to the current layout. */
export function useTvMode(): boolean {
  return useSyncExternalStore(watchTv, onTv);
}

/** Turns TV mode on, where this is a TV's browser: before the page draws. */
export function startTv() {
  const saved = savedLayout();
  turnedOff = saved === "0";
  const on = saved === null ? /SMART-TV|Tizen|Web0S|webOS|NetCast|HbbTV/i.test(navigator.userAgent) : saved === "1";
  document.documentElement.classList.toggle("tv", on);
  listen();
}

/** Apply a profile-menu choice immediately, keeping the current page and focus. */
export function setTvMode(on: boolean) {
  leaveArrows();
  turnedOff = !on;
  const value = on ? "1" : "0";
  try {
    localStorage.setItem(TV_KEY, value);
    sessionStorage.removeItem(TV_KEY);
  } catch {
    try {
      sessionStorage.setItem(TV_KEY, value);
    } catch {
      // This page only.
    }
  }
  if (on) listen();
  else forgetPlace();
  document.documentElement.classList.toggle("tv", on);
  tvWatchers.forEach((changed) => changed());
}

/**
 * A game controller's (gamepad.ts): its keys are heard from now on, and
 * TV mode turns on for the tab, as `?tv` does, unless explicitly disabled.
 * Focus goes to the page's first action, if it's nowhere.
 */
export function turnOnTv() {
  listen();
  if (onTv() || turnedOff || savedLayout() === "0") return;
  try {
    sessionStorage.setItem(TV_KEY, "1");
  } catch {
    // Storage refused: this page only.
  }
  leaveArrows();
  document.documentElement.classList.add("tv");
  tvWatchers.forEach((changed) => changed());
  // Once the page has drawn again for TV mode.
  firstFrame = requestAnimationFrame(() => {
    if (onTv() && !openPlayer()) focusFirst();
  });
}

/** Stops TV mode: for tests. */
export function stopTv() {
  pointerX = pointerY = undefined;
  forgetPlace();
  leaveArrows();
  document.removeEventListener("keydown", onKey, true);
  document.removeEventListener("keydown", desktopKey);
  document.removeEventListener("pointermove", leaveArrows);
  document.removeEventListener("pointerdown", leaveArrows, true);
  document.documentElement.classList.remove("tv");
  if (firstFrame !== undefined) cancelAnimationFrame(firstFrame);
  started = false;
  turnedOff = false;
}

// Keys a game controller made up (gamepad.ts).
const fromPad = new WeakSet<Event>();
// What its A is pressing.
let padOn: Element | null = null;
/** Whether a key or a click is a controller's, rather than the page's own. */
export const madeByPad = (event: Event) => fromPad.has(event) || (padOn !== null && event.target === padOn);

/**
 * A controller's press, as the key it stands for, sent to what has focus:
 * the arrows move as a remote's do, `GoBack` is Back, and the player's
 * letters reach the player's keys.
 */
export function padPress(key: string, repeat = false): KeyboardEvent {
  const e = new KeyboardEvent("keydown", { key, repeat, bubbles: true, cancelable: true });
  fromPad.add(e);
  (document.activeElement ?? document.body).dispatchEvent(e);
  return e;
}

/** A controller's A on a control that takes no key for it. */
export function padClick(el: HTMLElement) {
  padOn = el;
  try {
    el.click();
  } finally {
    padOn = null;
  }
}

/** Whether focus is nowhere in particular (gamepad.ts's A). */
export function focusIsNowhere(): boolean {
  return nowhere(document.activeElement);
}

/** Focus to the page's first action, if it's nowhere (gamepad.ts's A). */
export function focusPageStart() {
  resumeArrows();
}

let placed: Element | null = null;
/** Whether the page put focus on `el` itself, as what had it was gone: nobody chose that. */
export const putThere = (el: Element) => el === placed;

/** During directional navigation, a page opens on its first action. */
export function useTvFocus() {
  const { pathname } = useLocation();
  useEffect(() => {
    desktopStop = null;
    // Watch just the focused control's ancestors. Replacing Try again or
    // deleting the last card can leave focus on the body without a blur.
    const removed = new MutationObserver(() => {
      if (tracked?.isConnected) return;
      removed.disconnect();
      if (document.activeElement !== document.body || !directional()) return;
      focusFirst();
      placed = document.activeElement;
    });
    let tracked: Element | null = null;
    // A control that disables itself while its change saves drops focus
    // without a blur. It takes focus back once it can, or a neighbor does.
    let waiting: ReturnType<typeof setTimeout> | undefined;
    const lost = () => directional() && nowhere(document.activeElement) && scope() === document;
    const disabled = new MutationObserver(() => {
      const el = tracked;
      if (!(el instanceof HTMLElement) || !el.isConnected) return;
      clearTimeout(waiting);
      if (!el.matches(":disabled")) {
        if (lost()) el.focus({ preventScroll: true });
        return;
      }
      waiting = setTimeout(() => {
        if (!lost() || !el.isConnected || !el.matches(":disabled")) return;
        const c = el.getBoundingClientRect();
        const far = (other: HTMLElement) => {
          const r = other.getBoundingClientRect();
          return Math.abs(r.top - c.top) * 4 + Math.abs(r.left - c.left);
        };
        const main = el.closest("main");
        const near = main && pageControls(main).filter((other) => !scrolledAway(el, other));
        const next = near?.sort((a, b) => far(a) - far(b))[0];
        if (!next) return;
        next.focus({ preventScroll: true });
        placed = next;
      }, 700);
    });
    function track() {
      placed = null;
      removed.disconnect();
      disabled.disconnect();
      const here = document.activeElement;
      if (!here || nowhere(here)) return;
      landing = landingFrom(here);
      cancelPending();
      if (!directional() || !here.closest("main") || scope() !== document) return;
      tracked = here;
      disabled.observe(here, { attributeFilter: ["disabled"] });
      // A form disables its controls through their fieldset while it saves.
      for (let set = here.closest("fieldset"); set; set = set.parentElement?.closest("fieldset") ?? null)
        disabled.observe(set, { attributeFilter: ["disabled"] });
      for (let parent = here.parentElement; parent; parent = parent.parentElement) {
        removed.observe(parent, { childList: true });
        if (parent.localName === "main") break;
      }
    }
    document.addEventListener("focusin", track);
    track();
    const enter = () => {
      if (directional()) focusFirst();
      else if (desktopArrows) leaveArrows();
    };
    const unsubscribe = afterRestore(enter);
    enter();
    return () => {
      unsubscribe();
      document.removeEventListener("focusin", track);
      removed.disconnect();
      disabled.disconnect();
      clearTimeout(waiting);
      cancelPending();
    };
  }, [pathname]);
}
