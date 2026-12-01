// The move's codes in plain words, each with what to do
// (specs/moving-in.md#progress-and-the-report): the server sends codes,
// and more may come, so one it doesn't know yet is said generally rather
// than dropped.
import { andList, count } from "../format";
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

/** What became of a person's Plex PIN. */
export function pinOutcome(outcome: string, name: string): string {
  return coded((c) => `movingIn:pinOutcome.${c}`, outcome === "had_one" ? "had_pin" : outcome, { name });
}

/** What of a Plex filter couldn't be kept: its part, and why. */
export function filterNotKept(why: string, part: string): string {
  return coded((c) => `movingIn:filterNotKept.${c}`, why, { part });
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
