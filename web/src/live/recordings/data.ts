// What recordings ask the server (specs/live.md, "As built: recordings"):
// the rules, the schedule with its conflicts, the recordings that ended,
// and the words they share with the guide, the program's detail and the
// player. A member sees only its own profile's; administrators see
// everyone's, with whose each is (Settings → Users' accounts).
import { infiniteQueryOptions, useQuery } from "@tanstack/react-query";
import { api, call, Failure } from "../../api";
import { locale, t } from "../../i18n";
import type { components } from "../../schema";
import { accountsQuery } from "../../users/data";
import { programLine, timeOfDay } from "../player/data";
import type { ProgramView } from "../watch";

export type Rule = components["schemas"]["Rule"];
export type RuleKind = components["schemas"]["RuleKind"];
export type Keep = components["schemas"]["Keep"];
export type Priority = components["schemas"]["Priority"];
export type NewRule = components["schemas"]["NewRule"];
export type RuleChange = components["schemas"]["RuleChange"];
export type Recording = components["schemas"]["RecordingView"];
export type Conflict = components["schemas"]["ConflictView"];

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
export const recordedQuery = infiniteQueryOptions({
  queryKey: [...recordingsKey, "recorded"],
  queryFn: ({ pageParam }) =>
    call(api.GET("/api/v1/live/recordings", { params: { query: pageParam ? { after: pageParam } : {} } })),
  initialPageParam: "",
  getNextPageParam: (page) => page.next ?? undefined,
  retry: false,
  staleTime: 30_000,
});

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

/** Profiles' names by id, for an administrator: whose a rule or recording is. */
export function useNames(admin: boolean): ReadonlyMap<string, string> {
  const accounts = useQuery({ ...accountsQuery, enabled: admin, staleTime: 5 * 60_000 });
  const names = new Map<string, string>();
  for (const account of accounts.data ?? [])
    for (const profile of account.profiles) names.set(profile.id, profile.name);
  return names;
}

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

/**
 * Don't record one airing. A one-off's rule goes with it; a series' rule
 * skips the airing. One under way is stopped by its recording either way:
 * dropping its rule leaves what's recording now alone. Answers its rule,
 * as it was, where it has one.
 */
export async function unrecord(recording: Recording, known: Rule | undefined): Promise<Rule | undefined> {
  // Its rule, asked for when the rules aren't read yet: a one-off's mustn't be left behind.
  let rule = known;
  if (!rule && recording.rule) {
    try {
      rule = await call(api.GET("/api/v1/live/rules/{id}", { params: { path: { id: recording.rule } } }));
    } catch (error) {
      if (!(error instanceof Failure && error.status === 404)) throw error;
    }
  }
  const oneOff = !!rule && (rule.kind === "program" || rule.kind === "movie");
  // The rule first: dropping it leaves a recording under way alone, so a
  // failure after it leaves a mark with no rule, which trying again stops.
  // Gone already (an earlier try got this far) is as good as dropped.
  if (oneOff) {
    try {
      await call(api.DELETE("/api/v1/live/rules/{id}", { params: { path: { id: rule!.id } } }));
    } catch (error) {
      if (!(error instanceof Failure && error.status === 404)) throw error;
    }
  }
  if (recording.state === "recording" || !oneOff)
    await call(api.DELETE("/api/v1/live/recordings/{id}", { params: { path: { id: recording.id } } }));
  else {
    // One that started since it was read outlives its rule: it's stopped
    // too. One still to come went with its rule (`404`).
    try {
      await call(api.DELETE("/api/v1/live/recordings/{id}", { params: { path: { id: recording.id } } }));
    } catch (error) {
      if (!(error instanceof Failure && error.status === 404)) throw error;
    }
  }
  return rule;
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
  for (let tried = 1; ; tried++) {
    try {
      const answer = await call(
        api.POST("/api/v1/live/recordings/{id}/restore", { params: { path: { id: recording.id } } }),
      );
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

/** A day as the schedule names it: "Today", "Tomorrow", "Thursday" or "Thursday, December 4". */
export function dayName(ms: number, now = Date.now()): string {
  const day = startOfDay(ms);
  const today = startOfDay(now);
  const days = Math.round((day - today) / 86_400_000);
  if (days === 0) return t("live:rec.today");
  if (days === 1) return t("live:rec.tomorrow");
  if (days === -1) return t("live:rec.yesterday");
  const options: Intl.DateTimeFormatOptions =
    days > 1 && days < 7 ? { weekday: "long" } : { weekday: "long", month: "long", day: "numeric" };
  return new Date(ms).toLocaleDateString(locale(), options);
}

function startOfDay(ms: number): number {
  const d = new Date(ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

/** "tonight at 9:00 PM", "today at 2:00 PM", "tomorrow at 9:00 PM", "yesterday at 9:00 PM", "Thursday at 9:00 PM". */
export function whenWords(ms: number, now = Date.now()): string {
  const days = Math.round((startOfDay(ms) - startOfDay(now)) / 86_400_000);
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

/** The next priority up, for a conflict's fix; none past the highest. */
export function raised(priority: Priority): Priority | null {
  const order: Priority[] = ["lowest", "low", "normal", "high", "highest"];
  const i = order.indexOf(priority);
  return i >= 0 && i < order.length - 1 ? order[i + 1]! : null;
}

/** A recording's line: "S5 E4 · Missiles", or its year. */
export function recordingLine(r: Pick<Recording, "season" | "episode" | "subtitle" | "year">): string | null {
  return programLine(r) ?? (r.year ? String(r.year) : null);
}
