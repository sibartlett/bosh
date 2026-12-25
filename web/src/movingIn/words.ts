// The move's codes in plain words, each with what to do
// (specs/moving-in.md#progress-and-the-report): the server sends codes,
// and more may come, so one it doesn't know yet is said generally rather
// than dropped.
import { andList, count, nameList } from "../format";
import type { Report } from "./data";
import { i18n, t } from "../i18n";

/** A code's words by `key`, or its group's `other` words for one not known yet. */
function coded(
  key: (code: string) => string,
  code: string | null | undefined,
  values: Record<string, unknown> = {},
): string {
  const known = code && /^[a-z_]+$/.test(code) ? key(code) : null;
  if (known && i18n.exists(known, values)) return t(known as "movingIn:steps.backup", values);
  return t(key("other") as "movingIn:steps.other", values);
}

/** A step of the move: "Watch history". */
export function stepName(step: string): string {
  return coded((c) => `movingIn:steps.${c}`, step);
}

/** A step within a sentence: "the backup". */
export function stepInSentence(step: string): string {
  return coded((c) => `movingIn:stepsOn.${c}`, step);
}

/** Why a Plex title wasn't found, and what to do. */
export function notFoundWhy(why: string): { why: string; todo: string } {
  return { why: coded((c) => `movingIn:notFound.${c}`, why), todo: coded((c) => `movingIn:notFoundTodo.${c}`, why) };
}

/** Why a library couldn't be made or used, with what to do. */
export function libraryProblem(problem: string, library: string): string {
  return coded((c) => `movingIn:libraryProblem.${c}`, problem, { library });
}

/** Why a person's part is incomplete, or they couldn't be made, with what to do. */
export function personWhy(why: string, name: string): string {
  return coded((c) => `movingIn:personWhy.${c}`, why, { name });
}

/** What of a person's Plex limits or data couldn't be kept, with what to do. */
export function personNotKept(code: string, name: string): string {
  return coded((c) => `movingIn:personNotKept.${c}`, code, { name });
}

/** The reasons a person's Plex part isn't kept that are said in a line of their own. */
const NOT_KEPT_OWN_LINE = new Set([
  "plex_limits_unread",
  "only_libraries_brought",
  "libraries_closed",
  "history_unread",
  "plays_unread",
  "playlists_unread",
  "picture_unread",
  "picture_unsupported",
  // None of their limits could be set, so not a near match: a child's profile would open everything.
  "limits",
]);

/**
 * A person's not-kept codes as the lines to say: each with a line of its own
 * as it is, and every other (Plex limits matched only nearly, or a code not
 * known yet) once, as `other`, where the first of them came.
 */
export function notKeptLines(codes: readonly string[] | null | undefined): string[] {
  const lines: string[] = [];
  for (const code of codes ?? []) {
    const line = NOT_KEPT_OWN_LINE.has(code) ? code : "other";
    if (!lines.includes(line)) lines.push(line);
  }
  return lines;
}

/** Whether a line of {@link notKeptLines} asks for a look, or only says how it is. */
export const needsALook = (code: string) => code !== "only_libraries_brought";

/** Reasons only the report says: a picture is brought as the move runs. */
const REPORT_ONLY_NOT_KEPT = new Set(["picture_unread", "picture_unsupported", "limits"]);

/** A line of what isn't kept in a person's plan, or null for a reason only the report says. */
export function planNotKept(code: string): string | null {
  if (REPORT_ONLY_NOT_KEPT.has(code)) return null;
  return coded((c) => `movingIn:limits.notKept.${c}`, code);
}

/** What became of a person's Plex PIN. */
export function pinOutcome(outcome: string, name: string): string {
  return coded((c) => `movingIn:pinOutcome.${c}`, outcome === "had_one" ? "had_pin" : outcome, { name });
}

/** What of a Plex filter couldn't be kept: its part, and why. */
export function filterNotKept(why: string, part: string): string {
  return coded((c) => `movingIn:filterNotKept.${c}`, why, { part: why === "order" ? plexSort(part) : part });
}

/** The matches of Plex's that weren't kept for one reason, with what to do and the titles the report lists. */
export function matchLost(lost: NonNullable<Report["care"]["matches"]["not_kept"]>[number]): string {
  const more = lost.count - lost.titles.length;
  const names = nameList(lost.titles);
  return coded((c) => `movingIn:report.edits.matchLost.${c}`, lost.why, {
    count: lost.count,
    n: count(lost.count),
    list: more > 0 ? t("movingIn:report.edits.andMore", { list: names, n: count(more) }) : names,
  });
}

/** Why a recording rule wasn't made, with what to do. */
export function ruleWhy(why: string, channel: string | null | undefined): string {
  return coded((c) => `movingIn:ruleWhy.${c}`, why, { channel: channel ?? t("movingIn:report.rules.itsChannel") });
}

/** What of a recording rule isn't kept. */
export function ruleNotKept(codes: readonly string[]): string {
  return andList(codes.map((code) => coded((c) => `movingIn:ruleNotKept.${c}`, code)));
}

/** A whole part Plex wouldn't give. */
export function careProblem(code: string): string {
  return coded((c) => `movingIn:careProblem.${c}`, code);
}

/** Why a run stopped. */
export function stoppedWhy(why: string | null | undefined, when: string): string {
  return coded((c) => `movingIn:stoppedWhy.${c}`, why ?? "stopped", { when });
}

/** What a Plex library holds, by its kind: "812 movies". */
export function itemsOf(kind: string, items: number): string {
  return coded((c) => `movingIn:items.${c}`, kind, { count: items, n: count(items) });
}

/** A managed user's Plex preset: "Teen". */
export function presetName(preset: string | null | undefined): string | null {
  if (!preset) return null;
  return coded((c) => `movingIn:presets.${c}`, preset);
}

/** Plex's sort, as a filter writes it (`userRating`, `episode.addedAt`), in plain words; one not known yet, as Plex writes it. */
export function plexSort(key: string): string {
  const known = /^[A-Za-z.]+$/.test(key) ? `movingIn:plexSorts.${key.replace(/\./g, "_")}` : null;
  if (known && i18n.exists(known)) return t(known as "movingIn:steps.backup");
  return key;
}

/** A smart one sorted by title, as Bosh lacks Plex's sort, named. */
export function orderLine(title: string, part: string): string {
  return t("movingIn:report.cols.order", { title, order: plexSort(part) });
}
