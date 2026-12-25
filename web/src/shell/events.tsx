// The event stream (specs/api.md#events, specs/web.md#shape): one per
// signed-in page, held above the shell and the player alike (App.tsx), so
// moving between them keeps it. What it says refreshes what changed:
// a library added, changed or removed; a scan joining or leaving the
// queue, so a library's card and page say it waits without asking on a
// timer; a scan's end, for its status and its folders in Settings; works
// changed (found or lost by a scan, matched, their pictures fetched,
// refreshed in their library's language), told once for every library
// they're in; the profile's own marks and place
// on a work, from another tab, a play or a Jellyfin app; Home's rows, and a
// library's home's, arranged or their collections' works changed; and the profile's
// theme, fonts, text size and picture, chosen on another screen; for administrators,
// Activity's sessions as they change; and a stop of what this profile plays,
// for the player to say who stopped it; seek previews made for a file
// this profile plays, for the player's seek bar; a channel of this profile's
// ended by someone else, for the live player to say why; and a channel it
// cast that stopped, for the remote and the cast menu to say why. While a library is scanned its pages ask again every few seconds,
// as what it finds arrives as it goes; once it ends they stop.
//
// The client opens the stream again itself whenever it drops, from the
// last event seen, and gets what it missed, or `reset`, which reloads
// what's shown. It waits longer each time it fails in a row, and asks who's
// signed in, so an ended session goes to sign-in rather than asking on;
// once the server answers again after it didn't (the server bar's check,
// or the browser back online), it tries at once.
// A hidden page lets its stream go and opens it again when it's shown:
// browsers allow a server only a few connections at once over HTTP/1.1,
// and a stream held by each tab left open would use them up. A page left
// for another address lets it go too (`pagehide`): Chrome and Edge may keep
// it whole for a minute, to show again on Back, and its stream with it, so
// a few such loads in a row left the next one no connection for its
// requests. Shown again (`pageshow`), it opens the stream from the last
// event seen, which brings what it missed; until then it counts as down.
import { useQueryClient, type QueryClient, type QueryKey } from "@tanstack/react-query";
import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { streamsEvents, type Me } from "../api";
import { streamFor } from "../askedAs";
import type { components } from "../schema";
import { meQuery } from "../signin/session";
import { needsMatchKey } from "../waiting";
import { titleLists, watchChanges } from "../watchState";
import { refreshList, refreshRating } from "../myList/myList";
import { LIVE_ENDED_EVENT } from "../live/watch";
import { noteCastStopped, type CastStopped } from "../live/cast";
import { known } from "./look";
import { CHANGED as DOWNLOADS_CHANGED } from "../downloads/collector";
import { savingRows } from "../collections/data";
import { optionsQuery, refreshRequests } from "../requests/data";
import { onceAnswered, readAgain } from "../queries";

/** How long after the stream drops it's opened again, at first. */
export const reopenAfter = 5000;
/** How long at most between tries, failing in a row. */
export const reopenAtMost = 30_000;

/** The event types the server sends (crates/api/openapi.json). */
type EventName = components["schemas"]["EventType"];
/** Every type, so the last event's id moves on whatever it was. */
const names: Record<EventName, true> = {
  reset: true,
  server_stopping: true,
  connection_health: true,
  library_changed: true,
  works_changed: true,
  box_set_changed: true,
  scan_started: true,
  scan_finished: true,
  scan_queued: true,
  work_changed: true,
  notification: true,
  backups_changed: true,
  moving_in_changed: true,
  profile_changed: true,
  activity_session: true,
  playback_stopped: true,
  live_session_ended: true,
  cast_stopped: true,
  recording_changed: true,
  schedule_changed: true,
  previews_ready: true,
  conversion_changed: true,
  activity_downloads: true,
  home_changed: true,
  want_changed: true,
};

/** What a `playback_stopped` event says: the session an administrator stopped, who, and their message. */
export interface StoppedNote {
  session: string;
  by: string;
  message: string | null;
}

/** The window event the player hears a stop by, sent as the stream says one. */
export const STOPPED_EVENT = "bosh:playback-stopped";

/** What a `previews_ready` event says: a session of this profile's, and its file's seek previews, as the play answer gives them. */
export interface PreviewsNote {
  session: string;
  previews: components["schemas"]["PreviewsAnswer"];
}

/** The window event the player hears seek previews made while it plays by. */
export const PREVIEWS_EVENT = "bosh:previews-ready";

/**
 * Whether the stream is open: Activity's Live. `lostAt` is when it last
 * dropped, while it's down; `retry` opens it again now.
 */
export interface LiveState {
  open: boolean;
  lostAt: number | null;
  retry: () => void;
}
const Live = createContext<LiveState>({ open: true, lostAt: null, retry: () => {} });

/** Whether the event stream is open, for Activity's Live. */
export function useLive(): LiveState {
  return useContext(Live);
}

/** The libraries being scanned now, by their ids. */
const Scanning = createContext<ReadonlySet<string>>(new Set());
/** How many of each library's, and each location's, scans have ended since the page loaded, by its id. */
const Ended = createContext<ReadonlyMap<string, number>>(new Map());

/** The libraries being scanned now, by their ids, as the event stream says. */
export function useScanning(): ReadonlySet<string> {
  return useContext(Scanning);
}

/**
 * The scans running now: each one's library, by the scan's own number
 * (its location's id goes to administrators alone).
 */
const Running = createContext<ReadonlyMap<string, string>>(new Map());

/**
 * `library`'s scans: how many run now, and how many have ended since the
 * page loaded, counted, so a scan that starts and ends between two renders
 * still counts.
 */
export function useScans(library: string): { running: number; ended: number } {
  const running = [...useContext(Running).values()].filter((of) => of === library).length;
  return { running, ended: useContext(Ended).get(library) ?? 0 };
}

/** How many of `location`'s scans have ended since the page loaded. */
export function useLocationScansEnded(location: string): number {
  return useContext(Ended).get(location) ?? 0;
}

/**
 * What shows titles, but for each library's own pages: as titles change,
 * come or go, any of these may show one that did. Only those on screen are
 * read at once; the rest as they're next shown.
 */
const SHOWS_TITLES: readonly QueryKey[] = [
  ["home"],
  ["work"],
  // A show's page, its seasons and what's next.
  ["show"],
  ["season"],
  // Collections and playlists, whose rules may now take them in or leave them out, among them.
  ...titleLists,
  // Their covers, and how many titles each has.
  ["collections"],
  // What's left waiting for a match, or to be checked.
  needsMatchKey,
  ["settings", "close-calls"],
];

/** Titles changed, came or went: what shows them is read again. */
function refreshTitles(client: QueryClient) {
  for (const queryKey of SHOWS_TITLES) void client.invalidateQueries({ queryKey });
}

/** `library`'s home and its grid, whatever it's filtered by, are read again. */
function refreshLibrary(client: QueryClient, library: string) {
  void client.invalidateQueries({ queryKey: ["library-home", library] });
  void client.invalidateQueries({ queryKey: ["works", library], exact: true });
  void client.invalidateQueries({ queryKey: ["works", library, "filtered"] });
}

/** `library`'s folders in Settings, with their files, and the files with problems, are read again. */
function refreshFolders(client: QueryClient, library: string) {
  void readAgain(client, ["settings", "library", library]);
  void client.invalidateQueries({ queryKey: ["settings", "problems"] });
}

/** The library or libraries an event names, if it does. */
function named(libraries: unknown): string[] | undefined {
  if (typeof libraries === "string") return [libraries];
  return Array.isArray(libraries) ? libraries.filter((l): l is string => typeof l === "string") : undefined;
}

/** A `library_changed`; with `files`, its folders or the files in them did. */
function libraryChanged(client: QueryClient, library: unknown, files: boolean) {
  void client.invalidateQueries({ queryKey: ["libraries"] });
  if (typeof library === "string" && files) {
    // Works that went or came with them have a `works_changed`, which
    // reads what shows titles.
    refreshFolders(client, library);
    return;
  }
  void client.invalidateQueries({ queryKey: ["home"] });
  if (typeof library === "string") refreshLibrary(client, library);
}

/**
 * A `works_changed`, of each library in `libraries` (none, when only works
 * in no library changed), or of every library without them. One event names
 * every library a change touched, so each query is asked again once.
 */
function worksChanged(client: QueryClient, libraries: readonly string[] | undefined) {
  refreshTitles(client);
  if (libraries) {
    if (libraries.length > 0) void client.invalidateQueries({ queryKey: ["libraries"], exact: true });
    for (const one of libraries) {
      refreshLibrary(client, one);
      void client.invalidateQueries({ queryKey: ["scan", one] });
    }
  } else {
    void client.invalidateQueries({
      predicate: (query) =>
        query.queryKey[0] === "works" && (query.queryKey.length === 2 || query.queryKey[2] === "filtered"),
    });
    void client.invalidateQueries({ queryKey: ["library-home"] });
    void client.invalidateQueries({ queryKey: ["scan"] });
  }
  // What each profile sees, counted by library, and a title checked against its limits.
  void client.invalidateQueries({
    predicate: (query) =>
      query.queryKey[0] === "limits" && (query.queryKey[2] === "sees" || query.queryKey[2] === "check"),
  });
}

/** Anything may have changed: a scan's end too, since its status or its folder was first asked for ({@link readAgain}). */
function everythingChanged(client: QueryClient) {
  void Promise.all([
    client.cancelQueries({ queryKey: ["scan"] }),
    client.cancelQueries({ queryKey: ["settings", "library"] }),
  ]).then(() => client.invalidateQueries());
}

/**
 * The events of `profile`: a switch of profile opens the stream afresh, as
 * the new one. None while there's no profile (no one signed in yet).
 */
export function Events({ profile, children }: { profile: string | undefined; children: ReactNode }) {
  const client = useQueryClient();
  // The scans running: each one's library, by its number.
  const [scans, setScans] = useState<ReadonlyMap<string, string>>(() => new Map());
  const [ended, setEnded] = useState<ReadonlyMap<string, number>>(() => new Map());
  const [live, setLive] = useState<{ open: boolean; lostAt: number | null }>({ open: true, lostAt: null });
  const retry = useRef<() => void>(() => {});
  useEffect(() => {
    if (!profile || !streamsEvents()) return;
    let last: string | null = null;
    let source: EventSource | null = null;
    let reopen: ReturnType<typeof setTimeout> | undefined;
    // How long the next try waits; back to the first wait once one opens.
    let wait = reopenAfter;
    // When the next try is due, while one waits.
    let due: number | null = null;
    // Left for another address, and perhaps kept to show again on Back:
    // nothing opens the stream until the page is shown again.
    let away = false;
    const watched = watchChanges(client);
    const handle = (name: EventName, data: Record<string, unknown>) => {
      const { library, location } = data;
      // A scan's number, the same in its start and its end.
      const scan = typeof data.scan === "number" || typeof data.scan === "string" ? String(data.scan) : undefined;
      switch (name) {
        case "reset":
          // The scans running follow it.
          setScans(new Map());
          onceAnswered(client, undefined, () => everythingChanged(client));
          return;
        case "library_changed":
          onceAnswered(client, named(library), () => libraryChanged(client, library, data.files === true));
          return;
        case "works_changed":
          onceAnswered(client, named(data.libraries), () => worksChanged(client, named(data.libraries)));
          return;
        case "notification":
          void client.invalidateQueries({ queryKey: ["notifications"] });
          return;
        case "home_changed":
          // A collection on Home, or on the library's home, changed (its
          // works, their order, its title), or rows were arranged: the homes,
          // and the rows administrators arrange, so a save starts from them;
          // but not while this page saves an arrangement, which keeps its own
          // order until its last save's answer brings the server's.
          void client.invalidateQueries({ queryKey: ["home"] });
          void client.invalidateQueries({
            queryKey: typeof library === "string" ? ["library-home", library] : ["library-home"],
          });
          if (!savingRows()) void client.invalidateQueries({ queryKey: ["rows"] });
          return;
        case "box_set_changed":
          // Its page, the lists and a film's page that show it, and search.
          void client.invalidateQueries({ queryKey: ["box-sets"] });
          void client.invalidateQueries({ queryKey: ["search"] });
          return;
        case "work_changed":
          if (typeof data.work === "string") {
            const fields = Array.isArray(data.fields)
              ? data.fields.filter((f): f is string => typeof f === "string")
              : undefined;
            // My List and the rating show on the work, the list and Home; the rest is its watch state.
            const own: string[] = fields?.filter((f) => f === "my_list" || f === "rating") ?? [];
            if (own.includes("my_list")) void refreshList(client, data.work);
            if (own.includes("rating")) void refreshRating(client, data.work);
            if (own.length === 0 || own.length < (fields?.length ?? 0))
              watched.changed(
                data.work,
                fields?.filter((f) => !own.includes(f)),
              );
          }
          return;
        case "scan_started":
          if (typeof library !== "string" || scan === undefined) return;
          setScans((was) => (was.get(scan) === library ? was : new Map(was).set(scan, library)));
          // Its status, which is asked for again while it runs.
          void readAgain(client, ["scan", library]);
          return;
        case "scan_queued":
          // A folder's scan joined or left the queue: the library's status,
          // and its folders in Settings, which say it's queued.
          if (typeof library !== "string") return;
          onceAnswered(client, [library], () => {
            void readAgain(client, ["scan", library]);
            void readAgain(client, ["settings", "library", library]);
          });
          return;
        case "scan_finished":
          if (typeof library !== "string" || scan === undefined) return;
          setScans((was) => {
            if (!was.has(scan)) return was;
            const now = new Map(was);
            now.delete(scan);
            return now;
          });
          setEnded((was) => {
            const now = new Map(was).set(library, (was.get(library) ?? 0) + 1);
            // Administrators', who get the location.
            return typeof location === "string" ? now.set(location, (was.get(location) ?? 0) + 1) : now;
          });
          // In Settings, whatever it found: its status, its folders' last
          // check and counts, and what it couldn't read. Titles it changed
          // have a `works_changed` of their own.
          onceAnswered(client, [library], () => {
            void readAgain(client, ["scan", library]);
            refreshFolders(client, library);
          });
          return;
        case "profile_changed": {
          // Chosen on another screen: this one redraws in it (App.tsx draws
          // who's signed in's), and the user menu shows the picture at once.
          if (typeof data.profile !== "string") return;
          const appearance =
            data.appearance && typeof data.appearance === "object" ? { appearance: known(data.appearance) } : {};
          // An address, or null for none (left out when only the appearance changed: as it was).
          const picture =
            typeof data.picture === "string"
              ? { picture: data.picture }
              : data.picture === null
                ? { picture: undefined }
                : {};
          client.setQueryData<Me>(meQuery.queryKey, (me) =>
            me && me.profile.id === data.profile
              ? { ...me, profile: { ...me.profile, ...appearance, ...picture } }
              : me,
          );
          void client.invalidateQueries({ queryKey: ["profile", data.profile] });
          // The switcher's faces, and the account's page.
          if ("picture" in data) void client.invalidateQueries({ queryKey: ["account", "picks"] });
          // What its limits let it see changed: who's signed in is asked again, and
          // what was shown under the limits before goes (screens.ts).
          if (data.limits === true) void client.invalidateQueries({ queryKey: ["me"] });
          // Its language, or the one it's shown in, changed: who's signed in is asked
          // again, and the page is shown in what that says (App.tsx).
          if (data.languages === true) void client.invalidateQueries({ queryKey: ["me"] });
          return;
        }
        case "activity_session":
          // A session started, changed or ended: Activity's Now playing asks again.
          void client.invalidateQueries({ queryKey: ["activity", "sessions"] });
          // And Users' Watching now, which counts each account's playing profiles.
          void client.invalidateQueries({ queryKey: ["accounts"], exact: true });
          return;
        case "playback_stopped":
          // An administrator stopped one of this profile's: the player, if it's this browser's, says so.
          if (typeof data.session === "string" && typeof data.by === "string") {
            const detail: StoppedNote = {
              session: data.session,
              by: data.by,
              message: typeof data.message === "string" ? data.message : null,
            };
            globalThis.dispatchEvent(new CustomEvent(STOPPED_EVENT, { detail }));
          }
          return;
        case "previews_ready":
          // Made while one of this profile's sessions plays: the player, if it's this browser's, shows them from its next look.
          if (typeof data.session === "string" && data.previews && typeof data.previews === "object") {
            const previews = data.previews as Record<string, unknown>;
            if (Array.isArray(previews.sheets) && previews.sheets.every((s) => typeof s === "string")) {
              const detail = { session: data.session, previews } as unknown as PreviewsNote;
              globalThis.dispatchEvent(new CustomEvent(PREVIEWS_EVENT, { detail }));
            }
          }
          return;
        case "live_session_ended":
          // One of this profile's channels ended other than by its player (taken over, a recording, offline): the player says why.
          if (typeof data.session === "string" && typeof data.reason === "string") {
            globalThis.dispatchEvent(new CustomEvent(LIVE_ENDED_EVENT, { detail: data }));
          }
          return;
        case "cast_stopped":
          // A channel this profile cast stopped other than by its doing: the cast menu keeps a row, and the remote says why.
          if (
            typeof data.device === "string" &&
            typeof data.reason === "string" &&
            data.channel &&
            typeof data.channel === "object"
          ) {
            noteCastStopped(data as unknown as CastStopped);
          }
          return;
        case "recording_changed":
        case "schedule_changed":
          // A recording started, ended or was deleted, or the schedule was worked out again: Recordings, the guide's marks and Record ask again.
          void client.invalidateQueries({ queryKey: ["live", "recordings"] });
          return;
        case "moving_in_changed":
          // The move from Plex went on a step, waits, stopped or ended: Moving in, Home's line and Tasks ask again.
          void client.invalidateQueries({ queryKey: ["moving-in"], exact: true });
          void client.invalidateQueries({ queryKey: ["home"] });
          void client.invalidateQueries({ queryKey: ["activity", "jobs"] });
          return;
        case "conversion_changed":
          // A download was queued, converted, collected or removed: the controls and Downloads ask again, and this device
          // checks in. Only further on (`progress`), there's nothing to check in for.
          if (data.progress === true) {
            void client.invalidateQueries({ queryKey: ["downloads", "list"], exact: true });
            return;
          }
          void client.invalidateQueries({ queryKey: ["downloads"] });
          window.dispatchEvent(new Event(DOWNLOADS_CHANGED));
          return;
        case "activity_downloads":
          // The download queue moved on: Activity's Downloads asks again; only further on, its count stays.
          void client.invalidateQueries({ queryKey: ["activity", "downloads"], exact: data.progress === true });
          return;
        case "want_changed":
          // A request moved on, arrived or went: the requests, and the pages that show their state.
          refreshRequests(client);
          if (data.state === "met" || data.state === "removed") {
            void client.invalidateQueries({ queryKey: ["work"] });
            void client.invalidateQueries({ queryKey: ["show"] });
            void client.invalidateQueries({ queryKey: ["season"] });
          }
          return;
        case "connection_health":
          void client.invalidateQueries({ queryKey: ["notification-services"] });
          void client.invalidateQueries({ queryKey: ["destinations"] });
          // Where requests can go, and the connections administrators see.
          void client.invalidateQueries({ queryKey: optionsQuery.queryKey });
          void client.invalidateQueries({ queryKey: ["settings", "connections"] });
          // A metadata provider added or removed: what Settings' list says the works waiting wait for.
          void client.invalidateQueries({ queryKey: [...needsMatchKey, "pages"] });
          return;
        case "backups_changed": {
          // The restart can come before the next read, even on the ready event.
          const { restore, keys } = data;
          const backups = { queryKey: ["settings", "backups"], exact: true };
          if (typeof restore === "string" && typeof keys === "boolean" && client.getQueryData(backups.queryKey)) {
            const active = { ...backups, type: "active" } as const;
            void client.cancelQueries(active);
            client.setQueriesData<components["schemas"]["BackupsPage"]>(
              active,
              (page) => page && { ...page, restoring: restore, restoring_keys: keys },
            );
            // Only a read says whether someone must restart the server to finish.
            if (restore === "ready") void client.invalidateQueries(active);
            return;
          }
          // A backup's stage, the file it made or why it failed, or the settings: Settings → Backups asks again.
          void client.invalidateQueries(backups);
          return;
        }
        default:
          return;
      }
    };
    const close = () => {
      clearTimeout(reopen);
      source?.close();
      source = null;
    };
    const open = () => {
      close();
      due = null;
      // A stream that starts afresh begins with the scans running.
      if (last === null) setScans(new Map());
      const stream = new EventSource(
        streamFor(profile, last === null ? "/api/v1/events" : `/api/v1/events?after=${encodeURIComponent(last)}`),
      );
      source = stream;
      let opened = false;
      stream.addEventListener("open", () => {
        opened = true;
        wait = reopenAfter;
        setLive({ open: true, lostAt: null });
      });
      for (const name of Object.keys(names) as EventName[]) {
        stream.addEventListener(name, (event) => {
          const message = event as MessageEvent<string>;
          if (message.lastEventId) last = message.lastEventId;
          let data: unknown;
          try {
            data = JSON.parse(message.data);
          } catch {
            return;
          }
          if (data && typeof data === "object") handle(name, data as Record<string, unknown>);
        });
      }
      stream.onerror = () => {
        if (source !== stream) return;
        // Opened again from here, not by the browser: its own try would ask
        // from this address's `after`, not the last event seen since.
        close();
        // Activity's Live: when it dropped, kept through the tries that follow.
        setLive((was) => (was.open ? { open: false, lostAt: Date.now() } : was));
        // Refused rather than dropped: perhaps the session ended.
        if (!opened) void client.invalidateQueries({ queryKey: ["me"] });
        later(wait);
        wait = Math.min(wait * 2, reopenAtMost);
      };
    };
    const later = (after: number) => {
      clearTimeout(reopen);
      due = Date.now() + after;
      reopen = setTimeout(open, after);
    };
    // Shown again: a try that was waiting keeps its time.
    const shown = () => {
      if (document.visibilityState === "hidden") {
        close();
        return;
      }
      if (source) return;
      // Shown without `pageshow` after `pagehide` (a browser that pairs
      // them otherwise): back all the same.
      if (away) {
        returned();
        return;
      }
      if (due !== null && due > Date.now()) later(due - Date.now());
      else open();
    };
    // The server answering again, while a try waits: now, from the start.
    const back = () => {
      if (source || away || due === null || document.visibilityState === "hidden") return;
      wait = reopenAfter;
      open();
    };
    // Only an answer after the check failed: it's asked again on every
    // return to the page, which isn't the server coming back.
    let lost = false;
    const answered = client.getQueryCache().subscribe((event) => {
      if (event.type !== "updated" || event.query.queryKey[0] !== "server") return;
      if (event.action.type === "error") lost = true;
      if (event.action.type === "success" && lost) {
        lost = false;
        back();
      }
    });
    // Activity's Try now: at once, from the last event seen.
    retry.current = () => {
      if (source || away || document.visibilityState === "hidden") return;
      wait = reopenAfter;
      open();
    };
    // The page left for another address: its stream goes, and so does a
    // try that was waiting. Activity's Live says it's down from now.
    const left = () => {
      away = true;
      close();
      due = null;
      setLive((was) => (was.open ? { open: false, lostAt: Date.now() } : was));
    };
    // The page shown again after it was left (Back, from the browser's
    // cache): at once, from the last event seen, as after any drop. A
    // stream that had no event yet starts afresh and can't say what it
    // missed, so what's shown is asked for again, as after `reset`.
    const returned = () => {
      if (!away) return;
      away = false;
      if (last === null) everythingChanged(client);
      // Hidden still: opened as it's shown, as any hidden page's.
      if (document.visibilityState === "hidden") return;
      wait = reopenAfter;
      open();
    };
    document.addEventListener("visibilitychange", shown);
    globalThis.addEventListener("online", back);
    globalThis.addEventListener("pagehide", left);
    globalThis.addEventListener("pageshow", returned);
    if (document.visibilityState !== "hidden") open();
    return () => {
      answered();
      document.removeEventListener("visibilitychange", shown);
      globalThis.removeEventListener("online", back);
      globalThis.removeEventListener("pagehide", left);
      globalThis.removeEventListener("pageshow", returned);
      close();
      watched.stop();
    };
  }, [client, profile]);
  const libraries = useMemo(() => new Set(scans.values()), [scans]);
  const liveState = useMemo<LiveState>(() => ({ ...live, retry: () => retry.current() }), [live]);
  return (
    <Scanning.Provider value={libraries}>
      <Running.Provider value={scans}>
        <Ended.Provider value={ended}>
          <Live.Provider value={liveState}>{children}</Live.Provider>
        </Ended.Provider>
      </Running.Provider>
    </Scanning.Provider>
  );
}
