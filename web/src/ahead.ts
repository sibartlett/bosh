// Fetching ahead (specs/web.md#fetching-ahead): what's likely opened next
// is asked for a moment before. A title's details once its card has been
// pointed at for a moment, or focused by keyboard or remote and left there;
// a page loaded on demand (Settings, Activity, Account, Live TV) once a link
// to it is; the player's code once a title's page shows. One wait at a
// time, started again by each card reached, so moving across a grid or
// holding an arrow down asks for nothing until it stops; and nothing
// already current is asked for again (queries.ts).
import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { workQuery } from "./api";
import { withWords } from "./i18n";

/** How long a pointer rests on a card or link before what it opens is asked for. */
export const POINTED_FOR = 150;
/** How long focus rests there, from a keyboard or a remote, which moves on quickly while an arrow is held. */
export const FOCUSED_FOR = 300;

/** Loads once: later calls share it; a failure lets the next try again. */
function once<T>(load: () => Promise<T>): () => Promise<T> {
  let loading: Promise<T> | null = null;
  return () => {
    loading ??= load().catch((error: unknown) => {
      loading = null;
      throw error;
    });
    return loading;
  };
}

// The pages loaded on demand, with their words, each its own statement
// for i18n.test.tsx to check: App.tsx and player/layer.tsx lazy-load them
// by these, so a page loaded ahead isn't loaded again.
const settings = once(() =>
  withWords(import("./settings/SettingsPage"), [
    "settings",
    "backups",
    "users",
    "limits",
    "account",
    "live",
    "movingIn",
  ]),
);
const activity = once(() => withWords(import("./activity/ActivityPage"), ["activity", "player", "movingIn", "live"]));
const account = once(() => withWords(import("./account/AccountPage"), ["account", "limits", "settings", "live"]));
const live = once(() => withWords(import("./live/LivePage"), ["live", "settings"]));
const player = once(() =>
  withWords(
    import("./Player").then((m) => ({ default: m.PlayerPage })),
    ["player"],
  ),
);

/** The pages loaded on demand, by name. */
export const pages = { settings, activity, account, live, player };

type PageName = keyof typeof pages;

/** The page loaded on demand that an address opens, if it's one. */
export function pageAt(path: string): PageName | null {
  const first = path.split("/")[1];
  if (first === "settings" || first === "activity" || first === "account") return first;
  if (first === "live" && !path.startsWith("/live/watch/")) return "live";
  return null;
}

/** The title an address opens, if it's a title's page (not a season's or an episode's). */
export function titleAt(path: string): string | null {
  const match = /^\/works\/([^/?#]+)\/?$/.exec(path);
  if (!match?.[1]) return null;
  try {
    return decodeURIComponent(match[1]);
  } catch {
    // Not an address Bosh made.
    return null;
  }
}

/** Loads a page's code ahead, quietly (a failure shows when it's opened), unless the browser is sparing. */
export function loadAhead(page: PageName) {
  if (sparing()) return;
  pages[page]().catch(() => {});
}

/** Whether the browser asks to save data: what's only for looks isn't fetched then. */
export function savesData(): boolean {
  const connection = (globalThis.navigator as { connection?: { saveData?: boolean } } | undefined)?.connection;
  return connection?.saveData === true;
}

/** Whether the browser asks to save data, or is offline: nothing is fetched ahead then. */
function sparing(): boolean {
  return savesData() || globalThis.navigator?.onLine === false;
}

/**
 * Fetches ahead for the links pointed at or focused anywhere in the page:
 * one listener for them all, rather than one per card.
 */
export function useFetchAhead() {
  const client = useQueryClient();
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    // The address waited on, or last fetched ahead.
    let waiting: string | null = null;
    const linkOf = (target: EventTarget | null): HTMLAnchorElement | null =>
      target instanceof Element ? target.closest<HTMLAnchorElement>("a[href]") : null;
    const reached = (link: HTMLAnchorElement | null, wait: number) => {
      if (!link || link.origin !== globalThis.location.origin) return;
      const path = link.pathname;
      if (path === waiting) return;
      const title = titleAt(path);
      const page = title ? null : pageAt(path);
      if (!title && !page) return;
      clearTimeout(timer);
      waiting = path;
      timer = setTimeout(() => {
        timer = undefined;
        if (sparing()) return;
        if (title) void client.prefetchQuery(workQuery(title));
        else if (page) loadAhead(page);
      }, wait);
    };
    const left = (link: HTMLAnchorElement | null, to: EventTarget | null) => {
      if (!link || (to instanceof Node && link.contains(to))) return;
      if (timer !== undefined && waiting === link.pathname) {
        clearTimeout(timer);
        timer = undefined;
      }
      waiting = null;
    };
    const over = (event: PointerEvent) => {
      // A touch opens it at once: nothing to fetch ahead.
      if (event.pointerType === "touch") return;
      reached(linkOf(event.target), POINTED_FOR);
    };
    const out = (event: PointerEvent) => left(linkOf(event.target), event.relatedTarget);
    const focused = (event: FocusEvent) => reached(linkOf(event.target), FOCUSED_FOR);
    const blurred = (event: FocusEvent) => left(linkOf(event.target), event.relatedTarget);
    document.addEventListener("pointerover", over);
    document.addEventListener("pointerout", out);
    document.addEventListener("focusin", focused);
    document.addEventListener("focusout", blurred);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("pointerover", over);
      document.removeEventListener("pointerout", out);
      document.removeEventListener("focusin", focused);
      document.removeEventListener("focusout", blurred);
    };
  }, [client]);
}
