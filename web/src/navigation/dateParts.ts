// A date's or a time's parts, for a controller: a browser steps them for a
// keyboard's keys and a remote's, but does nothing with the keys a
// controller's presses are made into, and never says where its parts are.
import { announce } from "../ui/backOut";
import { locale } from "../i18n";
import { commit } from "./menus";
import { across } from "./direction";
import "./dateParts.css";

const KINDS = ["year", "month", "day", "hour", "minute", "dayPeriod"] as const;
type Kind = (typeof KINDS)[number];
const isKind = (kind: string): kind is Kind => (KINDS as readonly string[]).includes(kind);

/**
 * The parts drawn, left to right. A browser writes them its own way, not
 * always its language's (an American one in Canada), so each is moved far
 * right in turn (dateParts.css), and how far the field then reaches says
 * where it was. Firefox has nothing to move: there, as its language has them.
 */
function drawnParts(field: HTMLInputElement): Kind[] {
  const still = field.scrollWidth;
  const at = KINDS.map((kind) => {
    field.dataset.measure = kind;
    return { kind, reach: field.scrollWidth };
  }).filter(({ reach }) => reach > still + 500);
  delete field.dataset.measure;
  if (at.length) return at.sort((a, b) => a.reach - b.reach).map(({ kind }) => kind);
  const day = { year: "numeric", month: "2-digit", day: "2-digit" } as const;
  const time = { hour: "2-digit", minute: "2-digit" } as const;
  const shown = field.type === "date" ? day : field.type === "time" ? time : { ...day, ...time };
  return new Intl.DateTimeFormat(undefined, shown)
    .formatToParts()
    .map(({ type }) => type)
    .filter(isKind);
}

/** `value` (as `valueAsNumber` has it) with one part a step on, turning round within that part as a browser's do. */
function stepped(value: number, kind: Kind, by: 1 | -1, halves: boolean) {
  const at = new Date(value);
  const turn = (n: number, count: number) => (n + by + count) % count;
  const hour = at.getUTCHours();
  if (kind === "minute") at.setUTCMinutes(turn(at.getUTCMinutes(), 60));
  else if (kind === "dayPeriod") at.setUTCHours((hour + 12) % 24);
  else if (kind === "hour") {
    const count = halves ? 12 : 24;
    at.setUTCHours(hour - (hour % count) + turn(hour % count, count));
  } else {
    let [year, month, day] = [at.getUTCFullYear(), at.getUTCMonth(), at.getUTCDate()];
    const days = () => {
      const last = new Date(0);
      last.setUTCFullYear(year, month + 1, 0);
      return last.getUTCDate();
    };
    if (kind === "year") year = Math.min(9999, Math.max(1, year + by));
    else if (kind === "month") month = turn(month, 12);
    else day = turn(day - 1, days()) + 1;
    // No February 31: the month's last day.
    at.setUTCFullYear(year, month, Math.min(day, days()));
  }
  return at.getTime();
}

/** Now, by the clock here, to the minute. */
function now(field: HTMLInputElement) {
  const at = new Date();
  const minutes = Math.floor(at.getTime() / 60e3) - at.getTimezoneOffset();
  return (field.type === "time" ? minutes % 1440 : minutes) * 60e3;
}

/** Marks the part the directions are on (dateParts.css), and says its name. */
function mark(field: HTMLInputElement, kind: Kind) {
  field.dataset.part = kind;
  try {
    announce(new Intl.DisplayNames(locale(), { type: "dateTimeField" }).of(kind) ?? "");
  } catch {
    // An older browser has no names for them.
  }
}

/** Whether a controller can step it: not a month's or a week's, which nothing here has. */
export const hasParts = (field: HTMLInputElement) => /^(date|time|datetime-local)$/.test(field.type) && !field.readOnly;

/**
 * Starts on the first part. Gives what a direction does until it's over:
 * Left and Right go along the parts, Up and Down step the one they're on.
 * An empty field's first step fills in today, or the time now.
 */
export function stepParts(field: HTMLInputElement) {
  const parts = drawnParts(field);
  let on = 0;
  mark(field, parts[0]!);
  return (key: string) => {
    if (across(key)) {
      const to = Math.min(parts.length - 1, Math.max(0, on + (key === "ArrowRight" ? 1 : -1)));
      if (to !== on) mark(field, parts[(on = to)]!);
      return;
    }
    const value = field.valueAsNumber;
    // Through valueAsNumber: React takes a value set as `value` for its own.
    field.valueAsNumber = Number.isNaN(value)
      ? now(field)
      : stepped(value, parts[on]!, key === "ArrowUp" ? 1 : -1, parts.includes("dayPeriod"));
    commit(field);
  };
}
