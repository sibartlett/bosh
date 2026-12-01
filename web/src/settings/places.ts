// The languages and countries offered for titles, summaries and ratings:
// the same lists as setup's "Your server" step (mockups/web/signin.html),
// with whatever the server has already kept, so it's never hidden.
import { locale, t } from "../i18n";

/** BCP 47 tags, each named in its own language. */
const languages = ["de", "en", "es", "fr", "it", "nl", "pt", "sv", "ja"];
/** ISO 3166 codes, named in the interface's language. */
const countries = ["AU", "CA", "FR", "DE", "IE", "NL", "NZ", "ES", "GB", "US"];

function named(type: "language" | "region", code: string, locale: string): string {
  try {
    return new Intl.DisplayNames([locale], { type }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** A language's name in itself ("Français"), first letter up. */
export function languageName(tag: string): string {
  const name = named("language", tag, tag);
  let first: string;
  try {
    first = name.charAt(0).toLocaleUpperCase(tag);
  } catch {
    // A tag the browser doesn't know as a locale: never a reason to fail.
    first = name.charAt(0).toUpperCase();
  }
  return first + name.slice(1);
}

/** A language's name in the interface's language ("French"). */
export function languageNameShown(tag: string): string {
  return named("language", tag, locale());
}

/** A country's name in the interface's language. */
export function countryName(code: string): string {
  return named("region", code, locale());
}

/** The languages to choose from, by name, with `current` among them. */
export function languageChoices(current: string): { value: string; label: string }[] {
  const tags = languages.includes(current) ? languages : [...languages, current];
  return tags
    .map((tag) => ({ value: tag, label: languageName(tag) }))
    .sort((a, b) => a.label.localeCompare(b.label, locale()));
}

/** The countries to choose from, by name, with `current` among them. */
export function countryChoices(current: string): { value: string; label: string }[] {
  const codes = countries.includes(current) ? countries : [...countries, current];
  return codes
    .map((code) => ({ value: code, label: countryName(code) }))
    .sort((a, b) => a.label.localeCompare(b.label, locale()));
}

/** The choice that follows the server's, as against one set. */
export const followsServer = "";

/**
 * `choices` with the server's own first: chosen, the library follows the
 * server's when that changes; `named` is what it is now, where it's known.
 */
export function withServers(
  choices: { value: string; label: string }[],
  named: string | undefined,
): { value: string; label: string }[] {
  return [
    { value: followsServer, label: named ? t("settings:place.serversNamed", { named }) : t("settings:place.servers") },
    ...choices,
  ];
}

/**
 * The language and country this browser's settings suggest, among those
 * offered (setup's "Your server" step): from its languages, first to
 * last ("fr-CA" says French, and Canada). What it doesn't say, `fallback`.
 */
export function browserPlace(
  fallback: { language: string; country: string },
  said: readonly string[] = globalThis.navigator?.languages ?? [],
): { language: string; country: string } {
  let language: string | undefined;
  let country: string | undefined;
  for (const tag of said) {
    let parsed: Intl.Locale;
    try {
      parsed = new Intl.Locale(tag);
    } catch {
      continue;
    }
    if (!language && languages.includes(parsed.language)) language = parsed.language;
    if (!country && parsed.region && countries.includes(parsed.region)) country = parsed.region;
  }
  return { language: language ?? fallback.language, country: country ?? fallback.country };
}

/** The IANA time zones this browser knows, with UTC: the server's own may be set to any of them. */
function timeZones(): string[] {
  let known: string[] = [];
  try {
    known = Intl.supportedValuesOf("timeZone");
  } catch {
    // A browser without the list: the zone set, and UTC.
  }
  return known.includes("UTC") ? known : ["UTC", ...known];
}

/** This browser's own time zone, as an IANA name, where it says one. */
export function browserTimeZone(): string | undefined {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || undefined;
  } catch {
    return undefined;
  }
}

/** "UTC+1" for a zone now, where the browser can say. */
function offsetNow(zone: string, locale: string): string | undefined {
  try {
    const parts = new Intl.DateTimeFormat(locale, { timeZone: zone, timeZoneName: "shortOffset" }).formatToParts(
      new Date(),
    );
    return parts.find((part) => part.type === "timeZoneName")?.value;
  } catch {
    return undefined;
  }
}

/** A time zone as people read it: "Europe/London (GMT+1)", its underscores spaces. */
export function timeZoneName(zone: string): string {
  const named = zone.replaceAll("_", " ");
  // UTC is its own offset: "UTC (GMT)" says it twice.
  const offset = zone === "UTC" || zone.startsWith("Etc/") ? undefined : offsetNow(zone, locale());
  return offset ? t("settings:place.zoneNamed", { zone: named, offset }) : named;
}

let zoneChoices: { locale: string; quarter: number; choices: { value: string; label: string }[] } | null = null;

/** The time zones to choose from, by IANA name, with `current` among them; their offsets as of this quarter-hour (some clocks change on the half hour). */
export function timeZoneChoices(current: string): { value: string; label: string }[] {
  const quarter = Math.floor(Date.now() / 900_000);
  if (zoneChoices?.locale !== locale() || zoneChoices.quarter !== quarter) {
    zoneChoices = {
      locale: locale(),
      quarter,
      choices: timeZones().map((zone) => ({ value: zone, label: timeZoneName(zone) })),
    };
  }
  const { choices } = zoneChoices;
  return choices.some((choice) => choice.value === current)
    ? choices
    : [{ value: current, label: timeZoneName(current) }, ...choices];
}
