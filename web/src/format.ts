// Words for what the server sends as numbers and codes: times, a copy's
// picture, an audio track. In the language shown (specs/web.md#languages):
// the words from its catalog, numbers and dates through its `Intl`.
import { locale, t } from "./i18n";
import { languageName } from "./subtitles";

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

/** Channels as they're said: "Stereo", "5.1", "7.1", "Mono". */
export function channels(count?: number | null): string | null {
  if (!count) return null;
  if (count === 1) return t("audio.mono");
  if (count === 2) return t("audio.stereo");
  if (count === 6) return "5.1";
  if (count === 8) return "7.1";
  return t("audio.channels", { count });
}

/** An audio track in a few words: "English 5.1", "English · Commentary". */
export function audioLabel(track: {
  id: number;
  language?: string | null;
  title?: string | null;
  channels?: number | null;
}): string {
  const language = track.language ? languageName(track.language) : null;
  const first = [language ?? track.title ?? t("audio.track", { id: track.id }), channels(track.channels)]
    .filter(Boolean)
    .join(" ");
  const titled = track.title && language && track.title.toLowerCase() !== language.toLowerCase();
  return titled ? `${first} · ${track.title}` : first;
}

/** Names as they're said, the first three and how many more past four: "A, B, C and 2 more". */
export function someNames(names: readonly string[]): string {
  if (names.length <= 4) return andList(names);
  const more = names.length - 3;
  return andList([...names.slice(0, 3), t("list.more", { count: more, n: count(more) })]);
}

/** A list as it's said: "A, B and C". */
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

/** A date or time as the language shown writes it. */
export function date(time: Date | number, options: Intl.DateTimeFormatOptions): string {
  const key = `${locale()} ${JSON.stringify(options)}`;
  let format = dates.get(key);
  if (!format) dates.set(key, (format = new Intl.DateTimeFormat(locale(), options)));
  return format.format(time);
}

const timeOfDay = (then: Date) => date(then, { hour: "numeric", minute: "2-digit" });

/**
 * When something happened, near now: "today at 9:31 AM", "yesterday at
 * 6:02 PM", "Nov 18", or "Nov 18, 2025" in another year; "not yet" for
 * never.
 */
export function when(time: string | null | undefined, now: Date = new Date()): string {
  if (!time) return t("when.notYet");
  const then = new Date(time);
  if (Number.isNaN(then.getTime())) return t("when.notYet");
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(now) - day(then)) / 86_400_000);
  if (days === 0) return t("when.today", { time: timeOfDay(then) });
  if (days === 1) return t("when.yesterday", { time: timeOfDay(then) });
  return then.getFullYear() === now.getFullYear()
    ? date(then, { month: "short", day: "numeric" })
    : date(then, { month: "short", day: "numeric", year: "numeric" });
}

/** About how long a scan has left: "About 4 minutes left"; "Working out the time left…" until it's known. */
export function scanLeft(seconds: number | null | undefined): string {
  if (seconds == null) return t("scanLeft.unknown");
  if (seconds < 60) return t("scanLeft.underAMinute");
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return t("scanLeft.minutes", { count: minutes });
  return t("scanLeft.hours", { count: Math.round(minutes / 60) });
}
