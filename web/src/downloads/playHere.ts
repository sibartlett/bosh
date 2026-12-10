// Play and a download kept here (specs/web.md#offline-downloads): where
// this device keeps a download of what Play plays, Play plays it when Bosh
// can't be reached (the browser offline, or the server not answering), and
// streams otherwise; the ▾ beside Play offers the other. Casting always
// streams. The client can't tell home from away yet, so away from home
// alone doesn't choose the download (the ▾ does).
import { useSyncExternalStore } from "react";
import { useServerLost } from "../shell/serverReach";
import { useHereOf } from "./collector";
import { playable, type Kept } from "./kept";

/** Where Play plays from: the server's stream, or the download kept here. */
export type PlaysFrom = "stream" | "downloaded";

/**
 * Where Play plays from: the download kept here when there is one, Play
 * plays in this browser (not cast), and Bosh can't be reached; else the
 * stream.
 */
export function playsFrom(here: { kept: boolean; casting: boolean; reachable: boolean }): PlaysFrom {
  return here.kept && !here.casting && !here.reachable ? "downloaded" : "stream";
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
