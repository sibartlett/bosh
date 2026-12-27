// Fetching ahead (specs/web.md#fetching-ahead): what's likely opened next
// is asked for a moment before. A title's details once its card has been
// pointed at for a moment, or focused by keyboard or remote and left there;
// a page loaded on demand once a link to it is; the player's code once
// a title's page shows. Each card reached starts the wait again, so
// moving across a grid or holding an arrow down asks for nothing until
// it stops. Nothing already current is asked for again (queries.ts).
import { useQueryClient } from "@tanstack/react-query";
import { lazy, useEffect, type ComponentType } from "react";
import { useHref } from "react-router";
import { workQuery } from "./api";
import { withWords } from "./i18n";

/** How long a pointer rests on a card or link before what it opens is asked for. */
export const POINTED_FOR = 150;
/** How long focus rests there, from a keyboard or a remote, which moves on quickly while an arrow is held. */
export const FOCUSED_FOR = 300;

/** Loads once: later calls share it; a failure lets the next try again. */
export function once<T>(load: () => Promise<T>): () => Promise<T> {
  let loading: Promise<T> | null = null;
  return () => {
    loading ??= load().catch((error: unknown) => {
      loading = null;
      throw error;
    });
    return loading;
  };
}

// Share the import with the links that load a page ahead.
export function page<M, P extends object>(load: () => Promise<M>, select: (module: M) => ComponentType<P>) {
  return lazy(async () => ({ default: select(await load()) }));
}

// Both the signed-in app and the offline shell play a downloaded copy.
export const loadOfflinePlayer = () =>
  withWords(
    import("./downloads/OfflinePlayer").then((m) => ({ default: m.OfflinePlayer })),
    ["downloads", "player"],
  );

// The pages loaded on demand, with their words, each its own statement
// for i18n.test.tsx to check: App.tsx and player/layer.tsx lazy-load them
// by these, so a page loaded ahead isn't loaded again.
const library = once(() => withWords(import("./library"), ["collections", "player"]));
const boxSets = once(() => withWords(import("./boxSets/BoxSets"), ["collections", "player"]));
const collection = once(() => withWords(import("./collections/CollectionPage"), ["collections", "player"]));
const editor = once(() => withWords(import("./collections/Editor"), ["collections", "player"]));
const playlists = once(() => withWords(import("./collections/Playlists"), ["collections", "player"]));
const rows = once(() => withWords(import("./collections/RowsPage"), ["collections", "player"]));
const myList = once(() => import("./myList/MyListPage"));
const downloads = once(() => withWords(import("./downloads/DownloadsPage"), ["downloads"]));
const person = once(() => withWords(import("./person"), ["work"]));
const search = once(() => withWords(import("./search"), ["collections", "player", "work"]));
const notHere = once(() => withWords(import("./requests/NotHerePage"), ["work"]));
const requests = once(() => import("./requests/RequestsPage"));
const work = once(() => withWords(import("./work"), ["collections", "downloads", "player", "work"]));
const cast = once(() => withWords(import("./aboutWork"), ["work"]));
const profiles = once(() => withWords(import("./signin/WhoIsWatching"), ["signin"]));
const settings = once(() =>
  withWords(import("./settings/SettingsPage"), [
    "signin",
    "work",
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
const account = once(() =>
  withWords(import("./account/AccountPage"), ["signin", "work", "account", "limits", "settings", "live"]),
);
const live = once(() => withWords(import("./live/LivePage"), ["downloads", "live", "settings"]));
const player = once(() =>
  withWords(
    import("./Player").then((m) => ({ default: m.PlayerPage })),
    ["collections", "player"],
  ),
);

/** The pages loaded on demand, by name. */
export const pages = {
  library,
  boxSets,
  collection,
  editor,
  playlists,
  rows,
  myList,
  downloads,
  person,
  search,
  notHere,
  requests,
  work,
  cast,
  profiles,
  settings,
  activity,
  account,
  live,
  player,
};

type PageName = keyof typeof pages;

/** The page loaded on demand that an address opens, if it's one. */
export function pageAt(path: string): PageName | null {
  const [, first, id, section, action] = path.split("/");
  switch (first) {
    case "works":
      return section === "cast" ? "cast" : "work";
    case "people":
      return "person";
    case "libraries":
      if (section === "rows") return "rows";
      if (section === "collections" && action === "new") return "editor";
      return "library";
    case "rows":
      return "rows";
    case "box-sets":
      return "boxSets";
    case "collections":
      return section === "edit" ? "editor" : "collection";
    case "playlists":
      return section === "edit" || id === "new" ? "editor" : "playlists";
    case "my-list":
      return "myList";
    case "not-here":
      return "notHere";
    case "discover":
      return "requests";
    case "settings":
    case "activity":
    case "account":
    case "profiles":
    case "requests":
    case "downloads":
    case "search":
      return first;
  }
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

export function useIdleAhead(page: PageName, ready: boolean) {
  useEffect(() => {
    if (!ready) return;
    if (typeof requestIdleCallback === "function") {
      const asked = requestIdleCallback(() => loadAhead(page), { timeout: 3000 });
      return () => cancelIdleCallback(asked);
    }
    const asked = setTimeout(() => loadAhead(page), 1000);
    return () => clearTimeout(asked);
  }, [page, ready]);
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
  // The link includes the router's base (such as /demo/), its route doesn't.
  const base = useHref("/").replace(/\/$/, "");
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    // The address waited on, or last fetched ahead.
    let waiting: string | null = null;
    const linkOf = (target: EventTarget | null): HTMLAnchorElement | null =>
      target instanceof Element ? target.closest<HTMLAnchorElement>("a[href]") : null;
    const reached = (link: HTMLAnchorElement | null, wait: number) => {
      if (!link || link.origin !== globalThis.location.origin) return;
      if (link.pathname === waiting || !link.pathname.startsWith(`${base}/`)) return;
      const path = link.pathname.slice(base.length);
      const page = pageAt(path);
      if (!page) return;
      clearTimeout(timer);
      waiting = link.pathname;
      timer = setTimeout(() => {
        timer = undefined;
        if (sparing()) return;
        const title = page === "work" ? titleAt(path) : null;
        if (title) void client.prefetchQuery(workQuery(title));
        loadAhead(page);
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
  }, [base, client]);
}
