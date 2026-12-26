// A show's seasons and episodes in words (DESIGN.md#a-shows-seasons-and-episodes):
// an episode's code ("S5 E4", "Special 1", "S1 E1–2"), a season's name,
// when an episode still to air airs, and the episode's address, the
// show's with the season and the episode.
import type { components } from "../schema";
import { date, dayKey } from "../format";
import { t } from "../i18n";

export type ShowDetail = components["schemas"]["ShowDetail"];
export type SeasonDetail = components["schemas"]["SeasonDetail"];
export type EpisodeInfo = components["schemas"]["EpisodeInfo"];

/** Specials' season number: the last tab, never among the show's seasons. */
export const SPECIALS = 0;

/** The address of a show on a season, with an episode's row open where one is named. */
export function episodePath(show: string, season: number, episode?: number | null): string {
  const base = `/works/${show}/season-${season}`;
  return episode == null ? base : `${base}/episode-${episode}`;
}

/** A season or episode number from its address's part ("season-5" → 5); null when it isn't one. */
export function numberFrom(part: string | undefined, prefix: "season" | "episode"): number | null {
  const found = new RegExp(`^${prefix}-(\\d{1,4})$`).exec(part ?? "");
  return found ? Number(found[1]) : null;
}

/** The numbers of the others in a row: a double episode's second, else none. */
export function alsoOf(episode: EpisodeInfo): number[] {
  return (episode.also ?? []).flatMap((e) => e.number ?? []);
}

/** `numbers` in order, each run of them as its first and last: 1, 2 and 4 as [1, 2] and [4, 4]. */
function runsOf(numbers: number[]): [number, number][] {
  const runs: [number, number][] = [];
  for (const n of [...new Set(numbers)].sort((a, b) => a - b)) {
    const run = runs.at(-1);
    if (run && run[1] === n - 1) run[1] = n;
    else runs.push([n, n]);
  }
  return runs;
}

/** Numbers as they're listed: "4", "1–2", or "1, 3" where the one between is a row of its own. */
const listed = (numbers: number[]) =>
  runsOf(numbers)
    .map(([number, last]) => (last === number ? String(number) : t("shows:code.run", { number, last })))
    .join(", ");

/**
 * An episode's code wherever it's written (Play, cards, the player):
 * "S5 E4"; "S1 E1–2" for two in one file, `also` the numbers of the others
 * in its row, "S1 E1, E3" where they don't follow on; "Special 1",
 * "Specials 1–2".
 */
export function episodeCode(
  season: number,
  number: number | null | undefined,
  also?: readonly number[] | null,
): string {
  if (number == null) return season === SPECIALS ? t("shows:code.specials") : t("shows:code.season", { season });
  const numbers = [number, ...(also ?? [])];
  if (season === SPECIALS)
    return also?.length
      ? t("shows:code.severalSpecials", { numbers: listed(numbers) })
      : t("shows:code.special", { number });
  const episodes = runsOf(numbers)
    .map(([number, last]) =>
      last === number ? t("shows:code.number", { number }) : t("shows:code.numbers", { number, last }),
    )
    .join(", ");
  return t("shows:code.episode", { season, episodes });
}

/** A row's number: "4", "1–2", "1, 3". */
export function rowNumber(episode: EpisodeInfo): string {
  return episode.number == null ? "" : listed([episode.number, ...alsoOf(episode)]);
}

/** A row's title: the episode's, or those in one file joined with a slash. */
export function rowTitle(episode: EpisodeInfo): string {
  return titlesTogether(
    episode.title,
    episode.also?.map((e) => e.title),
  );
}

/** Titles in one file, as a row joins them: "Pilot / Second Shift". */
export function titlesTogether(title: string, also?: string[]): string {
  return [title, ...(also ?? [])].join(" / ");
}

/** A season's name: "Season 5", "Specials". */
export function seasonName(number: number): string {
  return number === SPECIALS ? t("shows:seasons.specials") : t("shows:seasons.season", { number });
}

/** Today in the browser's calendar, `YYYY-MM-DD`, as air dates are written. */
export function today(now = new Date()): string {
  return dayKey(now);
}

/** Days from today to a `YYYY-MM-DD`, by the calendar. */
function daysUntil(day: string, from: string): number {
  return Math.round((Date.parse(`${day}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);
}

/** An air date as the row writes it: "Sep 24, 2025". */
export function airDate(day: string): string {
  const at = Date.parse(`${day}T00:00:00Z`);
  return Number.isNaN(at) ? day : date(at, { dateStyle: "medium", timeZone: "UTC" });
}

/**
 * When an episode still to air airs: "Airs tomorrow", "Airs Friday",
 * "Airs December 3"; `inLine`, the words for mid-sentence. Airs, not
 * arrives, which on a server with requests reads as a copy landing.
 */
export function airs(day: string, from = today(), inLine = false): string {
  const key = inLine ? "shows:airs.inLine" : "shows:airs";
  const days = daysUntil(day, from);
  const at = Date.parse(`${day}T00:00:00Z`);
  if (Number.isNaN(at)) return t(`${key}.on`, { day });
  if (days <= 0) return t(`${key}.today`);
  if (days === 1) return t(`${key}.tomorrow`);
  if (days < 7) return t(`${key}.on`, { day: date(at, { weekday: "long", timeZone: "UTC" }) });
  return t(`${key}.on`, { day: date(at, { month: "long", day: "numeric", timeZone: "UTC" }) });
}

/** A row's length in minutes, as an episode list counts them: "53 min", "99 min". */
export function rowLength(ms: number): string {
  return t("duration.minutes", { minutes: Math.max(1, Math.round(ms / 60_000)) });
}

/** How long a row runs: the provider's runtime, else its copy's, adding up two in one file. */
export function runtimeOf(episode: EpisodeInfo): number | null {
  // Two episodes in one file: the server adds up both runtimes.
  return episode.runtime_ms ?? episode.duration_ms ?? null;
}
