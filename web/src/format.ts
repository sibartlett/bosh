// Words for what the server sends as numbers and codes: times, a copy's
// picture, an audio track. In American English until the client has its
// catalogs of words (specs/web.md#languages).
import { languageName } from "./subtitles";

/** "2 hr 10 min", "42 min", "under a minute". */
export function duration(ms: number): string {
  const minutes = Math.round(ms / 60_000);
  if (minutes < 1) return "under a minute";
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours === 0) return `${rest} min`;
  return rest === 0 ? `${hours} hr` : `${hours} hr ${rest} min`;
}

/** What's left from `position` of `total`, as Play's place says it: "42 min left". */
export function timeLeft(position: number, total: number): string {
  return `${duration(Math.max(0, total - position))} left`;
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
  if (count === 1) return "Mono";
  if (count === 2) return "Stereo";
  if (count === 6) return "5.1";
  if (count === 8) return "7.1";
  return `${count} channels`;
}

/** An audio track in a few words: "English 5.1", "English · Commentary". */
export function audioLabel(track: { id: number; language?: string | null; title?: string | null; channels?: number | null }): string {
  const language = track.language ? languageName(track.language) : null;
  const first = [language ?? track.title ?? `Track ${track.id}`, channels(track.channels)].filter(Boolean).join(" ");
  const titled = track.title && language && track.title.toLowerCase() !== language.toLowerCase();
  return titled ? `${first} · ${track.title}` : first;
}

/** A count as it's said: "4,810". */
export function count(n: number): string {
  return n.toLocaleString("en-US");
}

const timeOfDay = new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "2-digit" });
const dayOfYear = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" });
const dayOfAnyYear = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", year: "numeric" });

/**
 * When something happened, near now: "today at 9:31 AM", "yesterday at
 * 6:02 PM", "Nov 18", or "Nov 18, 2025" in another year; "not yet" for
 * never.
 */
export function when(time: string | null | undefined, now: Date = new Date()): string {
  if (!time) return "not yet";
  const then = new Date(time);
  if (Number.isNaN(then.getTime())) return "not yet";
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(now) - day(then)) / 86_400_000);
  if (days === 0) return `today at ${timeOfDay.format(then)}`;
  if (days === 1) return `yesterday at ${timeOfDay.format(then)}`;
  return then.getFullYear() === now.getFullYear() ? dayOfYear.format(then) : dayOfAnyYear.format(then);
}

/** About how long a scan has left: "About 4 minutes left"; "Working out the time left…" until it's known. */
export function scanLeft(seconds: number | null | undefined): string {
  if (seconds == null) return "Working out the time left…";
  if (seconds < 60) return "Less than a minute left";
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return `About ${minutes} ${minutes === 1 ? "minute" : "minutes"} left`;
  const hours = Math.round(minutes / 60);
  return `About ${hours} hours left`;
}
