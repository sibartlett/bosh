// Words for what the server sends as numbers and codes: times, a copy's
// picture, an audio track. In the language shown (specs/web.md#languages):
// the words from its catalog, numbers and dates through its `Intl`.
import { caseless } from "./caseless";
import { i18n, locale, t } from "./i18n";
import { languageName } from "./names";
import type { components } from "./schema";

/** "2 hr 10 min", "42 min", "under a minute". */
export function duration(ms: number): string {
  const minutes = Math.round(ms / 60_000);
  if (minutes < 1) return t("duration.underAMinute");
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours === 0) return t("duration.minutes", { minutes: rest });
  return rest === 0 ? t("duration.hours", { hours }) : t("duration.hoursMinutes", { hours, minutes: rest });
}

/** What's left from `position` of `total`, as Play's place says it: "42 min left". */
export function timeLeft(position: number, total: number): string {
  return t("duration.left", { duration: duration(Math.max(0, total - position)) });
}

/** A position as a clock shows it: "1:02:14", "4:05". */
export function clock(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = seconds % 60;
  const two = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`;
}

/**
 * A picture's size in the words people use: "4K", "1080p", "720p", "SD".
 * Wide films are shorter than their class, so the width decides first.
 */
export function resolution(width?: number | null, height?: number | null): string | null {
  if (!width && !height) return null;
  const w = width ?? 0;
  const h = height ?? 0;
  if (w >= 3200 || h >= 2000) return "4K";
  if (w >= 2200 || h >= 1300) return "1440p";
  if (w >= 1700 || h >= 1000) return "1080p";
  if (w >= 1100 || h >= 700) return "720p";
  return "SD";
}

/** Whether a dynamic range is HDR of any kind. */
export function isHdr(range?: string | null): boolean {
  return !!range && range !== "sdr";
}

/** A dynamic range's name: "HDR10", "Dolby Vision"; one the client doesn't know, as the server names it. */
export function rangeName(range: string): string {
  const key = `work:ranges.${range}`;
  return i18n.exists(key) ? t(key as `work:ranges.${"sdr" | "hdr10" | "hdr10plus" | "hlg" | "dolby_vision"}`) : range;
}

/** Channels as they're said: "Stereo", "5.1", "7.1", "Mono". */
export function channels(count?: number | null): string | null {
  if (!count) return null;
  if (count === 1) return t("audio.mono");
  if (count === 2) return t("audio.stereo");
  if (count === 6) return "5.1";
  if (count === 8) return "7.1";
  return t("audio.channels", { count });
}

/** A mark a track's label names after its language and title. */
export type TrackMark = components["schemas"]["TrackMark"];

/**
 * The marks the server says a track's label names, in words, in its order:
 * those the track has that its title doesn't already say, as the server
 * reads titles, so a mark isn't said twice.
 */
export function markWords(
  track: { label_marks?: readonly TrackMark[] },
  words: Partial<Record<TrackMark, string>>,
): string[] {
  // A page kept from an older server has none.
  return (track.label_marks ?? []).flatMap((mark) => words[mark] ?? []);
}

/**
 * An audio track in a few words: "English 5.1", "English · Commentary",
 * "English 5.1 · Audio description", with the marks its title doesn't say;
 * Original left out where `original` is false.
 */
export function audioLabel(
  track: {
    id: number;
    language?: string | null;
    title?: string | null;
    channels?: number | null;
    label_marks?: readonly TrackMark[];
  },
  { original = true }: { original?: boolean } = {},
): string {
  const language = track.language ? languageName(track.language) : null;
  const first = [language ?? track.title ?? t("audio.track", { id: track.id }), channels(track.channels)]
    .filter(Boolean)
    .join(" ");
  const titled = track.title && language && caseless(track.title) !== caseless(language);
  const marks = markWords(track, {
    audio_description: t("audio.description"),
    commentary: t("audio.commentary"),
    hearing_impaired: t("audio.hearingImpaired"),
    ...(original ? { original: t("audio.original") } : {}),
  });
  return [first, titled ? track.title : null, ...marks].filter(Boolean).join(" · ");
}

/** A number as it's said short: "22K", "870". */
export function compact(n: number): string {
  return n.toLocaleString(locale(), { notation: "compact", maximumFractionDigits: 1 });
}

/** Names use the locale’s punctuation, including the serial comma in US English. */
export function nameList(items: readonly string[]): string {
  return new Intl.ListFormat(locale()).format(items);
}

export function andList(items: readonly string[]): string {
  if (items.length <= 1) return items[0] ?? "";
  return t("list.and", { items: items.slice(0, -1).join(t("list.separator")), last: items.at(-1) });
}

/** A choice as it's said: "A, B or C". */
export function orList(items: readonly string[]): string {
  if (items.length <= 1) return items[0] ?? "";
  return t("list.or", { items: items.slice(0, -1).join(t("list.separator")), last: items.at(-1) });
}

/** A number with `digits` after the point: "23.4". */
export function decimal(n: number, digits: number): string {
  return n.toLocaleString(locale(), { minimumFractionDigits: digits, maximumFractionDigits: digits });
}

/** Bytes as people say them: "23.4 GB", "812 MB". */
export function size(bytes: number): string {
  const units = ["bytes", "kb", "mb", "gb", "tb"] as const;
  // As it's shown: whole bytes, and from 100 of a unit whole, else to a
  // tenth; rounded before the unit and the decimals are chosen, so
  // 99,960 bytes is 100 KB, not 100.0 KB, and 999,960 is 1.0 MB.
  const shown = (n: number, unit: number) =>
    unit === 0 || Math.round(n * 10) / 10 >= 100 ? Math.round(n) : Math.round(n * 10) / 10;
  let n = bytes;
  let unit = 0;
  while (shown(n, unit) >= 1000 && unit < units.length - 1) {
    n /= 1000;
    unit += 1;
  }
  const rounded = shown(n, unit);
  if (unit === 0) return t("size.bytes", { count: rounded, n: count(rounded) });
  return t(`size.${units[unit] ?? "kb"}`, { n: decimal(rounded, rounded >= 100 ? 0 : 1) });
}

/** How far, out of 100, kept with its unit on one line: "38 %". */
export function percent(n: number): string {
  return `${count(n)}\u00a0%`;
}

/** A count as it's said: "4,810". */
export function count(n: number): string {
  return n.toLocaleString(locale());
}

const dates = new Map<string, Intl.DateTimeFormat>();

/** What writes dates and times in the language shown, kept: making one takes far longer than using it. */
export function dateFormat(options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  // One that names no zone keeps the one it was made in, so a device that
  // changes zone needs another. Its clocks now, in January and in July tell
  // zones apart for less than asking the zone's name.
  const now = new Date();
  const year = now.getFullYear();
  const clocks = [now, new Date(year, 0), new Date(year, 6)].map((at) => at.getTimezoneOffset());
  const key = `${locale()} ${clocks} ${JSON.stringify(options)}`;
  let format = dates.get(key);
  if (!format) dates.set(key, (format = new Intl.DateTimeFormat(locale(), options)));
  return format;
}

/** A date or time as the language shown writes it. */
export function date(time: Date | number, options: Intl.DateTimeFormatOptions): string {
  return dateFormat(options).format(time);
}

/** A time of day as the language shown writes it: "10:42 PM"; by `zone`'s clock, given one. */
export function timeOfDay(at: Date | number, zone?: string): string {
  // A time that isn't one: nothing, rather than a page that fails to draw.
  if (!Number.isFinite(new Date(at).getTime())) return "";
  return date(at, { hour: "numeric", minute: "2-digit", timeZone: zone });
}

/** The start of `at`'s day in the browser's calendar (its midnight), in milliseconds. */
export function startOfDay(at: Date | number): number {
  const day = new Date(at);
  day.setHours(0, 0, 0, 0);
  return day.getTime();
}

/** Days from `from`'s day to `to`'s by the browser's calendar: 1 for the next day, -1 for the one before. */
export function daysFrom(from: Date | number, to: Date | number): number {
  return Math.round((startOfDay(to) - startOfDay(from)) / 86_400_000);
}

const dayKeys = new Map<string, Intl.DateTimeFormat>();

/** `at`'s day as "2026-11-24": on `zone`'s calendar, else (or where the browser doesn't know the zone) the browser's. */
export function dayKey(at: Date | number | string, zone?: string): string {
  const day = new Date(at);
  if (zone) {
    try {
      let format = dayKeys.get(zone);
      if (!format) {
        format = new Intl.DateTimeFormat("en-CA", {
          timeZone: zone,
          year: "numeric",
          month: "2-digit",
          day: "2-digit",
        });
        dayKeys.set(zone, format);
      }
      return format.format(day);
    } catch {
      // A zone the browser doesn't know: the browser's own calendar.
    }
  }
  const two = (n: number) => String(n).padStart(2, "0");
  return `${day.getFullYear()}-${two(day.getMonth() + 1)}-${two(day.getDate())}`;
}

/** "July 17, 2020" (or, without the year, "July 17"), from `YYYY-MM-DD`, wherever the browser is; as given where it isn't a date. */
export function longDate(given: string, { year = true }: { year?: boolean } = {}): string {
  const day = new Date(`${given}T00:00:00Z`);
  if (Number.isNaN(day.getTime())) return given;
  return date(day, year ? { dateStyle: "long", timeZone: "UTC" } : { month: "long", day: "numeric", timeZone: "UTC" });
}

/**
 * When something happened, near now: "today at 9:31 AM", "yesterday at
 * 6:02 PM", "Nov 18", or "Nov 18, 2025" in another year; "not yet" for
 * never.
 */
export function when(time: string | null | undefined, now: Date = new Date()): string {
  if (!time) return t("when.notYet");
  const then = new Date(time);
  if (Number.isNaN(then.getTime())) return t("when.notYet");
  const days = daysFrom(then, now);
  if (days === 0) return t("when.today", { time: timeOfDay(then) });
  if (days === 1) return t("when.yesterday", { time: timeOfDay(then) });
  return then.getFullYear() === now.getFullYear()
    ? date(then, { month: "short", day: "numeric" })
    : date(then, { month: "short", day: "numeric", year: "numeric" });
}

/** How long something has left, as it's rounded to be said: minutes up to 90, then hours. */
function roughly(ms: number): { unit: "underAMinute" } | { unit: "minutes" | "hours"; count: number } {
  if (ms < 60_000) return { unit: "underAMinute" };
  const minutes = Math.round(ms / 60_000);
  return minutes < 90 ? { unit: "minutes", count: minutes } : { unit: "hours", count: Math.round(minutes / 60) };
}

/** About how long a scan has left: "About 4 minutes left"; "Working out the time left…" until it's known. */
export function scanLeft(seconds: number | null | undefined): string {
  if (seconds == null) return t("scanLeft.unknown");
  const left = roughly(seconds * 1000);
  return left.unit === "underAMinute" ? t("scanLeft.underAMinute") : t(`scanLeft.${left.unit}`, { count: left.count });
}

/**
 * About how long something under way has left, on a line that says what:
 * "about 12 min", "about 2 hr", "under a minute"; null until it's known.
 */
export function aboutLeft(ms: number | null | undefined): string | null {
  if (ms == null) return null;
  const left = roughly(ms);
  return left.unit === "underAMinute" ? t("duration.underAMinute") : t(`aboutLeft.${left.unit}`, { n: left.count });
}

/** How long ago a time was, as people say it: "2 hours ago", "3 weeks ago", "yesterday". */
export function ago(at: number, now = Date.now()): string {
  const words = new Intl.RelativeTimeFormat(locale(), { numeric: "auto" });
  const seconds = Math.round((at - now) / 1000);
  const steps: [Intl.RelativeTimeFormatUnit, number][] = [
    ["year", 365 * 86_400],
    ["month", 30 * 86_400],
    ["week", 7 * 86_400],
    ["day", 86_400],
    ["hour", 3600],
    ["minute", 60],
  ];
  for (const [unit, size] of steps)
    if (Math.abs(seconds) >= size) return words.format(Math.round(seconds / size), unit);
  return words.format(0, "minute");
}
