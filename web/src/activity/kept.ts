// How long History keeps plays (Settings → Server → History), apart from
// the rest of Activity's data: Settings reads it without Activity's words.
import { api, call } from "../api";

export type Keep = "3m" | "1y" | "2y" | "forever";
export const KEEPS: readonly Keep[] = ["3m", "1y", "2y", "forever"];

/** How long plays are kept (Settings → Server → History). */
export const historyKeptQuery = {
  queryKey: ["settings", "history"],
  queryFn: () => call(api.GET("/api/v1/server/history")),
};

export function isKeep(value: string): value is Keep {
  return (KEEPS as readonly string[]).includes(value);
}

/** Whether keeping `next` removes plays kept under `now`. */
export function shortens(now: Keep, next: Keep): boolean {
  return KEEPS.indexOf(next) < KEEPS.indexOf(now);
}
