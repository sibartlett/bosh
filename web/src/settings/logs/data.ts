// What Settings → Logs asks the server (specs/ops.md#logs), and the names
// it shows: the logs, their areas and levels, and the filters' window.
import { api, call } from "../../api";
import { t } from "../../i18n";
import type { components } from "../../schema";

export type LogName = "server" | "transcoder";
export type LogLine = components["schemas"]["LogLineView"];
export type LogPage = components["schemas"]["LogPage"];
export type Levels = components["schemas"]["LevelsView"];
export type Raise = components["schemas"]["RaiseView"];
export type RequestLines = components["schemas"]["RequestLines"];

/** Each log's areas, in the page's order (`logs::areas` on the server). */
export const AREAS: Record<LogName, string[]> = {
  server: [
    "requests",
    "signin",
    "scan",
    "metadata",
    "playback",
    "live",
    "jobs",
    "backups",
    "connections",
    "database",
    "server",
  ],
  transcoder: ["streams", "probing", "previews", "hardware", "ffmpeg"],
};

export function areaName(log: string, area: string): string {
  const known = (AREAS as Record<string, string[]>)[log]?.includes(area);
  return known ? t(`settings:logs.areas.${log as LogName}.${area}` as never) : area;
}

const LEVELS = ["error", "warn", "info", "debug", "trace"] as const;
export type Level = (typeof LEVELS)[number];

export function levelName(level: string): string {
  return (LEVELS as readonly string[]).includes(level) ? t(`settings:logs.levels.${level as Level}`) : level;
}

export type LevelChoice = "all" | "info" | "warn" | "error";
export type TimeChoice = "15m" | "hour" | "today" | "day" | "week" | "between";

export interface Filters {
  level: LevelChoice;
  area: string;
  time: TimeChoice;
  /** Between…'s ends, as `datetime-local` has them. */
  from: string;
  to: string;
  find: string;
}

export const FIRST: Filters = { level: "all", area: "all", time: "hour", from: "", to: "", find: "" };

const MINUTE = 60 * 1000;
const SPANS: Partial<Record<TimeChoice, number>> = {
  "15m": 15 * MINUTE,
  hour: 60 * MINUTE,
  day: 24 * 60 * MINUTE,
  week: 7 * 24 * 60 * MINUTE,
};

/** The window asked for, from `now`: since, and until for Between…. */
export function windowOf(filters: Filters, now: Date): { since?: string; until?: string } {
  if (filters.time === "between") {
    const from = filters.from ? new Date(filters.from) : null;
    const to = filters.to ? new Date(filters.to) : null;
    return {
      since: from && !Number.isNaN(from.getTime()) ? from.toISOString() : undefined,
      // A minute's end, so 10:15 holds 10:15:59.
      until: to && !Number.isNaN(to.getTime()) ? new Date(to.getTime() + MINUTE - 1).toISOString() : undefined,
    };
  }
  if (filters.time === "today") {
    const midnight = new Date(now);
    midnight.setHours(0, 0, 0, 0);
    return { since: midnight.toISOString() };
  }
  return { since: new Date(now.getTime() - (SPANS[filters.time] ?? 60 * MINUTE)).toISOString() };
}

/** Whether new lines can come into the window: it ends now. */
export function live(filters: Filters): boolean {
  return filters.time !== "between";
}

/** The filters as the server takes them. */
export function asked(log: LogName, filters: Filters, now: Date) {
  return {
    log,
    level: filters.level === "all" ? undefined : filters.level,
    area: filters.area === "all" ? undefined : filters.area,
    q: filters.find.trim() || undefined,
    ...windowOf(filters, now),
  };
}

export function readPage(log: LogName, filters: Filters, now: Date, before?: string) {
  return call(
    api.GET("/api/v1/server/logs", { params: { query: { ...asked(log, filters, now), before, limit: 200 } } }),
  );
}

/** The address that follows a log from `from`, as server-sent events. */
export function followUrl(log: LogName, filters: Filters, from: string): string {
  const query = new URLSearchParams({ log, from });
  if (filters.level !== "all") query.set("level", filters.level);
  if (filters.area !== "all") query.set("area", filters.area);
  if (filters.find.trim()) query.set("q", filters.find.trim());
  return `/api/v1/server/logs/follow?${query}`;
}

/** The lines from `from` to `to`, as text with placeholders, for a support request. */
export function supportText(log: LogName, filters: Filters, now: Date, from: string, to: string): Promise<string> {
  return call(
    api.GET("/api/v1/server/logs", {
      params: { query: { ...asked(log, filters, now), as: "support", from, to } },
      parseAs: "text",
    }),
  ) as unknown as Promise<string>;
}

/** One line, as text with placeholders. */
export function supportLine(log: string, at: string): Promise<string> {
  return call(
    api.GET("/api/v1/server/logs", {
      params: { query: { log, as: "support", from: at, to: at } },
      parseAs: "text",
    }),
  ) as unknown as Promise<string>;
}

export function requestQuery(id: string) {
  return {
    queryKey: ["logs", "request", id],
    queryFn: () => call(api.GET("/api/v1/server/logs/requests/{id}", { params: { path: { id } } })),
  };
}

export function requestText(id: string): Promise<string> {
  return call(
    api.GET("/api/v1/server/logs/requests/{id}", {
      params: { path: { id }, query: { as: "support" } },
      parseAs: "text",
    }),
  ) as unknown as Promise<string>;
}

export const levelsQuery = {
  queryKey: ["logs", "levels"],
  queryFn: () => call(api.GET("/api/v1/server/logs/levels")),
};

export function raise(log: LogName, area: string | null, level: "debug" | "trace") {
  return call(api.POST("/api/v1/server/logs/levels", { body: { log, area, level } }));
}

export function lower(log: LogName, area: string | null) {
  return call(api.DELETE("/api/v1/server/logs/levels", { params: { query: { log, area: area ?? undefined } } }));
}

/** A request id, as Find takes one to open its lines. */
export function isRequestId(text: string): boolean {
  return /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(text.trim());
}

/** The base level an area goes back to, from the config's levels (`info,scan=debug`). */
export function baseLevel(configured: string, area: string | null): string {
  const entries = configured.split(",").map((e) => e.trim());
  const own = area && entries.find((e) => e.startsWith(`${area}=`));
  if (own) return own.split("=")[1] ?? "info";
  return [...entries].reverse().find((e) => e && !e.includes("=")) ?? "info";
}
