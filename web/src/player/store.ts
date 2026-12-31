// What plays in this browser now (DESIGN.md#the-player): a work opened at
// its address, kept while the person browses, as the small player, until
// it's closed. Small and free of the player's code, so the shell carries it
// without loading hls.js.
import { useSyncExternalStore } from "react";
import type { Receiver } from "./synchronized";
import type { WhyHere } from "../live/notSent";

/** The room between the small player and what has focus, in pixels. */
export const MINI_GAP = 12;

/** What the page that opened the player chose (`PlayChoice`). */
export interface Opened {
  /** A history marker only. Reloading cannot turn a group into a separate play. */
  synchronized?: boolean;
  title?: string;
  start_ms?: number;
  /** Resume was chosen: from the place, without asking. */
  resume?: boolean;
  copy?: string;
  audio?: number;
  subtitles?: number | null;
  /**
   * Taken from the queue (specs/playback.md#the-queue): the session it
   * follows, whose queue carries on, the entry it plays, and whether
   * autoplay played it.
   */
  replaces?: string;
  entry?: string;
  autoplayed?: boolean;
  /**
   * Played from a playlist or a collection (or a show), whose next titles
   * the queue carries on with: its kind, id, and this title's place in it.
   */
  from?: { kind: "show" | "playlist" | "collection" | "box_set"; id: string; at?: number };
  /** Moved here from another player: the session there, whose queue comes with it. */
  queue_from?: string;
  /** Titles to put in Up next once it plays, in order: a list shuffled. */
  then?: string[];
  /**
   * Streamed in place of a download's player (downloads/DownloadedRoute.tsx):
   * whether that was opened from a page here, so leaving goes back there.
   */
  back?: boolean;
}

/** The work playing, what opened it, and which opening this is: a new one starts afresh. */
export interface Playing {
  receiver?: Receiver;
  work: string;
  opened: Opened | null;
  key: number;
  /** A list started since with this same work: it plays on, and the list's rest (`then`) follows it. */
  list?: Opened;
}

/** What plays now: the copy and tracks, as changed in the player since it opened. */
export interface Choice {
  copy: string;
  audio?: number | null;
  subtitles?: number | null;
}

let playing: Playing | null = null;
let incoming: Playing | null = null;
let openings = 0;
// What plays now, of the work playing; not a change to listen for.
let now: Choice | null = null;
const listeners = new Set<() => void>();

/** A local player can unmount either on a receiver handoff or on Close. */
export const receivingSession = () => playing?.receiver?.plan.session;
export const stagingSession = (id: string) => incoming?.receiver?.plan.session === id;

export function useIncoming() {
  return useSyncExternalStore(
    subscribe,
    () => incoming,
    () => null,
  );
}

/** Keep the current opening mounted until the new one reports playback. */
export function playTogether(receiver: Receiver): boolean {
  const next = { work: receiver.plan.work, opened: null, receiver, key: ++openings };
  if (playing || watchingHere()) {
    receiver.staged = true;
    incoming = next;
    for (const listener of listeners) listener();
    return true;
  }
  set(next);
  return false;
}

export function takeOver(receiver: Receiver) {
  if (incoming?.receiver !== receiver) return;
  if (watchingHere()) setWatching(null);
  receiver.staged = false;
  set(incoming);
}

/** Switch clock ownership without closing or opening a player. */
export function followHere(previous: Receiver | undefined, receiver: Receiver | undefined) {
  if (!playing || playing.receiver !== previous || (receiver && playing.work !== receiver.plan.work)) return false;
  playing = { ...playing, receiver };
  for (const listener of listeners) listener();
  return true;
}

export function discardReceiver(receiver: Receiver, unavailable = false) {
  receiver.close();
  if (watching?.receiver === receiver)
    setWatching(unavailable ? { ...watching, receiver: undefined, stopped: true } : null);
  if (incoming?.receiver === receiver) {
    incoming = null;
    for (const listener of listeners) listener();
  }
  if (playing?.receiver === receiver) set(null, true);
}

function set(next: Playing | null, keepIncoming = false) {
  if (!keepIncoming && incoming) {
    if (incoming !== next) incoming.receiver?.abandon();
    incoming = null;
  }
  if (next?.receiver) playing?.receiver?.close();
  else playing?.receiver?.abandon();
  playing = next;
  now = null;
  for (const listener of listeners) listener();
}

/**
 * Whether `opened` chose something other than what plays: a place to
 * start, or a copy, audio or subtitles other than those playing now (as
 * the player last said; else as it was opened).
 */
function choosesOther(opened: Opened | null, was: Opened | Choice | null): boolean {
  if (!opened) return false;
  // An entry of the queue plays anew, even what plays now.
  if (typeof opened.start_ms === "number" || typeof opened.entry === "string") return true;
  // Played from a collection or a playlist: the queue follows it, or a shuffled list's rest. From its show, it plays on.
  if ((opened.from && opened.from.kind !== "show") || opened.then) return true;
  return otherTracks(opened, was);
}

/** Whether `opened` chose a copy, audio or subtitles other than those playing now. */
function otherTracks(opened: Opened, was: Opened | Choice | null): boolean {
  return (["copy", "audio", "subtitles"] as const).some(
    (key) => opened[key] !== undefined && opened[key] !== was?.[key],
  );
}

/** The player says what plays now of `work`: its copy and tracks. */
export function notePlaying(work: string, choice: Choice) {
  if (playing?.work === work) now = choice;
}

/**
 * Opens `work`. The one playing already plays on, brought back from the
 * corner (Resume, or the corner's own button), unless something else was
 * chosen: a place, a copy or tracks. Another work starts afresh.
 *
 * A list shuffled, or in another order than its own, that starts with the
 * one playing plays it on too, and only what follows it changes: the
 * player puts the rest of the list in its queue.
 */
export function openPlayer(work: string, opened: Opened | null, keptGroup?: () => void) {
  if (playing?.work === work) {
    // The same opening again (an effect run twice) is the one playing.
    if (opened && (playing.opened === opened || playing.list === opened)) return;
    const was = now ?? playing.opened;
    // Shuffle's start, 0, is where its first title begins, not a place chosen in the one playing.
    if (!playing.receiver && session && opened?.then && !opened.start_ms && !otherTracks(opened, was)) {
      playing = { ...playing, list: opened };
      for (const listener of listeners) listener();
      return;
    }
    if (!choosesOther(opened, was)) {
      if (playing.receiver && !playing.receiver.original) keptGroup?.();
      return;
    }
  }
  openings += 1;
  // One thing plays at a time: a channel stops for a film.
  if (watching) setWatching(null);
  set({ work, opened, key: openings });
}

/**
 * Stops what plays and closes the player; given the opening's `key`, only
 * while that one plays, so a player ended as the queue opens the next
 * work doesn't close the one taking its place.
 */
export function closePlayer(key?: number) {
  if (key === undefined || playing?.key === key) set(null);
  else if (incoming?.key === key && incoming.receiver) discardReceiver(incoming.receiver);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

export function usePlaying(): Playing | null {
  return useSyncExternalStore(
    subscribe,
    () => playing,
    () => null,
  );
}

/** Where the player is: its playback session and position, while one plays. */
export interface Position {
  id: string;
  position_ms: number;
}

/** How to ask each stream where it is: one while it plays, two while one takes over from another. */
const positions = new Set<() => Position | null>();

/** The player says how to ask where it is, while it plays; the answer takes it back. */
export function notePosition(source: () => Position | null): () => void {
  positions.add(source);
  return () => void positions.delete(source);
}

/**
 * Where the player is now, for a request that ends what it plays
 * (switching profile): its stop report, which after the request would be
 * refused. The stream playing answers; one getting ready says nothing.
 */
export function lastPosition(): Position | null {
  for (const source of positions) {
    const at = source();
    if (at) return at;
  }
  return null;
}

/**
 * The playback session the player plays now, while something plays: a
 * title's More adds to its queue (specs/web.md#a-title). Null when nothing
 * plays, or it ended.
 */
let session: string | null = null;
const sessionListeners = new Set<() => void>();

/** The player says which session plays now; null once nothing does. */
export function noteSession(id: string | null) {
  if (session === id) return;
  session = id;
  for (const listener of sessionListeners) listener();
}

/** The player that said `id` plays no more: unless another said its own since. */
export function forgetSession(id: string) {
  if (session === id) noteSession(null);
}

export function usePlayingSession(): string | null {
  return useSyncExternalStore(
    (listener) => {
      sessionListeners.add(listener);
      return () => void sessionListeners.delete(listener);
    },
    () => session,
    () => null,
  );
}

/**
 * The channel watched in this browser (specs/web.md#live-tv), kept while
 * the person browses as the small player, as a film is: one thing plays
 * at a time, so opening one closes the other. `key` tells one opening from
 * the next, so changing channel in the player keeps it while opening one
 * from the guide again starts afresh.
 */
export interface Watching {
  stopped?: boolean;
  receiver?: Receiver;
  channel: string;
  /** What the page that opened it knew of the channel, to draw before the server answers. */
  opened: WatchOpened | null;
  /**
   * The device it plays on, by its id as a target of the cast menu: the
   * player is that device's remote (specs/casting.md#live-tv). Null, it
   * plays here.
   */
  on: string | null;
  /** Why it plays here: asked for here, or Play goes to a target that takes no channel (live/notSent.ts); null, Play goes here. */
  whyHere: WhyHere;
  key: number;
}

/** A channel as the guide had it. */
export interface WatchOpened {
  synchronized?: boolean;
  name?: string;
  number?: string | null;
  logo?: boolean;
  group?: string | null;
  /** This browser's live session the cast takes the place of: the channel moving to the device. */
  replaces?: string;
  /** The devices the channel moves from, stopped once it plays on the new one. */
  moveFrom?: string[];
  /** The device plays it already (changed channel there): the remote doesn't ask again. */
  started?: boolean;
  /** The device's name, for its remote while the server hasn't listed it. */
  device?: string;
  /** The live session it plays as there, where the server's answer said it. */
  session?: string;
}

let watching: Watching | null = null;
export const watchingHere = () => watching?.on === null;
export const liveSessionHere = () => watching?.receiver?.plan.session;
const watchListeners = new Set<() => void>();

function setWatching(next: Watching | null) {
  if (watching?.receiver && watching.receiver !== next?.receiver) {
    const receiver = watching.receiver;
    if (receiver.active) receiver.fail(receiver.plan.live?.playback);
    receiver.close();
  }
  watching = next;
  for (const listener of watchListeners) listener();
}

/**
 * Watches `channel`, here or (`on`) on a device whose remote the player
 * becomes: the one watched already goes on (the small player brought
 * back); another starts afresh. A film playing here stops, but not for a
 * remote: nothing plays here then, and the film keeps the small player's
 * corner. `whyHere` as `Watching` has it.
 */
export function openLive(
  channel: string,
  opened: WatchOpened | null,
  on: string | null = null,
  whyHere: WhyHere = null,
  receiver?: Receiver,
) {
  if (receiver) {
    if (playing || incoming) set(null);
    setWatching({ channel, opened, on: null, whyHere: null, key: ++openings, receiver });
    return;
  }
  if (watching?.channel === channel && watching.on === on && !watching.stopped) {
    // Asked for here by now, it stays so; else why it plays here is as when it opened.
    const why = whyHere === "asked" ? whyHere : watching.whyHere;
    if ((opened && !watching.opened) || why !== watching.whyHere)
      setWatching({ ...watching, opened: watching.opened ?? opened, whyHere: why });
    return;
  }
  if ((playing || incoming) && on === null) set(null);
  openings += 1;
  setWatching({ channel, opened, on, whyHere, key: openings });
}

/** Whether the opening `key` still has the player: Autoplay or another device may have put another in its place. */
export const stillOpen = (key: number): boolean => playing?.key === key || watching?.key === key;

/**
 * The address of what has taken the place of a small player that's gone,
 * `of` that kind; null when nothing has. A device's remote may be small
 * beside a film, and never takes its place.
 */
export function openAddress(of: "film" | "channel"): string | null {
  const film = playing && `/play/${playing.work}`;
  const channel = watching && `/live/watch/${watching.channel}${watching.on === null ? "" : `?on=${watching.on}`}`;
  if (of === "channel") return channel ?? film;
  return film ?? (watching?.on === null ? channel : null);
}

/** Stops the channel and closes its player; given `key`, only while that opening plays. */
export function closeLive(key?: number) {
  if (watching && (key === undefined || watching.key === key)) setWatching(null);
}

export function useWatching(): Watching | null {
  return useSyncExternalStore(
    (listener) => {
      watchListeners.add(listener);
      return () => void watchListeners.delete(listener);
    },
    () => watching,
    () => null,
  );
}
