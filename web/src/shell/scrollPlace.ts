// Where each page in the tab's history was scrolled to (specs/web.md#lists):
// Back and Forward return to it, once what the page had loaded is drawn
// again from the cache; going somewhere new starts at the top.
import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import { useLocation, useNavigationType } from "react-router";

const STORE = "bosh-scroll";
/** How long a page may take to grow tall enough to go back to: a couple of seconds. */
const WAIT_MS = 2500;

interface Place {
  y: number;
  /** The link focus was on, so a remote comes back to it. */
  focus?: string;
}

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
    // The most recent hundred: enough for any Back.
    sessionStorage.setItem(STORE, JSON.stringify(Object.fromEntries([...places].slice(-100))));
  } catch {
    // Storage refused: kept for this page's life alone.
  }
}

function remember(key: string, place: Place) {
  places.delete(key);
  places.set(key, place);
}

/** Forgets every place kept: for tests. */
export function forgetScrollPlaces() {
  places.clear();
  read = false;
  try {
    sessionStorage.removeItem(STORE);
  } catch {
    // Nothing kept.
  }
}

/** The link focus is on in the page, as its address. */
function focusedLink(): string | undefined {
  const el = document.activeElement;
  return el instanceof HTMLAnchorElement && el.closest("main") ? (el.getAttribute("href") ?? undefined) : undefined;
}

let current = "";
let stopRestoring: () => void = () => undefined;
let restoring = false;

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
export function useScrollPlace(): () => boolean {
  const { key } = useLocation();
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
    const note = () => {
      if (current === key)
        remember(key, { y: Math.round(window.scrollY), focus: focusedLink() ?? places.get(key)?.focus });
    };
    const keep = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(note);
    };
    const leave = () => {
      note();
      save();
    };
    window.addEventListener("scroll", keep, { passive: true });
    document.addEventListener("focusin", keep);
    window.addEventListener("pagehide", leave);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("scroll", keep);
      document.removeEventListener("focusin", keep);
      window.removeEventListener("pagehide", leave);
      save();
    };
  }, [key]);
  useEffect(() => () => stopRestoring(), []);

  return useCallback(() => {
    load();
    stopRestoring();
    const { key, how } = entry.current;
    const place = how === "POP" ? places.get(key) : undefined;
    if (!place) return false;
    restoring = true;
    let frame = 0;
    let tries = 0;
    const started = Date.now();
    const inputs = ["wheel", "touchstart", "keydown", "pointerdown"];
    const stop = () => {
      restoring = false;
      cancelAnimationFrame(frame);
      for (const type of inputs) window.removeEventListener(type, stop, true);
    };
    stopRestoring = stop;
    for (const type of inputs) window.addEventListener(type, stop, { passive: true, capture: true });
    const go = () => {
      const most = document.documentElement.scrollHeight - window.innerHeight;
      const late = Date.now() - started > WAIT_MS;
      if (most >= place.y || late) {
        window.scrollTo(0, Math.min(place.y, Math.max(most, 0)));
        // Rows measured as they're drawn there can move the page a little:
        // a few frames more settle it.
        if (Math.abs(window.scrollY - place.y) < 2 || late || ++tries > 10) {
          stop();
          refocus(place.focus);
          return;
        }
      }
      frame = requestAnimationFrame(go);
    };
    // After the page's drawn, and the shell's put focus on it.
    frame = requestAnimationFrame(go);
    return true;
  }, []);
}

/** Focus back on the link it was on, where it's drawn and nothing else took it. */
function refocus(href: string | undefined) {
  if (!href) return;
  const here = document.activeElement;
  if (here && here !== document.body && !here.matches("main, h1")) return;
  const link = [...document.querySelectorAll<HTMLAnchorElement>("main a[href]")].find(
    (a) => a.getAttribute("href") === href,
  );
  link?.focus({ preventScroll: true });
}
