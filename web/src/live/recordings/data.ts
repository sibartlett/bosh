// What recordings ask the server (specs/live.md, "As built: recordings"):
// the rules, the schedule with its conflicts, the recordings that ended,
// and the words they share with the guide, the program's detail and the
// player. A member sees only its own profile's; administrators see
// everyone's, each named with whose it is.
import { useQuery } from "@tanstack/react-query";
import { api, call, Failure } from "../../api";
import { forNow, inTurn } from "../../askedAs";
import { locale, t } from "../../i18n";
import type { components } from "../../schema";
import { programLine } from "../player/data";
import type { ProgramView } from "../watch";
import { pagedQuery } from "../../queries";
import { daysFrom, timeOfDay } from "../../format";

export type Rule = components["schemas"]["Rule"];
export type RuleKind = components["schemas"]["RuleKind"];
export type Keep = components["schemas"]["Keep"];
export type Priority = components["schemas"]["Priority"];
export type Recording = components["schemas"]["RecordingView"];

/** Every recordings query starts with this key: events ask them all again. */
export const recordingsKey = ["live", "recordings"] as const;

/** The rules the profile sees; a `403` is a profile that doesn't record. */
export const rulesQuery = {
  queryKey: [...recordingsKey, "rules"],
  queryFn: () => call(api.GET("/api/v1/live/rules")),
  retry: false,
  staleTime: 30_000,
};

/** What will record, what records now and what's in conflict: the next 15 days. */
export const scheduleQuery = {
  queryKey: [...recordingsKey, "schedule"],
  queryFn: () => call(api.GET("/api/v1/live/schedule")),
  retry: false,
  staleTime: 30_000,
  // Recordings start and end with nothing else changing: a minute keeps "now" true.
  refetchInterval: 60_000,
};

/** The recordings that ended (recorded, missed and failed), the latest first, a page at a time. */
export const recordedQuery = {
  ...pagedQuery([...recordingsKey, "recorded"], (after) =>
    call(api.GET("/api/v1/live/recordings", { params: { query: after ? { after } : {} } })),
  ),
  retry: false,
  staleTime: 30_000,
};

/**
 * Whether the profile records: its limits' `live_tv.record` (or an
 * administrator), as the server answers for the rules. `undefined` while
 * it's asked.
 */
export function useRecords(enabled = true): boolean | undefined {
  const rules = useQuery({ ...rulesQuery, enabled });
  if (!enabled) return false;
  if (rules.data) return true;
  // Refused (`403`): no Recordings tab and no Record. Any other failure
  // isn't an answer: it's asked again when the rules are next read.
  if (rules.error instanceof Failure && rules.error.status === 403) return false;
  return undefined;
}

/**
 * Whose a rule or recording is: its profile, and that profile's name, as
 * the answers carry it. Recordings never ask for the accounts (an
 * administration read) to name them.
 */
export type Whose = Pick<Rule, "profile" | "profile_name">;

/** Where an airing is in the schedule: its channel and the program's start. */
export function airingKey(channel: string, start: number): string {
  return `${channel}@${start}`;
}

/**
 * What the profile has on the schedule, by airing: the guide's marks and
 * the program's detail. Only its own: an administrator's schedule has
 * everyone's, which Recordings lists with whose they are.
 */
export function marksOf(schedule: readonly Recording[] | undefined, profile: string): ReadonlyMap<string, Recording> {
  const marks = new Map<string, Recording>();
  for (const r of schedule ?? []) {
    if (r.profile !== profile) continue;
    const key = airingKey(r.channel, r.program_start);
    if (!marks.has(key) || r.state === "recording") marks.set(key, r);
  }
  return marks;
}

/** A movie, as the guide's `movie` says: its categories, or a Schedules Direct movie's id, as rules count one. */
export function isMovie(program: Pick<ProgramView, "movie">): boolean {
  return program.movie;
}

/** How a recording dropped is brought back (`unrecord`). */
export type Unrecorded = Rule | "skipped" | null;

/**
 * Don't record one airing. The server drops a one-off's rule with it, all or
 * nothing, and answers it; a series' rule stays, and skips the airing.
 * Answers how Undo brings it back: the one-off's rule made again, "skipped"
 * for a recording to put back, null for neither. `known`: the recording's
 * rule, where the page has read it.
 */
export function unrecord(recording: Recording, known: Rule | undefined): Promise<Unrecorded> {
  const readRule = forNow((id: string) => call(api.GET("/api/v1/live/rules/{id}", { params: { path: { id } } })));
  const dropRule = forNow((id: string) => call(api.DELETE("/api/v1/live/rules/{id}", { params: { path: { id } } })));
  const ruleNow = async () => (recording.rule ? unlessGone(readRule(recording.rule)) : undefined);
  return inTurn([
    async () => {
      try {
        const stopped = await call(
          api.DELETE("/api/v1/live/recordings/{id}", { params: { path: { id: recording.id } } }),
        );
        if (stopped.rule) return stopped.rule;
        // Sent again, it was stopped already, and its rule had gone with it.
        if (known) return isOneOff(known) ? known : "skipped";
        return (await ruleNow().catch(() => undefined)) ? "skipped" : null;
      } catch (error) {
        // One still to come may have gone since the page read it: with its rule, or as the guide changed, which
        // leaves its rule. A one-off's goes too; a series' may have scheduled the airing anew.
        if (!isGone(error) || recording.state === "recording") throw error;
        const rule = known ?? (await ruleNow());
        if (!rule) return null;
        if (!isOneOff(rule)) throw error;
        await unlessGone(dropRule(rule.id));
        return rule;
      }
    },
  ]);
}

/** Whether the server refused a stop because the recording has ended, which it leaves whole. */
export function hasEnded(error: unknown): boolean {
  return error instanceof Failure && error.status === 422 && error.reason === "recording_ended";
}

/** Whether a rule is for one program or movie, not a series. */
const isOneOff = (rule: Pick<Rule, "kind">) => rule.kind === "program" || rule.kind === "movie";

/** Whether what was asked for is gone (`404`). */
const isGone = (error: unknown) => error instanceof Failure && error.status === 404;

/** What `asked` answers; nothing for what's gone. */
async function unlessGone<T>(asked: Promise<T>): Promise<T | undefined> {
  try {
    return await asked;
  } catch (error) {
    if (isGone(error)) return undefined;
    throw error;
  }
}

/** How many times, and how far apart, putting back a recording asks while its stop finishes. */
const STOPPING_TRIES = 6;
const STOPPING_WAIT_MS = 500;

/** Whether the server refused because a stop is still finishing, which a moment later it may not be. */
function stillStopping(error: unknown): boolean {
  return error instanceof Failure && error.status === 422 && error.reason === "still_stopping";
}

/**
 * Undoes a skip or a stop: the recording is put back, so its rule records
 * the program again (a stopped one, the rest of it). Answers the
 * recording the schedule has for it now; null when it didn't put one
 * back, or the schedule's still being worked out. A stop takes a moment
 * to finish, and until then the recording can't be put back: that's
 * asked again a few times before it's said.
 */
export async function putBack(recording: Pick<Recording, "id">): Promise<Recording | null> {
  const restore = forNow(() =>
    call(api.POST("/api/v1/live/recordings/{id}/restore", { params: { path: { id: recording.id } } })),
  );
  for (let tried = 1; ; tried++) {
    try {
      const answer = await restore();
      return answer.recording ?? null;
    } catch (error) {
      if (tried >= STOPPING_TRIES || !stillStopping(error)) throw error;
      await new Promise((resolve) => setTimeout(resolve, STOPPING_WAIT_MS));
    }
  }
}

/**
 * Waits, a few seconds at most, for a stopped recording whose rule went
 * with it (a one-off's) to finish stopping, so a rule made again for it
 * doesn't find its connection still held. Putting it back is how the
 * server says: with its rule gone, nothing's put back, and only a stop
 * still finishing is refused as that.
 */
export async function stopFinished(recording: Pick<Recording, "id">): Promise<void> {
  try {
    await putBack(recording);
  } catch (error) {
    // Refused for anything but a stop finishing (not skipped, or gone) is
    // finished; anything else (no answer, a failure) isn't known to be.
    const finished = error instanceof Failure && (error.status === 404 || error.status === 422);
    if (!finished || stillStopping(error)) throw error;
  }
}

/**
 * What the schedule has for a rule just made, which the server works out
 * before it answers; null for nothing, or a schedule that can't be read
 * (the rule's made either way).
 */
export async function scheduledBy(rule: Pick<Rule, "id">): Promise<Recording | null> {
  try {
    const schedule = await scheduleQuery.queryFn();
    return schedule.items.find((r) => r.rule === rule.id) ?? null;
  } catch {
    return null;
  }
}

/** A day as the schedule names it: "Today", "Tomorrow", "Thursday" or "Thursday, December 4". */
export function dayName(ms: number, now = Date.now()): string {
  const days = daysFrom(now, ms);
  if (days === 0) return t("live:rec.today");
  if (days === 1) return t("live:rec.tomorrow");
  if (days === -1) return t("live:rec.yesterday");
  const options: Intl.DateTimeFormatOptions =
    days > 1 && days < 7 ? { weekday: "long" } : { weekday: "long", month: "long", day: "numeric" };
  return new Date(ms).toLocaleDateString(locale(), options);
}

/** "tonight at 9:00 PM", "today at 2:00 PM", "tomorrow at 9:00 PM", "yesterday at 9:00 PM", "Thursday at 9:00 PM". */
export function whenWords(ms: number, now = Date.now()): string {
  const days = daysFrom(now, ms);
  const time = timeOfDay(ms);
  if (days === 0)
    return new Date(ms).getHours() >= 17 ? t("live:rec.tonightAt", { time }) : t("live:rec.todayAt", { time });
  if (days === 1) return t("live:rec.tomorrowAt", { time });
  if (days === -1) return t("live:rec.yesterdayAt", { time });
  return t("live:rec.dayAt", { day: dayName(ms, now), time });
}

/** The words beside a recording's mark: "Recording now, until 9:05 PM", or "Records tonight at 9:00 PM". */
export function markWords(r: Recording, now = Date.now()): string {
  if (r.state === "recording") return t("live:rec.now", { time: timeOfDay(r.stop) });
  if (r.state === "conflict") return t("live:rec.willMiss");
  return t("live:rec.records", { when: whenWords(r.start, now) });
}

/** Why a recording is in conflict, missed or failed, in words. */
export function reasonWords(reason: string | null | undefined): string {
  switch (reason) {
    case "conflict":
    case "no_feed":
    case "not_started":
    case "no_connection":
    case "offline":
    case "channel_gone":
    case "folder":
    case "no_data":
    case "import":
    case "stopped":
      return t(`live:rec.reason.${reason}`);
    default:
      return t("live:rec.reason.other");
  }
}

/** A rule's kind in words: "Every episode", "New episodes", "One program", "The movie, at any airing". */
export function kindWords(kind: RuleKind): string {
  return t(`live:rec.kind.${kind}`);
}

/** How a rule keeps what it records. */
export function keepWords(rule: Pick<Rule, "keep" | "keep_latest">): string {
  if (rule.keep === "latest") return t("live:rec.keep.latest", { count: rule.keep_latest ?? 1 });
  return t(`live:rec.keep.${rule.keep}`);
}

/** A priority in words. */
export function priorityWords(priority: Priority): string {
  return t(`live:rec.priority.${priority}`);
}

/** Padding in words: "On time", "Ends 2 min late", or "Starts 1 min early, ends 5 min late". */
export function paddingWords(rule: Pick<Rule, "padding_before" | "padding_after">): string {
  if (!rule.padding_before && !rule.padding_after) return t("live:rec.onTime");
  const before = Math.round(rule.padding_before / 60);
  const after = Math.round(rule.padding_after / 60);
  if (!after) return t("live:rec.paddingEarly", { count: before });
  if (!before) return t("live:rec.paddingLate", { count: after });
  return t("live:rec.paddingBoth", { before, after });
}

/** A recording's line: "S5 E4 · Missiles", or its year. */
export function recordingLine(r: Pick<Recording, "season" | "episode" | "subtitle" | "year">): string | null {
  return programLine(r) ?? (r.year ? String(r.year) : null);
}
