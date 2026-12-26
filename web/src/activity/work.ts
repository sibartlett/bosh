// Activity → Tasks' data (specs/web.md#activity, DESIGN.md#a-row-per-kind-of-work):
// the kinds of work as the owner knows them, each a card made of one or
// more of the queue's job kinds; what each kind is doing, its runs and
// numbers from the job record, and the last 24 hours. Times and days are
// on the server's clock, as quiet hours and nights are, so one page never
// says two clocks; with no zone known yet, the viewer's.
import { infiniteQueryOptions } from "@tanstack/react-query";
import { api, call, Failure } from "../api";
import { count, date, dayKey, timeOfDay } from "../format";
import { i18n, locale, t } from "../i18n";
import { knownTrouble } from "../live/data";
import type { components } from "../schema";

export type KindSummary = components["schemas"]["KindSummaryView"];
export type Run = components["schemas"]["RunView"];
export type RunsPage = components["schemas"]["RunsView"];
export type KindStats = components["schemas"]["KindStatsView"];
export type Busy = components["schemas"]["BusyView"];

/** A kind of work with a card, or with a place in History's choice. */
export type WorkId =
  "previews" | "scans" | "reading" | "identifying" | "artwork" | "backups" | "guide" | "moving" | "ordering";

/**
 * The kinds, most urgent first, as rows sort within each group: the move
 * in, then the way a new file goes, then the guide that recordings need,
 * then upkeep, and seek previews last, as they wait for quiet hours. Each
 * with the queue's kinds it's made of. Ordering background work has no
 * card: it decides nothing the owner does, so it's only a choice in
 * History.
 */
export const WORK: readonly { id: WorkId; jobs: readonly string[]; card: boolean }[] = [
  { id: "moving", jobs: ["moving_in.plex"], card: true },
  { id: "scans", jobs: ["scan.location", "scan.walks"], card: true },
  { id: "reading", jobs: ["playback.probe"], card: true },
  { id: "identifying", jobs: ["metadata.match", "metadata.refresh"], card: true },
  { id: "artwork", jobs: ["metadata.artwork"], card: true },
  { id: "guide", jobs: ["live.guide", "live.refresh", "live.due"], card: true },
  { id: "backups", jobs: ["backups.daily", "backups.now"], card: true },
  { id: "previews", jobs: ["playback.previews"], card: true },
  { id: "ordering", jobs: ["background.rank"], card: false },
];

export function isWorkId(id: string | null): id is WorkId {
  return WORK.some((w) => w.id === id);
}

/** The kind a job kind belongs to; none for a kind with no card or choice (connections, pruning). */
export function workOf(jobKind: string): WorkId | null {
  return WORK.find((w) => w.jobs.includes(jobKind))?.id ?? null;
}

export function jobsOf(id: WorkId): readonly string[] {
  return WORK.find((w) => w.id === id)?.jobs ?? [];
}

/** A kind's name: "Seek previews"; for a job kind with none, the queue's name for it. */
export function workName(id: WorkId): string {
  return t(`activity:tasks.work.${id}`);
}

/** A run's kind as History names it. */
export function runKindName(jobKind: string): string {
  const work = workOf(jobKind);
  if (work) return workName(work);
  const key = `activity:tasks.kinds.${jobKind.replaceAll(".", "_")}`;
  return t(
    (/^[a-z_.]+$/.test(jobKind) && i18n.exists(key)
      ? key
      : "activity:tasks.kinds.unknown") as "activity:tasks.kinds.unknown",
  );
}

/** How often the cards ask again: work moves, and the queue has no events. */
export const TASKS_AGAIN_MS = 5_000;
/** While a failure is tried again, how often its row asks how it's going. */
export const TRYING_AGAIN_MS = 2_000;
/** The record's numbers move slowly. */
const NUMBERS_AGAIN_MS = 60_000;

export const kindsQuery = {
  queryKey: ["activity", "kinds"],
  queryFn: () => call(api.GET("/api/v1/jobs/kinds")),
  refetchInterval: TASKS_AGAIN_MS,
} as const;

/** The last 30 days by kind: its last 7 make the stat strip; the 30 count the failures History offers. */
export const STATS_DAYS = 30;
export const statsQuery = {
  queryKey: ["activity", "stats", STATS_DAYS],
  queryFn: () => call(api.GET("/api/v1/jobs/stats", { params: { query: { days: STATS_DAYS } } })),
  refetchInterval: NUMBERS_AGAIN_MS,
} as const;

export const busyQuery = {
  queryKey: ["activity", "busy"],
  queryFn: () => call(api.GET("/api/v1/jobs/busy")),
  refetchInterval: NUMBERS_AGAIN_MS,
} as const;

/** Seek previews' runs over the last 7 nights and more, for when each night's were made. */
export const previewRunsQuery = {
  queryKey: ["activity", "runs", "playback.previews", "nights"],
  queryFn: () => call(api.GET("/api/v1/jobs/runs", { params: { query: { kind: "playback.previews", limit: 200 } } })),
  refetchInterval: NUMBERS_AGAIN_MS,
} as const;

/** How many of a night's videos Which shows at first. */
export const VIDEOS_SHOWN = 10;

export type RunItem = components["schemas"]["RunItemView"];

/** Where a page of some runs' items starts: in which run, and after what in it. */
type ItemsPlace = { run: string; after?: string };

/**
 * What some runs named, a page at a time, the earliest run's first: the videos a row's night
 * made, or the files a run couldn't do (`failed`). A page goes on into the next run till it has
 * enough or there's no more: `most`, but few of a night's videos at first.
 */
export function runItemsQuery(row: string, runs: Run[], failed: boolean, most: number) {
  const order = [...runs].sort((a, b) => a.started.localeCompare(b.started)).map((run) => run.id);
  const start = (at: number): ItemsPlace | null => (order[at] ? { run: order[at] } : null);
  return infiniteQueryOptions({
    queryKey: ["activity", "run-items", row, failed],
    queryFn: async ({ pageParam }) => {
      const size = pageParam === null && !failed ? VIDEOS_SHOWN : most;
      const items: RunItem[] = [];
      let canTry = false;
      let next = pageParam ?? start(0);
      while (next && items.length < size) {
        const { run, after } = next;
        const query = { failed, after, limit: size - items.length };
        const page = await call(api.GET("/api/v1/jobs/runs/{id}/items", { params: { path: { id: run }, query } }));
        items.push(...page.items);
        canTry ||= page.to_try > 0;
        // One no longer among the runs ends it, rather than starting over.
        next = page.next ? { run, after: page.next } : order.includes(run) ? start(order.indexOf(run) + 1) : null;
      }
      return { items, next, canTry };
    },
    initialPageParam: null as ItemsPlace | null,
    getNextPageParam: (page) => page.next,
    // Read again whenever it's opened, and as its runs change; not each time the window is returned to.
    refetchOnMount: "always",
    refetchOnWindowFocus: false,
  });
}

type NotTried = components["schemas"]["NotTriedView"];
export type NotTriedReason = NotTried["reason"];
/** Files asked to be tried again: how many are, and how many aren't, by why. */
export type Retried = components["schemas"]["RetriedView"];

const NOT_TRIED = {
  no_transcoder: "activity:tasks.notTried.noTranscoder",
  offline: "activity:tasks.notTried.offline",
  off: "activity:tasks.notTried.off",
  unread: "activity:tasks.notTried.unread",
  settled: "activity:tasks.notTried.settled",
} as const satisfies Record<NotTriedReason, string>;

/** Why files weren't tried again, a sentence a reason: "2 couldn't be tried: their folders are offline." Empty when all were. */
export function notTriedWords(not: readonly NotTried[]): string {
  return not.map(({ reason, files }) => t(NOT_TRIED[reason], { count: files, shown: count(files) })).join(" ");
}

/** What asking came to, as it's read out: `trying`, if any are, then why the rest aren't. */
export const retriedWords = ({ retried, not_tried }: Retried, trying: string) =>
  [retried ? trying : "", notTriedWords(not_tried)].filter(Boolean).join(" ");

/** Why a file wasn't tried again, where that's what the server answered; null for any other failure. */
export function notTriedReason(error: unknown): NotTriedReason | null {
  const reason = error instanceof Failure ? error.reason : undefined;
  return reason && Object.hasOwn(NOT_TRIED, reason) ? (reason as NotTriedReason) : null;
}

/** The seek previews that couldn't be made, by file. */
export const previewFailuresQuery = {
  queryKey: ["settings", "background", "previews", "failed"],
  queryFn: () =>
    call(api.GET("/api/v1/libraries/background/{kind}/failed", { params: { path: { kind: "previews" } } })),
} as const;

/** Why a seek preview couldn't be made, in plain words. */
export function reasonWords(reason: string): string {
  switch (reason) {
    case "unreadable":
      return t("activity:tasks.reasons.unreadable");
    case "refused":
      return t("activity:tasks.reasons.refused");
    case "answer_unreadable":
      return t("activity:tasks.reasons.answerUnreadable");
    case "ffprobe":
      return t("activity:tasks.reasons.notRead");
    case "probe_too_long":
      return t("activity:tasks.reasons.tooLong");
    case "transcoder_refused":
      return t("activity:tasks.reasons.transcoderRefused");
    default:
      return t("activity:tasks.reasons.other");
  }
}

const DAY_MS = 86_400_000;

/** The server's time zone, if this browser knows it: else none, and the viewer's clock. */
export function knownZone(zone: string | undefined): string | undefined {
  if (!zone) return undefined;
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: zone });
    return zone;
  } catch {
    return undefined;
  }
}

/** `at`'s date on `zone`'s calendar (the viewer's with none), as a day count since 1970. */
function dayNumber(at: Date, zone?: string): number {
  try {
    const parts = new Intl.DateTimeFormat("en-US", {
      timeZone: zone,
      year: "numeric",
      month: "numeric",
      day: "numeric",
    }).formatToParts(at);
    const part = (type: string) => Number(parts.find((p) => p.type === type)?.value ?? 0);
    return Math.round(Date.UTC(part("year"), part("month") - 1, part("day")) / DAY_MS);
  } catch {
    return Math.round(Date.UTC(at.getFullYear(), at.getMonth(), at.getDate()) / DAY_MS);
  }
}

/** Days from `then`'s to `now`'s, on `zone`'s calendar: 0 today, 1 yesterday. */
export function daysAgo(then: Date, now: Date, zone?: string): number {
  return dayNumber(now, zone) - dayNumber(then, zone);
}

/** `at`'s hour on `zone`'s clock, whole. */
function hourIn(at: Date, zone?: string): number {
  return zone ? Math.floor(zonedHour(at, zone)) : at.getHours();
}

/**
 * When a kind next runs: "Next at 6:00 AM" later today, "Next tonight,
 * 3:00 AM" for this evening or the small hours after it, "Next tomorrow,
 * 6:00 AM", or "Next on Dec 3".
 */
export function nextWords(at: Date, now = new Date(), zone?: string): string {
  const time = timeOfDay(at, zone);
  const days = -daysAgo(at, now, zone);
  if (days === 0)
    return hourIn(at, zone) >= 18 ? t("activity:tasks.next.tonight", { time }) : t("activity:tasks.next.at", { time });
  if (days === 1) {
    return hourIn(at, zone) < 6 && hourIn(now, zone) >= 12
      ? t("activity:tasks.next.tonight", { time })
      : t("activity:tasks.next.tomorrow", { time });
  }
  return t("activity:tasks.next.on", { day: date(at, { month: "short", day: "numeric", timeZone: zone }) });
}

/** When something ran, with its day where it isn't plain: "8:31 PM", "this morning, 3:00 AM", "last night, 3:00 AM", "Nov 22, 3:00 AM". */
export function ranAt(at: Date, now = new Date(), zone?: string): string {
  const time = timeOfDay(at, zone);
  const days = daysAgo(at, now, zone);
  if (days === 0)
    return hourIn(at, zone) < 12 && hourIn(now, zone) >= 12 ? t("activity:tasks.ran.morning", { time }) : time;
  if (days === 1)
    return hourIn(at, zone) >= 18
      ? t("activity:tasks.ran.lastNight", { time })
      : t("activity:tasks.ran.yesterday", { time });
  return t("activity:tasks.ran.on", { day: date(at, { month: "short", day: "numeric", timeZone: zone }), time });
}

/**
 * Kinds that work through what arrives, and so are up to date or not, and count it: each has its words for how many it
 * did, how many it couldn't and what it still lacks together in the catalog (`tasks.counts`), so all name the same
 * thing. The rest do one thing at a time (a backup, a guide): their words say what came of it. A new kind says which
 * it is here.
 */
const COUNTED = {
  previews: true,
  scans: true,
  reading: true,
  identifying: true,
  artwork: true,
  backups: false,
  guide: false,
  moving: false,
  ordering: false,
} as const satisfies Record<WorkId, boolean>;
type Counted = { [K in WorkId]: (typeof COUNTED)[K] extends true ? K : never }[WorkId];

export function counted(work: WorkId | null): work is Counted {
  return !!work && COUNTED[work];
}

/** How many a kind of work couldn't do, named as what it counts: "2 pictures couldn't be fetched". */
export function failsWords(work: WorkId | null, failed: number): string {
  const values = { count: failed, shown: count(failed) };
  return counted(work) ? t(`activity:tasks.counts.${work}.fails`, values) : t("activity:tasks.did.someFailed", values);
}

/** The state of a kind that's up to date but for some it couldn't do: "Up to date, but for 2 pictures". */
export function upToDateBut(work: Counted, failed: number): string {
  return t(`activity:tasks.counts.${work}.but`, { count: failed, shown: count(failed) });
}

/** Whether a run ended in a failure, once or for good. */
export function endedFailed(run: Run): boolean {
  return run.outcome === "failed" || run.outcome === "gave_up";
}

/** Whether a run failed as a whole: it ended in a failure, or it does one thing and couldn't, with why or without. */
export function failedWhole(run: Run): boolean {
  if (endedFailed(run) || run.error) return true;
  const work = workOf(run.kind);
  return !!work && !counted(work) && run.failed > 0 && run.done === 0;
}

/** Why a guide or a lineup couldn't be read, as its own page says it; null where that only says so again. */
function sourceTrouble(key: string): string | null {
  if (key === "live.malformed" || key === "live.refresh_failed") return null;
  return key === "live.guide_cut_off" ? t("activity:tasks.did.cutOff") : knownTrouble(key);
}

/** Why a download couldn't be made; null for a key this client has no words for. */
function downloadTrouble(key: string): string | null {
  switch (key) {
    case "conversion":
      return t("activity:tasks.did.downloadWhy.conversion");
    case "copy_gone":
      return t("activity:tasks.did.downloadWhy.copy_gone");
    case "no_room":
      return t("activity:tasks.did.downloadWhy.no_room");
    default:
      return null;
  }
}

/** Job kinds whose runs finish but keep why their one thing couldn't be done, as a key, and its words. */
const WHY: Record<string, (key: string) => string | null> = {
  "live.guide": sourceTrouble,
  "live.refresh": sourceTrouble,
  "playback.downloads": downloadTrouble,
};

/**
 * What a run that failed as a whole couldn't do, and why, or null where it says neither: "The guide couldn't be read.
 * There's nothing at its address or path." The key itself is never shown.
 */
export function wholeFailure(run: Run): string | null {
  const { kind, summary, error } = run;
  if (endedFailed(run)) return error ?? summary ?? null;
  const why = error ? WHY[kind]?.(error) : null;
  if (!summary || !why) return why ?? summary ?? null;
  return t("activity:tasks.did.because", { what: summary, why: why.replace(/\.$/, "") });
}

/**
 * What a run did and couldn't do, in a few words, by its kind's way of counting: Tasks' last run, and Past runs. After
 * what one did, `others` counts the sources that runs of their own couldn't read.
 */
export function runWords(run: Run, others = 0): string {
  if (endedFailed(run)) return t("activity:tasks.did.failed");
  if (run.outcome === "canceled") {
    const canceled = t("activity:tasks.did.canceled");
    return failedWhole(run) ? (run.summary ?? canceled) : butFailed(canceled, run.failed);
  }
  const did = didWords(run, others);
  // A run that ended waiting says what for, after what it did.
  if (run.outcome === "waiting") {
    const waiting = waitingWords(run.waiting_for);
    return did ? t("activity:tasks.did.andWaiting", { did, waiting }) : waiting;
  }
  if (run.outcome === "stopped") {
    const stopped = t("activity:tasks.did.stopped");
    return did ? t("activity:tasks.did.andWaiting", { did, waiting: stopped }) : stopped;
  }
  return did ?? t("activity:tasks.did.finished");
}

/** `what` a run came to, and how many it couldn't do, if any. */
function butFailed(what: string, failed: number): string {
  return failed > 0 ? t("activity:tasks.did.butFailed", { what, count: failed, shown: count(failed) }) : what;
}

/** Job kinds whose runs say what they did in words of their own: they do one thing, or not what their kind of work counts. */
const DID = {
  "live.guide": "guide",
  "live.refresh": "lineup",
  "playback.downloads": "download",
  "metadata.refresh": "refreshed",
} as const;

/** How many a run did, named as what its kind counts: "fetched 9 pictures"; "9 done" for a kind with no words. */
function doneWords({ kind, done }: Run): string {
  const values = { count: done, shown: count(done) };
  const work = workOf(kind);
  if (Object.hasOwn(DID, kind)) return t(`activity:tasks.did.${DID[kind as keyof typeof DID]}`, values);
  return counted(work) ? t(`activity:tasks.counts.${work}.did`, values) : t("activity:tasks.did.done", values);
}

/** What a run did, in the server's own line or by its count; null for nothing. One that did none says only what failed. */
function didWords(run: Run, others: number): string | null {
  if (failedWhole(run)) return wholeFailure(run) ?? t("activity:tasks.did.failed");
  // The server's own line says what failed itself: "Files: 1 added; can't read A". Identifying's is a list of all
  // it changed: the titles it identified are enough.
  if (run.summary && !(run.kind === "metadata.match" && run.done > 0)) return run.summary;
  if (run.done > 0) return butFailed(doneWords(run), run.failed + others);
  return run.failed > 0 ? failsWords(workOf(run.kind), run.failed) : null;
}

/** What a run that ended waiting waits for, as the server names it: "waiting for Plex to answer", or "waiting". */
export function waitingWords(reason: string | null | undefined): string {
  switch (reason) {
    case "files":
      return t("activity:tasks.did.waitingFor.files");
    case "plex":
      return t("activity:tasks.did.waitingFor.plex");
    case "sign_in":
      return t("activity:tasks.did.waitingFor.sign_in");
    case "backup":
      return t("activity:tasks.did.waitingFor.backup");
    case "provider":
      return t("activity:tasks.did.waitingFor.provider");
    case "sources":
      return t("activity:tasks.did.waitingFor.sources");
    case "disk_space":
      return t("activity:tasks.did.waitingFor.disk_space");
    case "space_for_downloads":
      return t("activity:tasks.did.waitingFor.space_for_downloads");
    default:
      return t("activity:tasks.did.waiting");
  }
}

/** An hour on the server's clock, short: "3 AM". */
export function hourName(hour: number): string {
  return date(new Date(2000, 0, 1, ((hour % 24) + 24) % 24), { hour: "numeric" });
}

/** Quiet hours, short: "3–7 AM", or "11 PM–4 AM" across noon or midnight. */
export function quietShort(from: number, to: number): string {
  if (to <= from) return `${hourName(from)}–${hourName(to)}`;
  try {
    const format = new Intl.DateTimeFormat(locale(), { hour: "numeric" });
    return format.formatRange(new Date(2000, 0, 1, from), new Date(2000, 0, 1, to)).replace(/\s*[–-]\s*/u, "–");
  } catch {
    return `${hourName(from)}–${hourName(to)}`;
  }
}

/** The hour of the day `at` is, on `zone`'s clock, with its minutes as a fraction: 3:30 AM is 3.5. */
export function zonedHour(at: Date, zone: string | undefined): number {
  try {
    const parts = new Intl.DateTimeFormat("en-US", {
      timeZone: zone,
      hour: "numeric",
      minute: "numeric",
      hourCycle: "h23",
    }).formatToParts(at);
    const hour = Number(parts.find((p) => p.type === "hour")?.value ?? 0);
    const minute = Number(parts.find((p) => p.type === "minute")?.value ?? 0);
    return (hour % 24) + minute / 60;
  } catch {
    return at.getHours() + at.getMinutes() / 60;
  }
}

/** Whether an hour on the server's clock is in quiet hours. */
export function inQuiet(hour: number, from: number, to: number): boolean {
  const len = (to - from + 24) % 24 || 24;
  return (((hour - from) % 24) + 24) % 24 < len;
}

const underASecond = (ms: number) => Math.round(ms / 1000) < 1;

/** Minutes as History's figures say them: "1 min 47 s", "4 s", "3 h 30 min". */
export function spanWords(ms: number): string {
  const seconds = Math.round(ms / 1000);
  if (underASecond(ms)) return t("activity:tasks.took.underASecond");
  if (seconds < 60) return t("activity:tasks.took.seconds", { s: seconds });
  const minutes = Math.floor(seconds / 60);
  if (minutes < 10) return t("activity:tasks.took.minutesSeconds", { m: minutes, s: seconds % 60 });
  if (minutes < 60) return t("activity:tasks.took.minutes", { m: minutes });
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return m ? t("activity:tasks.took.hoursMinutes", { h, m }) : t("activity:tasks.took.hours", { h });
}

/** The same, of a figure worked out over many: "about 4 s", but "under a second" as it is. */
export function aboutSpan(ms: number): string {
  const n = spanWords(ms);
  return underASecond(ms) ? n : t("activity:tasks.stats.about", { n });
}

/** A time in Coming up: the time, for today and tonight; "Tomorrow, 6:00 AM"; "Dec 3, 3:00 AM". */
export function comingTime(at: Date, now: Date, zone?: string): string {
  const time = timeOfDay(at, zone);
  const days = -daysAgo(at, now, zone);
  if (days <= 0 || (days === 1 && hourIn(at, zone) < 6 && hourIn(now, zone) >= 12)) return time;
  if (days === 1) return t("activity:tasks.coming.tomorrow", { time });
  return t("activity:tasks.coming.on", { day: date(at, { month: "short", day: "numeric", timeZone: zone }), time });
}

/**
 * Where a night of the record is, against quiet hours on the server's
 * clock: `start` is its noon. "done" once its quiet hours have ended,
 * "now" while they run, "later" before they start.
 */
export function nightState(start: Date, from: number, to: number, now: Date): "done" | "now" | "later" {
  const len = (to - from + 24) % 24 || 24;
  const quietStart = start.getTime() + ((((from - 12) % 24) + 24) % 24) * 3_600_000;
  const quietEnd = quietStart + len * 3_600_000;
  if (now.getTime() >= quietEnd) return "done";
  return now.getTime() >= quietStart ? "now" : "later";
}

/** A night's day as the server's calendar has it: its noon's date. */
export function nightKey(at: Date, zone: string | undefined): string {
  return dayKey(at.getTime() - 12 * 3_600_000, zone);
}

/**
 * Runs several requests, all of them whatever any answers: their answers; the first failure if
 * any failed. A 404 isn't a failure, and has no answer: what it was for finished or went meanwhile.
 */
export async function settle<T>(requests: Promise<T>[]): Promise<(T | undefined)[]> {
  const results = await Promise.allSettled(requests);
  const failed = results.find(
    (r): r is PromiseRejectedResult =>
      r.status === "rejected" && !(r.reason instanceof Failure && r.reason.status === 404),
  );
  if (failed) throw failed.reason;
  return results.map((r) => (r.status === "fulfilled" ? r.value : undefined));
}
