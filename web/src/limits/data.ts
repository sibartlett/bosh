// What the limits editor asks the server (specs/accounts.md#limits), and
// the arithmetic it shares with the server: every age limit comes down to
// an age (#age-limits), so the editor can say which, and gray out what's
// past the main profile's. Only administrators and an account's main
// profile ever reach these: a child's profile never reads labels, limits
// or a birthday.
import { useQuery } from "@tanstack/react-query";
import { useRef } from "react";
import { limits } from "../../../crates/i18n/locales/en.json";
import { api, call } from "../api";
import { date } from "../format";
import { currentLanguage, locale, t, type Language } from "../i18n";
import type { components } from "../schema";
import { meQuery } from "../signin/session";

export { labelsQuery } from "./labelData";
export { LABELS_AT_MOST, sameLabel, hasLabel } from "./labelNames";

export type Limits = components["schemas"]["Limits"];
export type AgeLimit = components["schemas"]["AgeLimit"];
export type LimitsInfo = components["schemas"]["ProfileLimitsInfo"];
export type ShowMode = components["schemas"]["ShowMode"];
export type AwayQuality = components["schemas"]["AwayQuality"];
export type RatingSystem = components["schemas"]["RatingSystem"];
export type SeesLine = components["schemas"]["SeesLine"];
export type CheckedWork = components["schemas"]["CheckedWork"];

/** How an age limit is picked: none, or one of three ways. */
export type AgeHow = "none" | AgeLimit["how"];

/** The oldest age a limit holds to; a birthday's ends here (accounts.md#age-limits). */
export const AGE_AT_MOST = 21;
/** Streams at once, at most. */
export const STREAMS_AT_MOST = 20;
/** The earliest birth year a birthday limit takes. */
export const BORN_SINCE = 1900;

export function limitsQuery(profile: string) {
  return {
    queryKey: ["limits", profile],
    queryFn: () => call(api.GET("/api/v1/profiles/{id}/limits", { params: { path: { id: profile } } })),
  };
}

export function seesQuery(profile: string) {
  return {
    queryKey: ["limits", profile, "sees"],
    queryFn: () => call(api.GET("/api/v1/profiles/{id}/sees", { params: { path: { id: profile } } })),
  };
}

export function checkQuery(profile: string, q: string) {
  return {
    queryKey: ["limits", profile, "check", q],
    queryFn: () =>
      call(api.GET("/api/v1/profiles/{id}/sees/check", { params: { path: { id: profile }, query: { q } } })),
  };
}

/** Each country's ratings, youngest first. */
export const ratingsQuery = {
  queryKey: ["limits", "ratings"],
  queryFn: () => call(api.GET("/api/v1/limits/ratings")),
  staleTime: Infinity,
};

/**
 * A month of a year, January being 1. This month, as the server counts it
 * (in its time zone, accounts.md#age-limits), comes with the limits:
 * their `month`.
 */
export type Month = { year: number; month: number };

/**
 * Whether two ratings are written the same, as the server compares them
 * (`same_rating`, crates/catalog/src/ratings.rs): in any case, without
 * spaces, dashes, slashes or dots, or a leading "Rated". "PG-13" is "pg13".
 */
function sameRating(a: string, b: string): boolean {
  const normal = (rating: string) =>
    rating
      .trim()
      .replace(/^rated /i, "")
      .replace(/[ \-_/.]/g, "")
      .toUpperCase();
  return normal(a) === normal(b);
}

/** A rating as the table lists it, in the table's own spelling, however `rating` spells it. */
export const listedRating = (system: RatingSystem | undefined, rating: string) =>
  system?.ratings.find((r) => sameRating(r.rating, rating));

/** The age a rating is for, if the table knows it. */
export function ratingAge(systems: readonly RatingSystem[], country: string, rating: string): number | null {
  const system = systems.find((s) => s.country === country);
  return listedRating(system, rating)?.age ?? null;
}

/** A birthday's age in `now`: going up on the first of the month, none from 21 on. */
export function birthdayAge(month: number, year: number, now: Month): number | null {
  const age = Math.max(0, now.year - year - (now.month < month ? 1 : 0));
  return age < AGE_AT_MOST ? age : null;
}

/** This month's birthday for an age, as a birthday limit starts: 20 at most, as one of 21 is no limit. */
export function birthdayFor(age: number, now: Month): Month {
  return { month: now.month, year: now.year - Math.min(age, AGE_AT_MOST - 1) };
}

/** The age a limit holds a profile to, or null for none. A rating the table doesn't know holds to all ages, as the server reads it. */
export function ageOf(age: AgeLimit | null | undefined, systems: readonly RatingSystem[], now: Month): number | null {
  if (!age) return null;
  switch (age.how) {
    case "age":
      return age.age;
    case "rating":
      return ratingAge(systems, age.country, age.rating) ?? 0;
    case "birthday":
      return birthdayAge(age.month, age.year, now);
  }
}

/** When a birthday's limit next goes up: the first of the birth month, and to what (none once it ends). */
export function nextBirthday(month: number, year: number, now: Month): { at: Date; to: number | null } | null {
  const age = birthdayAge(month, year, now);
  if (age === null) return null;
  const nextYear = now.month < month ? now.year : now.year + 1;
  return { at: new Date(Date.UTC(nextYear, month - 1, 1)), to: age + 1 < AGE_AT_MOST ? age + 1 : null };
}

/**
 * The highest rating of a system at or under an age, if it has one:
 * Portugal's youngest is M/3. Of several for the same age, the one whose
 * name carries it ("MA15+" over "M"), else the first listed ("C" over "D"
 * in Mexico), as the server picks.
 */
export function ratingWithin(system: RatingSystem | undefined, age: number): string | null {
  const under = system?.ratings.filter((r) => r.age <= age) ?? [];
  const oldest = under.at(-1)?.age;
  if (oldest === undefined) return null;
  const at = under.filter((r) => r.age === oldest);
  return (at.find((r) => namesAge(r.rating, oldest)) ?? at[0])?.rating ?? null;
}

/** The countries with a rating within a main profile's age, `most`: one with none is left out of the choice (decision 111 in #492). */
export function countriesWithin(systems: readonly RatingSystem[], most: number | null): RatingSystem[] {
  return systems.filter((system) => most === null || system.ratings.some((r) => r.age <= most));
}

/** A rating in a country's system, as a limit names it; none of them ("") while nothing is chosen. */
export type RatingPicked = { country: string; rating: string };

/**
 * A limit set by a rating, or by another way at the age `age`, in `country`:
 * the rating within that age, none ("") where the country's youngest is past
 * it. The age then stays in force until a rating is picked.
 */
export function ratedAt(systems: readonly RatingSystem[], country: string, age: number): RatingPicked {
  const system = systems.find((s) => s.country === country);
  return { country, rating: ratingWithin(system, age) ?? "" };
}

/**
 * Changes a limit's rating or its country, wherever they're chosen. Another
 * country gives the rating within the age in force, so it never loosens the
 * limit; one the limit was in since a rating was last picked gives the
 * rating it had there. Neither is past `most`.
 */
export function useRatingChange(
  systems: readonly RatingSystem[],
  shown: RatingPicked,
  age: number,
  most: number = AGE_AT_MOST,
) {
  const had = useRef<{ last: RatingPicked; ratings: Map<string, string> } | null>(null);
  return {
    toCountry: (country: string): RatingPicked => {
      const last = had.current?.last;
      // Changed some other way meanwhile (a save refused): what it had is over.
      const same = last?.country === shown.country && last.rating === shown.rating;
      const ratings = new Map(same ? had.current?.ratings : []).set(shown.country, shown.rating);
      const was = ratings.get(country) ?? "";
      const wasAge = ratingAge(systems, country, was);
      const next =
        wasAge !== null && wasAge <= most ? { country, rating: was } : ratedAt(systems, country, Math.min(age, most));
      had.current = { last: next, ratings };
      return next;
    },
    toRating: (rating: string): RatingPicked => {
      had.current = null;
      return { country: shown.country, rating };
    },
  };
}

/** Whether a rating's name carries `age` as a number of its own ("12A", "FSK 16"; not "R"). */
function namesAge(rating: string, age: number): boolean {
  return rating.split(/\D+/).includes(String(age));
}

/** Countries as the server's words for limits name them, which What … sees is written in: each language's (crates/i18n/locales). */
const COUNTRIES: Record<Language, Readonly<Record<string, string>>> = { en: limits.sees.in };

/** A country as What … sees names it within a sentence ("the UK"); its code where the server has no words for it. */
export function countryInWords(code: string): string {
  return (COUNTRIES[currentLanguage()] ?? COUNTRIES.en)[code.toUpperCase()] ?? code;
}

/** When a birthday's limit next goes up, in words: "10 on March 1, 2027, and the limit ends at 21." */
export function birthdayWords(month: number, year: number, now: Month): string {
  const next = nextBirthday(month, year, now);
  if (!next) return "";
  const on = date(next.at, { month: "long", day: "numeric", year: "numeric", timeZone: "UTC" });
  return next.to === null
    ? t("limits:age.endsOn", { date: on, most: AGE_AT_MOST })
    : t("limits:age.nextOn", { age: next.to, date: on, most: AGE_AT_MOST });
}

/** The country whose ratings a new limit starts in: the one given, else the server's, else the browser's, else the US. */
export function startingCountry(
  systems: readonly RatingSystem[],
  prefer?: string | null,
  server?: string | null,
): string {
  const has = (code: string | null | undefined) => code && systems.some((s) => s.country === code);
  if (has(prefer)) return prefer as string;
  if (has(server)) return server as string;
  let region: string | undefined;
  try {
    region = new Intl.Locale(locale()).maximize().region;
  } catch {
    region = undefined;
  }
  if (has(region)) return region as string;
  if (has("US")) return "US";
  return systems[0]?.country ?? "US";
}

/**
 * Whether shown labels do anything: with an age limit, or showing only
 * them. Left over from an age limit taken off, they're idle.
 */
export function shownApply(shown: readonly string[], mode: ShowMode, hasAge: boolean): boolean {
  return shown.length > 0 && (hasAge || mode === "instead");
}

/** The best quality away from home, in its order: higher ranks are wider. */
export const awayQualities: AwayQuality[] = ["original", "p1080", "p720", "p480"];

export function qualityRank(q: AwayQuality): number {
  return awayQualities.length - awayQualities.indexOf(q);
}

/** Limits as the server's defaults have them: none. */
export function noLimits(): Limits {
  return {
    age: null,
    away: true,
    away_quality: "original",
    conversion: true,
    downloads: true,
    download_devices: null,
    send_downloads: false,
    manage_downloads: false,
    hidden: [],
    offline_days: null,
    libraries: null,
    live_groups: null,
    live_tv: { record: true, watch: true },
    show: "as_well",
    shown: [],
    streams: 3,
    subtitles: true,
    unrated: false,
    wanting: false,
  };
}

/**
 * Limits brought within a main profile's (`top`), as the server's own check
 * has it (crates/limits `Limits::within`): what a main profile saves for its
 * other profiles. A profile an administrator set wider keeps its wider
 * values in storage; a main profile's next change narrows them all, since
 * the server refuses the change otherwise.
 */
export function clampTo(own: Limits, top: Limits, systems: readonly RatingSystem[], now: Month): Limits {
  const out: Limits = { ...own, live_tv: { ...own.live_tv } };
  if (top.libraries) {
    // Only ever narrower: none in common stays none, never all of the main profile's.
    out.libraries =
      own.libraries === null ? [...top.libraries] : own.libraries.filter((id) => top.libraries?.includes(id));
  }
  if (top.live_groups) {
    // Live TV's groups, as libraries: only ever narrower.
    out.live_groups =
      own.live_groups === null ? [...top.live_groups] : own.live_groups.filter((id) => top.live_groups?.includes(id));
  }
  const topAge = ageOf(top.age, systems, now);
  if (topAge !== null) {
    const ownAge = ageOf(own.age, systems, now);
    // A birthday is the main profile's own: the profile is held to the age it gives.
    if (ownAge === null || ownAge > topAge)
      out.age = top.age?.how === "birthday" ? { how: "age", age: topAge } : top.age ? { ...top.age } : null;
    if (own.unrated && !top.unrated) out.unrated = false;
  }
  out.streams = Math.min(own.streams, top.streams);
  out.away = own.away && top.away;
  out.conversion = own.conversion && top.conversion;
  if (qualityRank(own.away_quality) > qualityRank(top.away_quality)) out.away_quality = top.away_quality;
  out.subtitles = own.subtitles && top.subtitles;
  out.downloads = own.downloads && top.downloads;
  // Downloads off for the whole account hold all three.
  if (!top.downloads) out.send_downloads = false;
  // Nor does any profile manage them under a limit on what it sees, its main profile's included.
  if (!top.downloads || top.age || top.libraries || top.hidden.length || top.shown.length) out.manage_downloads = false;
  out.live_tv.watch = own.live_tv.watch && top.live_tv.watch;
  out.live_tv.record = own.live_tv.record && top.live_tv.record;
  return out;
}

/** The server's country (Settings → Server), where a rating's country starts: from who's signed in, which the app has asked already, followed as it's asked again. */
export function useServerCountry(): string | null {
  return useQuery({ ...meQuery, enabled: false }).data?.server?.country ?? null;
}

/** A rating as a choice: "12A: Suitable for 12 and over", in the server's words; "12A: 12 and over" where it gives none. */
export function ratingChoice(rating: RatingSystem["ratings"][number]): string {
  if (rating.meaning) return t("limits:age.ratingMeaning", { rating: rating.rating, meaning: rating.meaning });
  return rating.age === 0
    ? t("limits:age.ratingAll", { rating: rating.rating })
    : t("limits:age.ratingAge", { rating: rating.rating, age: rating.age });
}
