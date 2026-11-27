// A show's seasons and episodes in words (DESIGN.md#a-shows-seasons-and-episodes):
// an episode's code ("S5 E4", "Special 1", "S1 E1–2"), a season's name,
// when an episode still to air arrives, and the episode's address, the
// show's with the season and the episode.
import type { components } from "../schema";
import { date } from "../format";
import { t } from "../i18n";

export type ShowDetail = components["schemas"]["ShowDetail"];
export type SeasonInfo = components["schemas"]["SeasonInfo"];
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

/** The last episode a row covers: a double episode's second, else none. */
export function lastOf(episode: EpisodeInfo): number | null {
  const last = episode.also?.at(-1)?.number;
  return last != null && last !== episode.number ? last : null;
}

/**
 * An episode's code wherever it's written (Play, cards, the player):
 * "S5 E4"; "S1 E1–2" for two in one file; "Special 1" for a special.
 */
export function episodeCode(season: number, number: number | null | undefined, last?: number | null): string {
  if (number == null) return season === SPECIALS ? t("shows:code.specials") : t("shows:code.season", { season });
  if (season === SPECIALS) return t("shows:code.special", { number });
  return last != null ? t("shows:code.pair", { season, number, last }) : t("shows:code.episode", { season, number });
}

/** A row's number: "4", "1–2". */
export function rowNumber(episode: EpisodeInfo): string {
  const last = lastOf(episode);
  if (episode.number == null) return "";
  return last != null ? t("shows:code.run", { number: episode.number, last }) : String(episode.number);
}

/** A row's title: the episode's, or both of two in one file joined with a slash. */
export function rowTitle(episode: EpisodeInfo): string {
  return [episode.title, ...(episode.also ?? []).map((e) => e.title)].join(" / ");
}

/** A season's name: "Season 5", "Specials". */
export function seasonName(number: number): string {
  return number === SPECIALS ? t("shows:seasons.specials") : t("shows:seasons.season", { number });
}

/** Today in the browser's calendar, `YYYY-MM-DD`, as air dates are written. */
export function today(now = new Date()): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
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
 * When an episode still to air arrives: "Arrives tomorrow", "Arrives
 * Friday", "Arrives December 3"; `inLine`, the words for mid-sentence.
 */
export function arrives(day: string, from = today(), inLine = false): string {
  const key = inLine ? "shows:arrives.inLine" : "shows:arrives";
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
  // Two episodes in one file run as long as the file, not the first of them.
  return episode.also?.length ? (episode.duration_ms ?? episode.runtime_ms ?? null) : (episode.runtime_ms ?? episode.duration_ms ?? null);
}
