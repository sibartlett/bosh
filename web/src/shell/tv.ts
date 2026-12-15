import { navigate } from "../navigation";
import { segmentInput } from "../navigation/segments";
// TV browsers (Samsung's and LG's): a remote's arrows move focus to the
// nearest control that way, and Back closes a menu or goes back a page
// (DESIGN.md#focus-and-keyboard, "A TV's remote"; mockups/web/tv.js).
// The profile menu sets a browser preference. URL overrides and controllers
// apply to the tab. Styles are tv.css, under html.tv.
import { useEffect, useSyncExternalStore } from "react";
import { useLocation } from "react-router";
import { focusable, shown } from "../ui/focusable";
import { matches, PHONE, prefersStill } from "../ui/media";
import { afterRestore, isRestoring } from "./scrollPlace";
import { openTvSelect } from "./tvSelect";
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
  return (
    [...document.querySelectorAll("dialog[open], [role=dialog]")].pop() ??
    document.querySelector(".player:not(.mini) .p-queue") ??
    document
  );
}

function candidates(from: Element | null): HTMLElement[] {
  // The skip link stays first in Tab order. Its clipped box would catch
  // Up from the first row before the remote can reach the top bar.
  return [...scope().querySelectorAll<HTMLElement>(focusable)].filter(
    (el) =>
      el !== from &&
      !el.matches('a[href="#content"]') &&
      !el.closest(".shelf-controls, .feature-controls") &&
      shown(el),
  );
}

type Part = "rail" | "bar" | "panel" | "page";

/**
 * The sidebar and the top bar stay put while the page scrolls under them,
 * so Up and Down keep to the part focus is in: the sidebar is reached
 * with Left, the top bar with Up from the top of the page. A panel over
 * the page (the player's details) keeps Up and Down to itself, too.
 */
function part(el: Element): Part {
  const name = el.closest("[data-tv=rail], [data-tv=bar], [data-tv=panel]")?.getAttribute("data-tv");
  return (name as Part | undefined) ?? "page";
}

function reachable(from: Element, key: string, all: HTMLElement[]): HTMLElement[][] {
  if (key === "ArrowLeft" || key === "ArrowRight") return [all];
  const here = part(from);
  if (here === "rail" || here === "panel") return [all.filter((el) => part(el) === here)];
  if (here === "bar") return key === "ArrowUp" ? [] : [all.filter((el) => part(el) === "page")];
  const page = all.filter((el) => part(el) === "page");
  return key === "ArrowUp" ? [page, all.filter((el) => part(el) === "bar")] : [page];
}

// Right from the expanded rail returns to the item it covered.
let railReturn: HTMLElement | null = null;
// The row owns its last stop. Removing a row discards its memory.
const lastCard = new WeakMap<Element, HTMLElement>();

function remembered(row: Element | null | undefined) {
  if (!row) return null;
  const card = lastCard.get(row);
  return card && row.contains(card) && shown(card) ? card : null;
}

/**
 * The nearest target that way, preferring ones in line with focus. Into
 * the sidebar from the page, focus lands where you are, not on whatever
 * sits level with focus.
 */
function nearest(from: Element, key: string, skipped = new Set<HTMLElement>()): HTMLElement | null {
  const all = candidates(from).filter(
    (el) => !skipped.has(el) && !el.closest(".rail-head") && !el.matches(".card-more"),
  );
  if (key === "ArrowRight" && part(from) === "rail" && railReturn && all.includes(railReturn)) return railReturn;
  const row = from.closest(".poster-row");
  if (row && from.matches(".entry,.resume-card") && (key === "ArrowLeft" || key === "ArrowRight")) {
    const next = closest(
      from,
      key,
      all.filter((el) => row.contains(el) && el.matches(".entry,.resume-card")),
    );
    if (next || key === "ArrowRight") return next;
    const rail = all.filter((el) => part(el) === "rail");
    return rail.find((el) => el.hasAttribute("aria-current")) ?? closest(from, key, rail);
  }
  const vertical = key === "ArrowUp" || key === "ArrowDown";
  for (const set of reachable(from, key, all)) {
    const found = closest(from, key, set);
    if (vertical && found?.matches(".entry, .resume-card")) {
      const target = found.closest(".poster-row");
      const saved = remembered(target);
      if (target !== row && saved && set.includes(saved)) return saved;
    }
    // Enter the guide at its roving tab stop (Now or the selected program).
    if (key === "ArrowDown" && found?.closest(".lv-guide") && !from.closest(".lv-guide")) {
      return found.closest(".lv-guide")?.querySelector<HTMLElement>("[data-key][tabindex='0']") ?? found;
    }
    if (found && key === "ArrowLeft" && part(from) !== "rail" && part(found) === "rail") {
      const here = document.querySelector<HTMLElement>("[data-tv=rail] [aria-current]");
      return here && all.includes(here) ? here : found;
    }
    if (found) return found;
  }
  return null;
}

function closest(from: Element, key: string, set: HTMLElement[]): HTMLElement | null {
  const c = from.getBoundingClientRect();
  const cx = c.left + c.width / 2;
  const cy = c.top + c.height / 2;
  // Down from a button set in a card's corner goes back to its card.
  if (key === "ArrowDown") {
    const card = set.find((el) => {
      const r = el.getBoundingClientRect();
      return r.top <= c.top && r.left <= c.left && r.right >= c.right && r.bottom >= c.bottom;
    });
    if (card) return card;
  }
  let best: HTMLElement | null = null;
  let bestScore = Infinity;
  for (const el of set) {
    // The full-width carousel is one vertical stop, even from a far-right card.
    const hero =
      (key === "ArrowUp" || key === "ArrowDown") && el.matches(".detail-link") && el.closest(".home-feature");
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
    // Up reaches the link from directly below, or from the end of a short row.
    if (el.matches(".shelf .heading a")) {
      if (key === "ArrowDown") continue;
      if (key === "ArrowUp" && overlap <= 0) {
        const row = from.closest(".poster-row");
        if (
          row &&
          r.left >= c.right &&
          el.closest(".shelf")?.contains(row) &&
          Array.from(row.querySelectorAll(".entry")).at(-1) === from
        )
          return el;
        continue;
      }
    }
    const score = Math.max(0, primary) + (overlap > 0 ? 0 : offset * 2);
    if (score < bestScore) {
      bestScore = score;
      best = el;
    }
  }
  return best;
}

// Keep the result only while its search page is mounted and the filter is unchanged.
const lastResult = new WeakMap<Element, { query: string; link: HTMLElement }>();
function searchResult() {
  const head = document.querySelector("main .search");
  const saved = head && lastResult.get(head);
  if (saved && saved.query === location.search && saved.link.isConnected && shown(saved.link)) return saved.link;
  return document.querySelector<HTMLElement>("main .search-kind a[href]");
}

function move(el: HTMLElement, key: string) {
  const previous = document.activeElement;
  if (previous instanceof HTMLElement && previous.matches("main .search-kind a[href]")) {
    const head = document.querySelector("main .search");
    if (head) lastResult.set(head, { query: location.search, link: previous });
  }
  const row = previous?.closest(".poster-row");
  if (row && previous instanceof HTMLElement && previous.matches(".entry, .resume-card")) lastCard.set(row, previous);
  el.focus({ preventScroll: true });
  rememberField(previous);
  if (document.activeElement !== el) return;
  const rail = el.closest<HTMLElement>("[data-tv=rail]");
  if (rail) {
    if (previous instanceof HTMLElement && !rail.contains(previous)) railReturn = previous;
    // Scrolling the whole page moves the content behind this sticky rail.
    const box = rail.getBoundingClientRect();
    const item = el.getBoundingClientRect();
    const scale = rail.offsetHeight ? box.height / rail.offsetHeight : 1;
    const above = (item.top - box.top) / scale - 12;
    const below = (item.bottom - box.bottom) / scale + 12;
    rail.scrollTop += Math.min(0, above) || Math.max(0, below);
    return;
  }
  railReturn = null;
  if (el.closest(".lv-guide")) {
    el.closest(".lv-guide")?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    return;
  }
  const vertical = key === "ArrowUp" || key === "ArrowDown";
  const smooth = !prefersStill();
  el.scrollIntoView?.({
    block: vertical ? "center" : "nearest",
    inline: "nearest",
    behavior: smooth ? "smooth" : "auto",
  });
}

/**
 * Keys a control keeps for itself: choices in a row take Left and Right;
 * a text field moves its caret until it reaches the end it's moving to; a
 * closed select keeps none (OK opens it). A controller's keys are made up
 * (`padPress`), so the browser does nothing with them by itself: a radio
 * leaves with them like a button (A chooses it), and a text field's caret,
 * a select's choice and a range's value are moved here (`padAdjusts`).
 */
function owns(el: Element | null, key: string, pad = false): boolean {
  if (!el || el === document.body) return false;
  const across = key === "ArrowLeft" || key === "ArrowRight";
  if (pad) return across && padAdjusts(el, key === "ArrowRight" ? 1 : -1);
  if (el.matches("textarea")) return true;
  if (el.matches("[role=slider], input[type=range], input[type=radio]")) return across;
  if (el instanceof HTMLInputElement && !["checkbox", "button", "submit"].includes(el.type) && across) {
    try {
      return key === "ArrowLeft" ? (el.selectionStart ?? 0) > 0 : (el.selectionEnd ?? 0) < el.value.length;
    } catch {
      // A field without a caret (a number's): it keeps them.
      return true;
    }
  }
  if (el.closest("[role=tablist], [role=radiogroup]") && across) return true;
  // A list that moves its own focus (Settings → Logs' lines): all but Left, back to the menu.
  if (el.closest("[data-tv-arrows]") && key !== "ArrowLeft") return true;
  return false;
}

const typed = "textarea, input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit])";

/** A controller's Left or Right, done to a control that takes it: whether it did. */
function padAdjusts(el: Element, across: 1 | -1): boolean {
  // Right is a field's and a range's way back where they read right to left.
  const rtl = getComputedStyle(el).direction === "rtl";
  const step = (rtl && el.matches("input, textarea") ? -across : across) as 1 | -1;
  // A slider of our own (the seek bar, a rating's stars) and tabs take
  // the arrows as keys: theirs are handlers of ours, which made-up keys reach.
  // Theirs say they took it by cancelling it. A slider at its end that
  // way lets the controller leave it.
  if (el.matches("[role=slider]:not(input)") || (el.closest("[role=tablist]") && !el.matches("input"))) {
    if (el.matches("[role=slider]")) {
      const value = (n: string) => Number(el.getAttribute(`aria-value${n}`) ?? NaN);
      const [now, min, max] = [value("now"), value("min"), value("max")];
      const up = rtl ? across < 0 : across > 0;
      if ((up && now >= max) || (!up && now <= min)) return false;
    }
    const key = across > 0 ? "ArrowRight" : "ArrowLeft";
    return !el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  }
  if (el instanceof HTMLSelectElement) {
    // The next choice that way that may be chosen, as a keyboard's would be.
    let i = el.selectedIndex + step;
    while (el.options[i]?.disabled || el.options[i]?.hidden) i += step;
    if (i < 0 || i >= el.options.length) return false;
    el.selectedIndex = i;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  }
  if (el instanceof HTMLInputElement && el.type === "range") {
    const before = el.value;
    if (step > 0) el.stepUp();
    else el.stepDown();
    if (el.value === before) return false;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  }
  if ((el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) && el.matches(typed)) {
    let at: number | null;
    try {
      at = step > 0 ? el.selectionEnd : el.selectionStart;
    } catch {
      return false;
    }
    if (at === null || (step < 0 && at === 0) || (step > 0 && at === el.value.length)) return false;
    el.setSelectionRange(at + step, at + step);
    return true;
  }
  return false;
}

/** Nowhere in particular: the page, or a title focus went to as the page changed. */
function nowhere(el: Element | null): boolean {
  return !el || el === document.body || el.matches("main, h1");
}

function directional() {
  return onTv() || document.documentElement.hasAttribute("data-pad-focus") || (desktopArrows && !!desktopPage());
}

let pending: MutationObserver | undefined;
function cancelPending() {
  pending?.disconnect();
  pending = undefined;
}

// Only observe loading while a directional start is outstanding. A lazy route
// can mount its main after the shell, and a retry can replace the whole list.
function waitForContent(root: Element) {
  pending = new MutationObserver(() => focusFirst());
  pending.observe(root, { childList: true, subtree: true, attributeFilter: ["aria-busy"] });
}

function available(el: HTMLElement) {
  return !el.matches(":disabled, [aria-disabled=true], .card-more") && shown(el);
}

function currentRail() {
  const rail = document.querySelector<HTMLElement>("[data-tv=rail] a[aria-current]");
  return rail && available(rail) ? rail : undefined;
}

function shellStart() {
  const rail = currentRail();
  if (rail) return rail;
  const controls = candidates(null).filter(available);
  return (
    controls.find((el) => part(el) === "bar") ?? controls.find((el) => part(el) === "rail" && !el.closest(".rail-head"))
  );
}

/** Resolve entry, recovery and first input without taking focus from a user or an overlay. */
function focusFirst(key?: string) {
  cancelPending();
  if (!nowhere(document.activeElement) || isRestoring()) return;
  if (scope() !== document) {
    candidates(null).find(available)?.focus({ preventScroll: true });
    return;
  }
  const main = document.querySelector("main");
  if (!main) {
    if (!document.querySelector("section.player:not(.mini)")) waitForContent(document.body);
    return;
  }
  // A title's sheet starts on Play (or Resume), not the link back above it.
  const first = [
    ...main.querySelectorAll<HTMLElement>(
      "#mv-comes, .library-sections [aria-current], .recent-list a, .who-choice, input.pin-input, .p-action, .sheet-actions .action, .home-continue button.resume-card, .home-feature .hero-copy:not([inert]) .detail-link, [data-page-start]",
    ),
  ].find(available);
  // Wait for earlier content (profiles above Sign out). A later busy
  // region such as a guide row needn't hold up the page's first control.
  const busy = main.querySelector("[aria-busy=true]:not([data-load-more]), :scope > [data-spinner]");
  const page = () =>
    candidates(null).filter((el) => main.contains(el) && available(el) && !el.closest("[aria-busy=true]"));
  const to = first ?? page()[0];
  if (!first && busy && (!to || busy.compareDocumentPosition(to) & Node.DOCUMENT_POSITION_FOLLOWING)) {
    const exit = key === "ArrowLeft" && shellStart();
    if (exit) move(exit, "ArrowLeft");
    else waitForContent(main);
    return;
  }
  // A page scrolled down (come back to its place): the first thing in
  // sight, below the top bar.
  const inSight = () => {
    const top = document.querySelector("[data-tv=bar]")?.getBoundingClientRect().bottom ?? 0;
    const visible = page();
    const box = (el: HTMLElement) => el.getBoundingClientRect();
    return (
      visible.find((el) => box(el).top >= top && box(el).bottom <= window.innerHeight) ??
      visible.find((el) => box(el).bottom > top && box(el).top < window.innerHeight)
    );
  };
  // A shelf can still be settling when Enter opens a title. A few pixels
  // of scroll there must not put focus on Back instead of Play.
  const play =
    (desktopArrows || document.documentElement.hasAttribute("data-pad-focus")) &&
    first?.closest(".sheet-actions") &&
    first.getBoundingClientRect().bottom > 0;
  const start = window.scrollY > 0 && !play ? inSight() : undefined;
  if (start) return start.focus({ preventScroll: true });
  if (!to) {
    const fallback = shellStart();
    if (fallback) move(fallback, "ArrowLeft");
    return;
  }
  to.focus({ preventScroll: true });
  // Play may sit below a tall title: brought into sight from the top.
  if (to === first && (play || window.scrollY === 0)) {
    const reveal = () => {
      if (document.activeElement === to)
        (to.closest(".sheet-actions") ?? to).scrollIntoView?.({
          block: "nearest",
          inline: "nearest",
          behavior: "instant",
        });
    };
    reveal();
    if (to.closest(".sheet-actions")) void document.fonts?.ready.then(reveal);
  }
}

const backKeys = new Set(["GoBack", "BrowserBack"]);
const arrows = new Set(["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]);

function onKey(e: KeyboardEvent) {
  if (e.altKey || e.ctrlKey || e.metaKey) return;
  const pad = fromPad.has(e);
  // Listening for a controller alone (the layout left off): its keys only.
  if (!pad && !onTv()) return;
  const here = document.activeElement;
  if (here instanceof HTMLSelectElement && !here.multiple && here.size <= 1 && (e.key === "Enter" || e.key === " ")) {
    e.preventDefault();
    e.stopImmediatePropagation();
    if (!e.repeat) openTvSelect(here);
    return;
  }
  // Samsung's Back is 10009; LG's 461.
  const back = backKeys.has(e.key) || e.keyCode === 10009 || e.keyCode === 461;
  const escape = () =>
    (here ?? document.body).dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
  const player = document.querySelector("section.player:not(.mini)");
  if (player) {
    // Back does what Escape does there: closes a panel, then leaves.
    if (back) {
      e.preventDefault();
      escape();
      return;
    }
    // The player keeps its own keys with nothing focused, and Left and
    // Right on the seek bar; from its buttons, the arrows move between them.
    const across = e.key === "ArrowLeft" || e.key === "ArrowRight";
    if (!arrows.has(e.key) || !here || !player.contains(here) || here === player || (here.matches(".p-bar") && across))
      return;
    e.stopImmediatePropagation();
    // Moving shows the controls, as the pointer does.
    player.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
    if (owns(here, e.key, pad)) {
      if (pad) e.preventDefault();
      return;
    }
    const next = nearest(here, e.key);
    e.preventDefault();
    if (next) move(next, e.key);
    return;
  }
  if (back) {
    e.preventDefault();
    // A dialog closes as Escape closes it (a script's Escape doesn't
    // cancel a modal dialog: its cancel is sent itself); a menu, too; else
    // back a page.
    const open = [...document.querySelectorAll("dialog[open], [role=dialog]")].pop();
    if (open instanceof HTMLDialogElement) {
      if (open.dispatchEvent(new Event("cancel", { cancelable: true }))) open.close();
    } else if (open) escape();
    else history.back();
    return;
  }
  if (!arrows.has(e.key)) return;
  if (here?.closest(".tv-select")) e.preventDefault();
  // A closed dropdown is a navigation stop. At a page edge an unhandled
  // arrow must not silently change its value.
  if (here instanceof HTMLSelectElement && !here.multiple && here.size <= 1) e.preventDefault();
  moveByArrow(e, here, pad);
}

function moveByArrow(e: KeyboardEvent, here: Element | null, pad: boolean) {
  // The guide owns time and channel movement, including controller keys.
  if (
    here?.matches(".lv-guide [data-key]") &&
    !(e.key === "ArrowUp" && here.getAttribute("data-key")?.startsWith("0:"))
  )
    return;
  if (here && scope() === document) {
    const result = navigate({ from: here, key: e.key, pad, rail: currentRail });
    if (result === "native") return;
    if (result !== "exit") {
      e.preventDefault();
      if (result !== "handled") move(result, e.key);
      return;
    }
    if (e.key === "ArrowDown" && here.matches('[role="search"] input')) {
      const result = searchResult();
      if (result && shown(result)) {
        e.preventDefault();
        move(result, e.key);
        return;
      }
    }
    if (here.matches(".home-feature .detail-link") && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
      const back = e.key === "ArrowLeft";
      const step = here
        .closest(".home-feature")
        ?.querySelector<HTMLButtonElement>(
          back ? ".feature-controls button:first-child" : ".feature-controls button:last-child",
        );
      e.preventDefault();
      if (step && step.getAttribute("aria-disabled") !== "true") step.click();
      else if (back) {
        const rail = candidates(here).filter((el) => part(el) === "rail" && !el.closest(".rail-head"));
        const link = rail.find((el) => el.hasAttribute("aria-current")) ?? rail[0];
        if (link) move(link, e.key);
      }
      return;
    }
    const tab = document.querySelector<HTMLElement>("main .library-sections [aria-current]");
    const first =
      tab &&
      document.querySelector<HTMLElement>(
        "main .poster-row :is(button.resume-card,a.entry):not([aria-disabled=true],.unavailable)",
      );
    const row = here.closest(".poster-row");
    const firstRow = first?.closest(".poster-row");
    const next =
      e.key === "ArrowDown" && here.closest(".library-sections")
        ? (remembered(firstRow) ?? first)
        : e.key === "ArrowUp" && row && row === firstRow
          ? tab
          : null;
    if (next) {
      e.preventDefault();
      move(next, e.key);
      return;
    }
    if (e.key === "ArrowRight" && row && here === Array.from(row.querySelectorAll(".entry,.resume-card")).at(-1)) {
      e.preventDefault();
      return;
    }
  }
  if (owns(here, e.key, pad)) {
    // A controller's arrow a control has taken (`padAdjusts`) goes no
    // further: it would take it again.
    if (pad) {
      e.preventDefault();
      e.stopImmediatePropagation();
    }
    return;
  }
  if (!here || nowhere(here)) {
    e.preventDefault();
    focusFirst(e.key);
    return;
  }
  const skipped = new Set<HTMLElement>();
  let next = nearest(here, e.key, skipped);
  if (!next) return;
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

/** A directional selection leaves the sidebar ready for another move. */
export function keepSidebarFocus() {
  return directional() && document.activeElement?.matches("[data-tv=rail] a[aria-current=page]");
}

function desktopPage() {
  return !matches(PHONE) && document.querySelector("main[data-browse]");
}

// Only an arrow that actually moved focus into a field can hand it back.
// Typing can change the search route while the same input stays focused.
let arrowField: HTMLInputElement | null = null;
function rememberField(previous: Element | null) {
  const field = document.activeElement;
  if (!(field instanceof HTMLInputElement) || field === previous || field.selectionStart === null) return;
  arrowField = field;
  field.addEventListener(
    "blur",
    () => {
      arrowField = null;
    },
    { once: true },
  );
}

function fieldExit(here: Element | null) {
  return (
    here instanceof HTMLInputElement &&
    here === arrowField &&
    here.selectionStart !== null &&
    here.selectionStart === here.selectionEnd &&
    !here.list &&
    !here.closest('[aria-expanded="true"], [role=combobox]')
  );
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
  } else desktopStop = null;
  if (e?.type !== "pointermove") {
    arrowField = null;
    cancelPending();
  }
  const pad = document.documentElement.hasAttribute("data-pad-focus");
  if (!desktopArrows && !pad) return;
  if (pad) document.documentElement.removeAttribute("data-pad-focus");
  desktopArrows = false;
  railReturn = null;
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
    here.blur();
  }
}

function resumeArrows(key: string) {
  const stop = desktopStop;
  desktopStop = null;
  if (stop?.isConnected && stop.matches(focusable) && shown(stop)) {
    const box = stop.getBoundingClientRect();
    const top = document.querySelector("[data-tv=bar]")?.getBoundingClientRect().bottom ?? 0;
    const row = stop.closest(".poster-row")?.getBoundingClientRect();
    if (
      box.bottom > (stop.closest("main") ? top : 0) &&
      box.top < window.innerHeight &&
      box.right > (row?.left ?? 0) &&
      box.left < (row?.right ?? window.innerWidth)
    ) {
      stop.focus({ preventScroll: true });
      if (document.activeElement === stop) return;
    }
  }
  focusFirst(key);
}

function desktopKey(e: KeyboardEvent) {
  if (e.key === "Tab") leaveArrows();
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
  if (area !== document && !(area instanceof Element && area.matches('[role="dialog"][data-tv=panel]'))) return;
  const exit = fieldExit(here) || (desktopArrows && here?.matches(segmentInput));
  if (
    (!exit && here?.closest("form, input")) ||
    here?.closest(
      "textarea, select, [contenteditable], [role=slider], [role=combobox], [role=listbox], [role=radiogroup], [role=tablist], [data-tv-arrows], .lv-guide, .player",
    )
  )
    return;
  if (nowhere(here) && area === document) {
    desktopArrows = true;
    e.preventDefault();
    resumeArrows(e.key);
    rememberField(here);
    return;
  }
  // In particular, a focusable scroll region keeps native scrolling.
  if (!exit && !here?.matches("a[href], button, summary, [aria-current]")) return;
  moveByArrow(e, here, false);
  if (e.defaultPrevented) desktopArrows = true;
}

let started = false;

function listen() {
  if (started) return;
  started = true;
  // Before the page's own listeners, React's among them, so the player's
  // keys (the seek bar's Up and Down) are kept from it where the arrows
  // move between its buttons. What a control keeps, it gets (`owns`).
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
  else {
    railReturn = null;
    cancelPending();
  }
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
    if (onTv() && !document.querySelector("section.player:not(.mini)")) focusFirst();
  });
}

/** Stops TV mode: for tests. */
export function stopTv() {
  pointerX = pointerY = undefined;
  railReturn = null;
  leaveArrows();
  document.removeEventListener("keydown", onKey, true);
  document.removeEventListener("keydown", desktopKey);
  document.removeEventListener("pointermove", leaveArrows);
  document.removeEventListener("pointerdown", leaveArrows, true);
  document.documentElement.classList.remove("tv");
  cancelPending();
  if (firstFrame !== undefined) cancelAnimationFrame(firstFrame);
  started = false;
  turnedOff = false;
}

// Keys a game controller made up (gamepad.ts): see `owns`.
const fromPad = new WeakSet<Event>();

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

/** Whether focus is nowhere in particular (gamepad.ts's A). */
export function focusIsNowhere(): boolean {
  return nowhere(document.activeElement);
}

/** Focus to the page's first action, if it's nowhere (gamepad.ts's A). */
export function focusPageStart() {
  focusFirst();
}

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
      if (document.activeElement === document.body && directional()) focusFirst();
    });
    let tracked: Element | null = null;
    function track() {
      removed.disconnect();
      const here = document.activeElement;
      if (!here || nowhere(here)) return;
      cancelPending();
      if (!directional() || !here.closest("main") || scope() !== document) return;
      tracked = here;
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
      cancelPending();
    };
  }, [pathname]);
}
