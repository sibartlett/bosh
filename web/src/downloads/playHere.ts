// Play and a download kept here (specs/web.md#offline-downloads): where
// this device keeps a download of what Play plays, Play plays it when Bosh
// can't be reached (the browser offline, or the server not answering) or
// the server says the device is away from home, and streams at home; the
// ▾ beside Play offers the other. Casting always streams.
import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { useServerLost } from "../shell/serverReach";
import { meQuery } from "../signin/session";
import { useHereOf } from "./collector";
import { playable, type Kept } from "./kept";

/** Where Play plays from: the server's stream, or the download kept here. */
export type PlaysFrom = "stream" | "downloaded";

/**
 * Where Play plays from: the download kept here when there is one, Play
 * plays in this browser (not cast), and Bosh can't be reached or the
 * device is away from home; else the stream.
 */
export function playsFrom(here: { kept: boolean; casting: boolean; reachable: boolean; away: boolean }): PlaysFrom {
  return here.kept && !here.casting && (!here.reachable || here.away) ? "downloaded" : "stream";
}

/** What plays after an episode while Bosh answers: a download kept here, a stream, or nothing. */
export type NextPlay = { download: string } | { stream: string } | null;

/** The address that plays `work`'s download in the online app. */
export const downloadedPath = (work: string) => `/play/${work}/downloaded`;

/** The download of `work` among `kept` that plays here now. */
export const keptFor = (kept: readonly Kept[], work: string, now = Date.now()): Kept | null =>
  kept.find((k) => k.work === work && playable(k, now)) ?? null;

/** The download of `work` this profile keeps here and can play, drawn again as downloads change. */
export function useKeptHere(work: string): Kept | null {
  return useHereOf((here) => keptFor(here.kept, work));
}

const hearOnline = (changed: () => void) => {
  window.addEventListener("online", changed);
  window.addEventListener("offline", changed);
  return () => {
    window.removeEventListener("online", changed);
    window.removeEventListener("offline", changed);
  };
};

/** Whether Bosh can be reached, as far as the page knows: the browser online and the server bar not saying otherwise. */
export function useReachable(): boolean {
  const online = useSyncExternalStore(hearOnline, () => navigator.onLine !== false);
  const lost = useServerLost();
  return online && !lost;
}

/**
 * Whether the server last said this device is away from home (`/me`'s
 * `server.home`). Who's signed in is asked again on a return to the window,
 * on coming back online and when the server answers again after it was
 * lost, so a change of network is noticed then.
 * Not known (not signed in, or the offline app): at home.
 */
export function useAway(): boolean {
  // Only the flag, so a change elsewhere in who's signed in draws nothing again.
  return useQuery({ ...meQuery, enabled: false, select: awayOf }).data ?? false;
}

const awayOf = (me: { server?: { home?: boolean } }) => me.server?.home === false;
