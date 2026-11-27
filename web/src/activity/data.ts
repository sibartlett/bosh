// What Activity's Dashboard and History read (specs/web.md#activity):
// the dashboard's series by hour or day, the server's numbers now (for
// free space), and History's plays, 50 at a time with the filters'
// choices. All of them are for confirmed administrators; api.ts asks for
// the password again when the confirmation has lapsed.
import { keepPreviousData } from "@tanstack/react-query";
import { api, call } from "../api";
import type { components } from "../schema";

export type Range = "24h" | "7d" | "30d";
export const RANGES: readonly Range[] = ["24h", "7d", "30d"];

export type Dashboard = components["schemas"]["DashboardView"];
export type Bucket = components["schemas"]["BucketView"];
export type ServerNumbers = components["schemas"]["ServerNumbers"];
export type Disk = components["schemas"]["DiskView"];
export type HistoryPage = components["schemas"]["HistoryView"];
export type Play = components["schemas"]["PlayView"];
export type Keep = "3m" | "1y" | "2y" | "forever";
export const KEEPS: readonly Keep[] = ["3m", "1y", "2y", "forever"];

/** The dashboard over a range; a new minute's averages come each minute. */
export function dashboardQuery(range: Range) {
  return {
    queryKey: ["activity", "dashboard", range],
    queryFn: () => call(api.GET("/api/v1/activity/dashboard", { params: { query: { range } } })),
    refetchInterval: 60_000,
  };
}

/** The server's numbers now; free space moves slowly, so each minute. */
export const serverQuery = {
  queryKey: ["activity", "server"],
  queryFn: () => call(api.GET("/api/v1/activity/server")),
  refetchInterval: 60_000,
};

/** History's filters, as the address has them: ids, or a device's name. */
export type HistoryFilter = { profile?: string; library?: string; device?: string };

/** History's pages, newest first; each names where the next starts. */
export function historyQuery(filter: HistoryFilter) {
  return {
    queryKey: ["activity", "history", filter],
    queryFn: ({ pageParam }: { pageParam: string | undefined }) =>
      call(api.GET("/api/v1/activity/history", { params: { query: { ...filter, before: pageParam } } })),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last: HistoryPage) => last.next ?? undefined,
    // The filters stay on screen, with what they showed, while the next
    // filter's plays come.
    placeholderData: keepPreviousData,
  };
}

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
