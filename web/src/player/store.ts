// What plays in this browser now (DESIGN.md#the-player): a work opened at
// its address, kept while the person browses, as the small player, until
// it's closed. Small and free of the player's code, so the shell carries it
// without loading hls.js.
import { useSyncExternalStore } from "react";

/** What the page that opened the player chose (`PlayChoice`). */
export interface Opened {
  title?: string;
  start_ms?: number;
  /** Resume was chosen: from the place, without asking. */
  resume?: boolean;
  copy?: string;
  audio?: number;
  subtitles?: number | null;
}

/** The work playing, what opened it, and which opening this is: a new one starts afresh. */
export interface Playing {
  work: string;
  opened: Opened | null;
  key: number;
}

let playing: Playing | null = null;
let openings = 0;
const listeners = new Set<() => void>();

function set(next: Playing | null) {
  playing = next;
  for (const listener of listeners) listener();
}

/** Whether `opened` chose what to play: where to start, a copy, audio or subtitles. */
function chooses(opened: Opened | null): boolean {
  return !!opened && (typeof opened.start_ms === "number" || opened.copy !== undefined || opened.audio !== undefined || opened.subtitles !== undefined);
}

/**
 * Opens `work`. The one playing already plays on, brought back from the
 * corner (Resume, or the corner's own button), unless something else was
 * chosen: a place, a copy or tracks. Another work starts afresh.
 */
export function openPlayer(work: string, opened: Opened | null) {
  // The same opening again (an effect run twice) is the one playing.
  if (playing?.work === work && (playing.opened === opened || !chooses(opened))) return;
  openings += 1;
  set({ work, opened, key: openings });
}

/** Stops what plays and closes the player. */
export function closePlayer() {
  if (playing) set(null);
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
