import type { components } from "../web/src/schema";
import { json } from "./respond";

type Schema = components["schemas"];
type Log = "server" | "transcoder";
type Level = "error" | "warn" | "info";
type Event = [minutesAgo: number, log: Log, level: Level, area: string, message: string, route?: string];

const request = "d2ef25c4-c46c-40c3-9c95-a985bc69fb00";
const events: Event[] = [
  [42, "server", "info", "server", "Bosh started"],
  [41.9, "server", "info", "database", "Opened the catalog database"],
  [41.8, "transcoder", "info", "ffmpeg", "Started FFmpeg 7.1"],
  [41.7, "transcoder", "info", "hardware", "Intel Quick Sync encoders ready for H.264 and HEVC"],
  [41.6, "server", "info", "playback", "Connected to the transcoder"],
  [35, "server", "info", "scan", "Started scanning Movies and TV Shows"],
  [34.6, "server", "info", "metadata", "TMDB connection is online"],
  [34.4, "transcoder", "info", "probing", "Read duration, video and audio tracks for Coffee Run"],
  [34, "server", "info", "scan", "Library scan finished with 3 playable files"],
  [22, "server", "warn", "live", "The programme guide refresh timed out. Using the previous guide"],
  [21, "server", "info", "live", "Refreshed the guide for Animation Shorts"],
  [11, "transcoder", "info", "previews", "Finished making seek previews for Llama Drama"],
  [8, "server", "info", "signin", "Opened the household session"],
  [4, "server", "info", "requests", "Asked to play Coffee Run", "POST /api/v1/play"],
  [3.99, "transcoder", "info", "probing", "Confirmed H.264 video and AAC audio for Coffee Run", "POST /api/v1/play"],
  [3.98, "server", "info", "playback", "Started Coffee Run with Direct Play", "POST /api/v1/play"],
  [1, "server", "info", "live", "Tuned to 101 Animation Shorts"],
];
const levels = ["error", "warn", "info", "debug", "trace"];

export function demoLogs(started: number) {
  const lines = events.map(([minutes, log, level, area, message, route], index): Schema["LogLineView"] => ({
    at: `0000000000000001-${index + 1}`,
    time: new Date(started - minutes * 60_000).toISOString(),
    log,
    level,
    area,
    message,
    fields: {},
    ...(route ? { route, request } : {}),
  }));
  const place = (at: string | null, fallback: number) => (at ? lines.findIndex((line) => line.at === at) : fallback);
  const reaches = (log: Log) => lines.find((line) => line.log === log)?.time;

  return ({ pathname, searchParams: query }: URL): Response | undefined => {
    const requestPath = /^\/api\/v1\/server\/logs\/requests\/([^/]+)$/.exec(pathname);
    if (requestPath)
      return json({
        lines: lines.filter((line) => line.request === requestPath[1]),
        server_reaches: reaches("server"),
        transcoder_reaches: reaches("transcoder"),
      } satisfies Schema["RequestLines"]);
    if (pathname !== "/api/v1/server/logs") return;

    const log = query.get("log") === "transcoder" ? "transcoder" : "server";
    const area = query.get("area");
    const since = query.get("since");
    const until = query.get("until");
    const search = query.get("q")?.trim().toLowerCase();
    const maxLevel = levels.indexOf(query.get("level") ?? "");
    const before = place(query.get("before"), lines.length);
    const window = lines.filter(
      (line, index) =>
        index < before &&
        line.log === log &&
        (!area || line.area === area) &&
        (!since || line.time >= since) &&
        (!until || line.time <= until) &&
        (!search || `${line.message} ${line.route ?? ""} ${line.request ?? ""}`.toLowerCase().includes(search)),
    );
    const matching = window.filter((line) => maxLevel < 0 || levels.indexOf(line.level) <= maxLevel);

    if (query.get("as") === "support") {
      const from = place(query.get("from"), 0);
      const to = place(query.get("to"), lines.length - 1);
      const range = new Set(lines.slice(from, to + 1));
      return new Response(
        matching
          .filter((line) => range.has(line))
          .map(
            ({ time, level, area, message }) =>
              `${time} ${level} ${area} ${message.replaceAll("Coffee Run", "<title>").replaceAll("Llama Drama", "<title>").replaceAll("101 Animation Shorts", "<channel>")}`,
          )
          .join("\n"),
      );
    }

    const limit = Math.max(1, Math.min(1000, Number(query.get("limit")) || 200));
    const page = matching.slice(-limit);
    return json({
      lines: page,
      earlier: page.length < matching.length ? page[0]?.at : null,
      end: lines.at(-1)!.at,
      exists: true,
      reaches: reaches(log),
      file: log === "server" ? "logs/bosh.log" : "logs/transcoder.log",
      ...(log === "transcoder" ? { transcoder_connected: true } : {}),
      counts: {
        all: window.length,
        warnings: window.filter((line) => line.level === "warn").length,
        errors: window.filter((line) => line.level === "error").length,
      },
    } satisfies Schema["LogPage"]);
  };
}
