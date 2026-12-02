// Activity's data (specs/web.md#activity): the sessions playing, as the
// activity route gives them, and the job queue, with the words that name
// what they hold; the Dashboard's series by hour or day, the server's
// numbers now (for free space), and History's plays, 50 at a time with
// the filters' choices. All of it is for confirmed administrators; api.ts
// asks for the password again when the confirmation has lapsed.
import { keepPreviousData } from "@tanstack/react-query";
import { api, call } from "../api";
import { channels, count, date, decimal, resolution } from "../format";
import { i18n, t } from "../i18n";
import { qualityName } from "../quality";
import type { components } from "../schema";

export type Range = "24h" | "7d" | "30d";
export const RANGES: readonly Range[] = ["24h", "7d", "30d"];

export type Dashboard = components["schemas"]["DashboardView"];
export type Bucket = components["schemas"]["BucketView"];
export type ServerNumbers = components["schemas"]["ServerNumbers"];
export type Disk = components["schemas"]["DiskView"];
export type HistoryPage = components["schemas"]["HistoryView"];
export type Play = components["schemas"]["PlayView"];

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

export type Sending = components["schemas"]["SendingTo"];

/** How often who Bosh is sending to is asked: the server tallies it every 10 seconds. */
export const SENDING_AGAIN_MS = 10_000;

/** Who Bosh is sending to now, the busiest first. */
export const sendingQuery = {
  queryKey: ["activity", "sending"],
  queryFn: () => call(api.GET("/api/v1/activity/sending")),
  refetchInterval: SENDING_AGAIN_MS,
} as const;

/** History's filters, as the address has them: ids, or a device's name. */
export type HistoryFilter = { profile?: string; library?: string; device?: string };

/** History's pages, newest first; each names where the next starts. */
export function historyQuery(filter: HistoryFilter) {
  return {
    queryKey: ["activity", "history", filter],
    queryFn: ({ pageParam }: { pageParam: string | undefined }) =>
      call(api.GET("/api/v1/activity/history", { params: { query: { ...filter, after: pageParam } } })),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last: HistoryPage) => last.next ?? undefined,
    // The filters stay on screen, with what they showed, while the next
    // filter's plays come.
    placeholderData: keepPreviousData,
  };
}

export type Session = components["schemas"]["ActivitySession"];
export type Sessions = components["schemas"]["ActivitySessions"];
export type Jobs = components["schemas"]["JobsAnswer"];
export type Job = components["schemas"]["JobView"];
export type KindWaiting = components["schemas"]["KindView"];
export type ClassName = components["schemas"]["ClassName"];
type Subject = components["schemas"]["SubjectView"];

/** The classes, in the order the queue runs them (specs/ops.md#jobs). */
export const CLASSES: readonly ClassName[] = ["waiting", "live", "new", "upkeep", "idle"];

/** How often the pages ask again, besides the events: positions drift, the queue has no events. */
export const SESSIONS_AGAIN_MS = 15_000;
export const JOBS_AGAIN_MS = 5_000;

export const sessionsQuery = {
  queryKey: ["activity", "sessions"],
  queryFn: () => call(api.GET("/api/v1/activity/sessions")),
  refetchInterval: SESSIONS_AGAIN_MS,
} as const;

/**
 * The queue; with `shown`, the next few of that kind's jobs in that class
 * too (a kind may wait in two classes, each its own row).
 */
export function jobsQuery(shown: { kind: string; class: ClassName } | null) {
  return {
    queryKey: ["activity", "jobs", shown?.kind ?? null, shown?.class ?? null],
    queryFn: () =>
      call(api.GET("/api/v1/jobs", { params: { query: shown ? { kind: shown.kind, class: shown.class } : {} } })),
    refetchInterval: JOBS_AGAIN_MS,
    // Opening a kind's jobs keeps the queue shown while they come.
    placeholderData: (previous: Jobs | undefined) => previous,
  } as const;
}

/** Kilobits a second as Activity says them: "9.6", "54", "0". */
export function mbpsOf(kbps: number): string {
  if (kbps <= 0) return count(0);
  const mbps = kbps / 1000;
  return mbps >= 100 ? count(Math.round(mbps)) : decimal(mbps, 1);
}

/** A time of day as the language writes it: "10:42 PM". */
export function timeOf(at: Date | number): string {
  return date(at, { hour: "numeric", minute: "2-digit" });
}

/**
 * A browser as people name it, from its user agent: "Firefox on Windows".
 * Only the common ones; any other is "A web browser".
 */
export function browserName(userAgent: string | null | undefined): string {
  const ua = userAgent ?? "";
  const browser = /Edg\//.test(ua)
    ? "Edge"
    : /Firefox\//.test(ua)
      ? "Firefox"
      : /(Chrome|CriOS)\//.test(ua)
        ? "Chrome"
        : /Safari\//.test(ua)
          ? "Safari"
          : null;
  const system = /iPad/.test(ua)
    ? "iPad"
    : /iPhone/.test(ua)
      ? "iPhone"
      : /Android/.test(ua)
        ? "Android"
        : /CrOS/.test(ua)
          ? "ChromeOS"
          : /Windows/.test(ua)
            ? "Windows"
            : /Mac OS X|Macintosh/.test(ua)
              ? "Mac"
              : /Linux/.test(ua)
                ? "Linux"
                : null;
  if (!browser || !system) return t("activity:card.aBrowser");
  return t("activity:card.browserOn", { browser, system });
}

/** The device a session plays on, as its card names it. */
export function deviceName(session: Session): string {
  return deviceWords(session.device);
}

/** A device as Activity names it: the browser, else its own name or its kind. */
export function deviceWords(device: Session["device"]): string {
  if (device.kind === "browser") return browserName(device.user_agent);
  return device.name?.trim() || t(`activity:card.kinds.${device.kind}`);
}

/** The app or way it plays, beside the device: "Swiftfin 1.3", "Google Cast". */
export function appName(session: Session): string {
  const { device } = session;
  if (device.kind === "jellyfin") return device.app?.trim() || t("activity:card.kinds.jellyfin");
  return t(`activity:card.kinds.${device.kind}`);
}

/** The app without its version, for the stop dialog's hint: "Swiftfin". */
export function appWithoutVersion(session: Session): string {
  return appName(session).replace(/\s+v?[\d.]+$/, "");
}

/** How the stream plays, by what the transcoder makes, as the player's badge says it. */
export function playsAs(session: Session): "direct" | "remux" | "audio" | "transcode" {
  const { method, output } = session;
  if (method === "direct" || !output) return method;
  if (output.video && !output.video.copied) return "transcode";
  if (output.audio && !output.audio.copied) return "audio";
  return method === "transcode" ? "transcode" : "remux";
}

/** The play-mode badge's words: "Direct Play", "Direct Stream", "Video Transcoding". */
export function modeWords(session: Session): string {
  const as = playsAs(session);
  if (as !== "transcode") return t(`player:mode.${as}`);
  const audioConverted = session.output?.audio ? !session.output.audio.copied : true;
  return audioConverted ? t("player:mode.videoAudio") : t("player:mode.video");
}

/** Whether the transcoder handles it, and whether it converts the video. */
export function usesTranscoder(session: Session): boolean {
  return session.method !== "direct";
}

/** What the session plays at: "1080p · Original", "720p · Automatic". */
export function qualityWords(session: Session): string {
  const out = session.output?.video;
  const source = session.copy.source?.video;
  const lines =
    out && !out.copied ? resolution(out.width, out.height) : source ? resolution(source.width, source.height) : null;
  const chosen = qualityName(session.quality.chosen);
  return [lines, chosen].filter(Boolean).join(" · ");
}

function rangeName(range: string | null | undefined): string | null {
  if (!range) return null;
  const key = `work:ranges.${range}`;
  return i18n.exists(key) ? t(key as "work:ranges.sdr") : range;
}

function codecName(codec: string): string {
  const key = `player:codecs.${codec}`;
  return i18n.exists(key) ? t(key as "player:codecs.h264") : codec;
}

function mbpsWords(kbps: number): string {
  return t("common:quality.mbps", { mbps: mbpsOf(kbps) });
}

/** The copy as "From" says it: "4K · Dolby Vision · 24.6 Mbps". */
export function copyWords(session: Session): string | null {
  const source = session.copy.source;
  if (!source) return null;
  const video = source.video;
  const parts = [
    video ? resolution(video.width, video.height) : null,
    video ? rangeName(video.dynamic_range) : null,
    source.kbps ? mbpsWords(source.kbps) : null,
  ].filter(Boolean);
  return parts.length ? parts.join(" · ") : null;
}

/** The In and Out of How it plays: each stream's words. */
export function ioRows(session: Session): [string, string, string][] {
  const source = session.copy.source;
  const video = source?.video;
  const audio = source?.audio;
  const direct = session.method === "direct";
  const out = session.output;
  const asItIs = t("player:details.asItIs");
  const copied = t("player:details.copied");
  const videoIn = video
    ? [
        codecName(video.codec),
        video.width && video.height ? `${video.width}×${video.height}` : null,
        rangeName(video.dynamic_range),
        video.dv_profile ? `DV ${video.dv_profile}` : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : "—";
  const audioIn = audio
    ? [audio.language ? languageName(audio.language) : null, codecName(audio.codec), channels(audio.channels)]
        .filter(Boolean)
        .join(" · ")
    : "—";
  const videoOut = direct
    ? asItIs
    : !out?.video
      ? "—"
      : out.video.copied
        ? copied
        : [
            codecName(out.video.codec),
            resolution(out.video.width, out.video.height),
            out.video.kbps ? mbpsWords(out.video.kbps) : null,
            out.video.tone_mapped ? t("player:details.toneMapped") : null,
          ]
            .filter(Boolean)
            .join(" · ");
  const audioOut = direct
    ? asItIs
    : !out?.audio
      ? "—"
      : out.audio.copied
        ? copied
        : [codecName(out.audio.codec), channels(out.audio.channels)].filter(Boolean).join(" · ");
  const containerOut = direct
    ? t("player:details.byteRanges")
    : out
      ? t("player:details.hls", { segments: out.segments === "fmp4" ? "fMP4" : "TS" })
      : "HLS";
  return [
    [t("player:details.video"), videoIn, videoOut],
    [t("player:details.audio"), audioIn, audioOut],
    [t("player:details.container"), containerName(source?.container), containerOut],
  ];
}

/** A container by the name people know it by; FFmpeg's names are comma lists ("mov,mp4,m4a"). */
function containerName(container: string | null | undefined): string {
  if (!container) return "—";
  const first = container.split(",")[0]!.trim();
  const key = `activity:containers.${first}`;
  return /^[a-z0-9]+$/.test(first) && i18n.exists(key) ? t(key as "activity:containers.matroska") : first.toUpperCase();
}

/** A language's name in the language shown, from its code ("eng", "en"). */
function languageName(code: string): string {
  try {
    const names = new Intl.DisplayNames([i18n.language], { type: "language" });
    return names.of(code.length === 3 ? (THREE[code] ?? code) : code) ?? code;
  } catch {
    return code;
  }
}

/** The three-letter codes files carry most, as two. */
const THREE: Record<string, string> = {
  eng: "en",
  fre: "fr",
  fra: "fr",
  ger: "de",
  deu: "de",
  spa: "es",
  ita: "it",
  jpn: "ja",
  kor: "ko",
  chi: "zh",
  zho: "zh",
  por: "pt",
  rus: "ru",
  dut: "nl",
  nld: "nl",
  swe: "sv",
  nor: "no",
  dan: "da",
  fin: "fi",
  pol: "pl",
  hin: "hi",
  ara: "ar",
};

/** Why it plays as it does, in Activity's words (about the player, not this browser). */
export function reasonWords(reason: string): string {
  const key = `activity:reasons.${reason}`;
  return i18n.exists(key) ? t(key as "activity:reasons.container") : reason;
}

/** A job kind's name; a kind this client doesn't know, by its id. */
export function kindName(kind: string): string {
  // Kinds are dotted ("scan.location"); their words' keys can't be.
  const key = `activity:tasks.kinds.${kind.replaceAll(".", "_")}`;
  // A kind with no words yet reads as background work, never as its id.
  return t(
    (/^[a-z_.]+$/.test(kind) && i18n.exists(key)
      ? key
      : "activity:tasks.kinds.unknown") as "activity:tasks.kinds.scan_location",
  );
}

/** What a job is for: its library and folder, as far as they're known. */
export function subjectWords(subject: Subject | null | undefined): string {
  if (!subject) return "";
  return [subject.library, subject.path].filter(Boolean).join(", ");
}

/** What a job holds, or waits for: "the processor", "the disk /volume2". */
export function resourceWords(resource: string): string {
  if (resource === "cpu") return t("activity:tasks.resources.cpu");
  if (resource.startsWith("disk:")) return t("activity:tasks.resources.disk", { path: resource.slice(5) });
  // A library folder's disk, by the storage it's on ("disk.disk:sdb",
  // "disk.net:nas") or the folder's id ("disk.<id>"): which disk is the
  // job's subject's to say.
  if (resource.startsWith("disk.")) return t("activity:tasks.resources.libraryDisk");
  // The transcoder's turns for one kind of work ("transcoder.previews").
  if (resource.startsWith("transcoder.")) return t("activity:tasks.resources.transcoder");
  // Its turn with a service, a kind of its own: by the kind's name.
  return kindName(resource);
}
