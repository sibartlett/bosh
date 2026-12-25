// A date's or a time's parts, for a controller: a browser steps them for a
// keyboard's keys and a remote's, but does nothing with the keys a
// controller's presses are made into, and never says where its parts are.
import { announce } from "../ui/backOut";
import { locale } from "../i18n";
import { namer } from "../names";
import { commit } from "./menus";
import { across } from "./direction";
import "./dateParts.css";

const DAY = ["year", "month", "day"] as const;
const TIME = ["hour", "minute", "dayPeriod"] as const;
type Kind = (typeof DAY | typeof TIME)[number];

/**
 * The parts drawn, left to right. A browser writes them its own way, not
 * always its language's (an American one in Canada), so each is moved far
 * right in turn (dateParts.css), and how far the field then reaches says
 * where it was. Firefox has nothing to move: there, as its language has them.
 */
function drawnParts(field: HTMLInputElement): Kind[] {
  const kinds: readonly Kind[] = field.type === "date" ? DAY : field.type === "time" ? TIME : [...DAY, ...TIME];
  const still = field.scrollWidth;
  const at = kinds
    .map((kind) => {
      field.dataset.measure = kind;
      return { kind, reach: field.scrollWidth };
    })
    .filter(({ reach }) => reach > still + 500);
  delete field.dataset.measure;
  if (at.length) return at.sort((a, b) => a.reach - b.reach).map(({ kind }) => kind);
  const day = { year: "numeric", month: "2-digit", day: "2-digit" } as const;
  const time = { hour: "2-digit", minute: "2-digit" } as const;
  const shown = field.type === "date" ? day : field.type === "time" ? time : { ...day, ...time };
  return new Intl.DateTimeFormat(undefined, shown)
    .formatToParts()
    .map(({ type }) => type)
    .filter((type): type is Kind => (kinds as readonly string[]).includes(type));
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

/** What a part reads: "June", "15", "PM". Nothing while the field is empty. */
function read(field: HTMLInputElement, kind: Kind, halves: boolean) {
  if (Number.isNaN(field.valueAsNumber)) return "";
  const all = { year: "numeric", month: "long", day: "numeric", hour: "numeric", minute: "2-digit" } as const;
  return new Intl.DateTimeFormat(locale(), { ...all, hour12: halves, timeZone: "UTC" })
    .formatToParts(field.valueAsNumber)
    .find(({ type }) => type === kind)?.value;
}

/** Says it, as a browser does a keyboard's: the page behind a dialog isn't heard. */
function say(field: HTMLInputElement, ...words: (string | undefined)[]) {
  announce(words.filter(Boolean).join(" "), field.closest("dialog") ?? undefined);
}

function nameOf(kind: Kind) {
  try {
    return namer("dateTimeField").of(kind);
  } catch {
    // An older browser has no names for them.
  }
}

/**
 * Starts on the first part. Gives what a direction does until it's over:
 * Left and Right go along the parts, Up and Down step the one they're on.
 * An empty field's first step fills in today, or the time now.
 */
export function stepParts(field: HTMLInputElement) {
  const parts = drawnParts(field);
  const halves = parts.includes("dayPeriod");
  let on = 0;
  // Marks the part the directions are on (dateParts.css), and says its name.
  const go = (to: number) => {
    on = to;
    field.dataset.part = parts[on];
    say(field, nameOf(parts[on]!), read(field, parts[on]!, halves));
  };
  go(0);
  return (key: string) => {
    if (across(key)) {
      const to = Math.min(parts.length - 1, Math.max(0, on + (key === "ArrowRight" ? 1 : -1)));
      if (to !== on) go(to);
      return;
    }
    const value = field.valueAsNumber;
    // Through valueAsNumber: React takes a value set as `value` for its own.
    field.valueAsNumber = Number.isNaN(value)
      ? now(field)
      : stepped(value, parts[on]!, key === "ArrowUp" ? 1 : -1, halves);
    commit(field);
    say(field, read(field, parts[on]!, halves));
  };
}
