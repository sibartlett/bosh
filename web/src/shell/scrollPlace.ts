// Where each page in the tab's history was scrolled to (specs/web.md#lists):
// Back and Forward return to it, once what the page had loaded is drawn
// again from the cache; going somewhere new starts at the top.
import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import { useLocation, useNavigationType } from "react-router";
import { showInAreaList } from "../navigation/scroll";
import { listAnchor, scrollForAnchor, type ListAnchor } from "../ui/VirtualList";

const STORE = "bosh-scroll";
/** How long a page may take to grow tall enough to go back to: a couple of seconds. */
const WAIT_MS = 2500;

interface Place {
  /** Where the page was scrolled: for a page without a long list. */
  y: number;
  /** In a long list, the item at the top of the window, or the one with focus: rows may be measured otherwise when it's drawn again. */
  anchor?: ListAnchor;
  /** What focus was on in the page, so a remote comes back to it. */
  focus?: string;
  /** Where in the window it was, to tell it from others named alike. */
  focusTop?: number;
  shelfLeft?: number;
}

/** How many places are kept: the most recent, enough for any Back. */
const KEPT = 100;

const places = new Map<string, Place>();
let read = false;

function load() {
  if (read) return;
  read = true;
  try {
    const saved = JSON.parse(sessionStorage.getItem(STORE) ?? "{}") as Record<string, Place>;
    for (const [key, place] of Object.entries(saved)) if (!places.has(key)) places.set(key, place);
  } catch {
    // Storage refused or spoiled: kept for this page's life alone.
  }
}

function save() {
  try {
    sessionStorage.setItem(STORE, JSON.stringify(Object.fromEntries(places)));
  } catch {
    // Storage refused: kept for this page's life alone.
  }
}

function remember(key: string, place: Place) {
  places.delete(key);
  places.set(key, place);
  for (const old of places.keys()) {
    if (places.size <= KEPT) break;
    places.delete(old);
  }
}

/** Forgets every place kept: for tests. */
export function forgetScrollPlaces() {
  stopRestoring();
  left = null;
  places.clear();
  read = false;
  try {
    sessionStorage.removeItem(STORE);
  } catch {
    // Nothing kept.
  }
}

/** What's focusable in the page, to find what focus was on again. */
const focusable = "main a[href], main button, main [tabindex]:not([tabindex='-1'])";

/** A control, as it's found again once it's drawn anew: a link by its address, else by its name. */
function nameOf(el: Element): string {
  // Continue Watching has one card per show, even as the next episode changes.
  const show = el.getAttribute("data-resume-show");
  if (show) return `resume-show ${show}`;
  const work = el.matches(".resume-card") && el.closest<HTMLElement>("[data-work]")?.dataset.work;
  if (work) return `resume ${work}`;
  if (el instanceof HTMLAnchorElement) return `a ${el.getAttribute("href") ?? ""}`;
  const name = el.getAttribute("aria-label") ?? el.textContent?.trim().slice(0, 100) ?? "";
  return `${el.localName} ${name}`;
}

/** What focus is on in the page, and where, if it's on something there. */
function focused(el = document.activeElement): Pick<Place, "focus" | "focusTop" | "shelfLeft"> | undefined {
  return el?.matches(focusable)
    ? {
        focus: nameOf(el),
        focusTop: Math.round(el.getBoundingClientRect().top),
        shelfLeft: el.closest(".poster-row")?.scrollLeft,
      }
    : undefined;
}

/** A history entry's place: by its key and address, as every entry the router didn't make has the same key. */
function placeKey(key: string, path: string): string {
  return `${key} ${path}`;
}

/** Whether the browser loaded this page anew, rather than reloading it or coming back to it. */
function loadedAnew(): boolean {
  const entry = globalThis.performance?.getEntriesByType?.("navigation")[0] as PerformanceNavigationTiming | undefined;
  return !entry || (entry.type !== "reload" && entry.type !== "back_forward");
}

/** The page to come back to under another entry, and its place. */
let left: { path: string; place?: Place } | null = null;

/** The page at `was` is about to be shown again, under an entry of its own: it goes back to its place, as Back would. */
export function comeBackTo(was: { key: string; pathname: string; search: string }) {
  const path = was.pathname + was.search;
  left = { path, place: places.get(placeKey(was.key, path)) };
}

let current = "";
let mounted = 0;
let stopRestoring: () => void = () => undefined;
let restoring = false;
const restored = new Set<() => void>();

/** Let directional navigation recover only after history has tried its saved control. */
export function afterRestore(listener: () => void) {
  restored.add(listener);
  return () => restored.delete(listener);
}

/** Whether a page is being scrolled back to its place: a TV's first focus waits for it. */
export function isRestoring(): boolean {
  return restoring;
}

/**
 * Keeps the place of the page shown under its history entry. What it
 * returns, called as a page is shown, scrolls back there when the entry
 * is come back to (Back, Forward, a reload), as soon as the page is tall
 * enough, and says whether it does: anything the person does first (a
 * wheel, a touch, a key) wins.
 */
export function useScrollPlace(): (loaded?: boolean) => boolean {
  const location = useLocation();
  const key = placeKey(location.key, location.pathname + location.search);
  const how = useNavigationType();
  const entry = useRef({ key, how });
  entry.current = { key, how };

  useLayoutEffect(() => {
    if ("scrollRestoration" in history) history.scrollRestoration = "manual";
  }, []);
  // Before the browser can say the page scrolled as the next one is drawn
  // shorter: that's not where this one was.
  useLayoutEffect(() => {
    current = key;
  }, [key]);

  // As the page scrolls and focus moves, its place is kept.
  useEffect(() => {
    load();
    let frame = 0;
    const note = (target?: Element) => {
      frame = 0;
      if (current === key)
        remember(key, {
          y: Math.round(window.scrollY),
          anchor: listAnchor() ?? undefined,
          ...(focused(target) ?? {
            focus: places.get(key)?.focus,
            focusTop: places.get(key)?.focusTop,
            shelfLeft: places.get(key)?.shelfLeft,
          }),
        });
    };
    const keep = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => note());
    };
    // A click or Back may leave the page before the next frame, or before
    // the browser says the page scrolled (the list nudged as its rows were
    // measured, just before): the place is noted now, else the one kept is
    // from before.
    const now = (event: Event) => {
      cancelAnimationFrame(frame);
      // A tap can activate a card without focusing it.
      note(event.target instanceof Element ? (event.target.closest(focusable) ?? undefined) : undefined);
    };
    const leave = () => {
      note();
      save();
    };
    window.addEventListener("scroll", keep, { passive: true });
    document.addEventListener("focusin", keep);
    document.addEventListener("click", now, true);
    window.addEventListener("popstate", now, true);
    window.addEventListener("pagehide", leave);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("scroll", keep);
      document.removeEventListener("focusin", keep);
      document.removeEventListener("click", now, true);
      window.removeEventListener("popstate", now, true);
      window.removeEventListener("pagehide", leave);
      save();
    };
  }, [key]);
  // Gone from the page, it's not scrolled any more: after StrictMode's
  // second mount, which keeps it going.
  useEffect(() => {
    mounted++;
    return () => {
      mounted--;
      queueMicrotask(() => {
        if (mounted === 0) stopRestoring();
      });
    };
  }, []);

  return useCallback((loaded = false) => {
    load();
    stopRestoring();
    const { key, how } = entry.current;
    // Asked for once, and not of another page met on the way there (signing in again).
    const back = left && key.endsWith(` ${left.path}`) ? left.place : undefined;
    left = null;
    const place = back ?? (how === "POP" && !(loaded && loadedAnew()) ? places.get(key) : undefined);
    if (!place) return false;
    restoring = true;
    let frame = 0;
    let tries = 0;
    let still = 0;
    const started = Date.now();
    const inputs = ["wheel", "touchstart", "keydown", "pointerdown"];
    const stop = () => {
      if (!restoring) return;
      restoring = false;
      cancelAnimationFrame(frame);
      for (const type of inputs) window.removeEventListener(type, stop, true);
      queueMicrotask(() => restored.forEach((listener) => listener()));
    };
    stopRestoring = stop;
    for (const type of inputs) window.addEventListener(type, stop, { passive: true, capture: true });
    const go = () => {
      const late = Date.now() - started > WAIT_MS;
      // In a long list, where its item is now; while it isn't there (not
      // drawn yet, or gone from it), where the page was.
      const anchored = place.anchor ? scrollForAnchor(place.anchor) : null;
      const target = Math.max(Math.round(anchored ?? place.y), 0);
      const most = document.documentElement.scrollHeight - window.innerHeight;
      if (most >= target || late) {
        const to = Math.min(target, Math.max(most, 0));
        // There, it's measured as it's drawn, which can move it: there
        // again until it stays.
        if (Math.abs(window.scrollY - to) < 2) still++;
        else {
          still = 0;
          window.scrollTo(0, to);
        }
        if (still >= 2 || late || ++tries > 30) {
          frame = requestAnimationFrame(() => focusAgain(0));
          return;
        }
      }
      frame = requestAnimationFrame(go);
    };
    // What focus was on is drawn a frame or so after the page gets there.
    const focusAgain = (waited: number) => {
      if (refocus(place) || waited >= 10) stop();
      else frame = requestAnimationFrame(() => focusAgain(waited + 1));
    };
    // After the page's drawn, and the shell's put focus on it.
    frame = requestAnimationFrame(go);
    return true;
  }, []);
}

/** Focus back on what it was on, where it's drawn and nothing else took it; says whether that's settled. */
function refocus({ focus, focusTop, shelfLeft }: Place): boolean {
  if (!focus) return true;
  const here = document.activeElement;
  if (here && here !== document.body && !here.matches("main, h1")) return true;
  // Of those named alike, the one where it was in the window.
  const at = focusTop ?? window.innerHeight / 2;
  const distance = (el: HTMLElement) => Math.abs(el.getBoundingClientRect().top - at);
  const named = [...document.querySelectorAll<HTMLElement>(focusable)].filter(
    (el) => !el.closest("[inert]") && nameOf(el) === focus,
  );
  // One hidden can't take focus: those shown first.
  const shown = named.filter((el) => el.getClientRects().length > 0);
  const found = (shown.length ? shown : named).sort((a, b) => distance(a) - distance(b))[0];
  const shelf = found?.closest(".poster-row");
  if (shelf && shelfLeft != null) shelf.scrollLeft = shelfLeft;
  found?.focus({ preventScroll: true });
  if (found) showInAreaList(found);
  return !!found && document.activeElement === found;
}
