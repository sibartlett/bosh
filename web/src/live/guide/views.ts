// What the guide shows (specs/web.md#live-tv, "Many groups"): a view, its
// sections (Favorites, Recently watched, groups), each section's channels
// as a count, and the windows of rows the server is asked for as they're
// reached. A lineup is never asked for whole (live.md#a-large-lineup).
import { api, call } from "../../api";
import { dayKey, daysFrom, startOfDay } from "../../format";
import { t } from "../../i18n";
import type { components } from "../../schema";

export type Groups = components["schemas"]["Groups"];
export type Group = components["schemas"]["GroupView"];
export type Start = components["schemas"]["Start"];
export type GuideRow = components["schemas"]["GuideRow"];

/** What a channel's link does, in words: `castOn` is the device it plays on, `watchTo` the one Watch goes to. */
export function watchWords(channel: {
  name: string;
  offline: boolean;
  castOn: string | null;
  watchTo: string | null;
}): string {
  const { name, offline, castOn, watchTo } = channel;
  if (castOn) {
    const playing = t("live:cast.playingOnLabel", { name, device: castOn });
    return offline ? `${playing}, ${t("live:guide.offline")}` : playing;
  }
  if (watchTo) {
    const said = { name, device: watchTo };
    return offline ? t("live:cast.watchLabelOnOffline", said) : t("live:cast.watchLabelOn", said);
  }
  return offline ? t("live:guide.watchOffline", { name }) : t("live:guide.watch", { name });
}

/** More groups than this is more than a row of pills holds: Groups, a picker, instead. */
export const PILLS_AT_MOST = 12;
/** A view of more rows than this draws only what's on screen. */
export const DRAW_ALL_UP_TO = 120;
/** Pins a profile keeps, at most. */
export const PINS_AT_MOST = 8;
/** The rows asked for at once. */
export const BLOCK = 50;
/** A typed number goes to its channel when typing stops this long. */
export const JUMP_AFTER_MS = 1300;
/** Days of guide ahead, today first. */
export const DAYS = 7;

/** What the guide shows. */
export type View =
  { kind: "start" } | { kind: "all" } | { kind: "favorites" } | { kind: "recent" } | { kind: "group"; id: string };

/** What a section's channels are asked by. */
export interface Filter {
  group?: string;
  favorites?: boolean;
  recent?: boolean;
  q?: string;
}

/** A section of the guide: its heading, what it's asked by, and how many channels. */
export interface Section {
  key: string;
  kind: "favorites" | "recent" | "group" | "every" | "found";
  title: string;
  region?: string | null;
  filter: Filter;
  /** Its channels; null until the server says (a search). */
  total: number | null;
}

export const startQuery = {
  queryKey: ["live", "start"],
  queryFn: () => call(api.GET("/api/v1/live/start")),
};

/** Whether the lineup has more groups than a row of pills holds. */
export function isMany(groups: Groups): boolean {
  return groups.items.length > PILLS_AT_MOST;
}

/** Where the guide opens: Your channels for many groups, else every channel. */
export function firstView(groups: Groups): View {
  return isMany(groups) ? { kind: "start" } : { kind: "all" };
}

export function sameView(a: View, b: View): boolean {
  return a.kind === b.kind && (a.kind !== "group" || a.id === (b as { id: string }).id);
}

/** The words that name a group's section and pill. */
export interface Names {
  favorites: string;
  recent: string;
  every: string;
  found: string;
  noGroup: string;
}

function groupSection(group: Group, names: Names): Section {
  return {
    key: `g:${group.id}`,
    kind: "group",
    title: group.name || names.noGroup,
    region: group.region,
    filter: { group: group.id },
    total: group.channels,
  };
}

function favorites(groups: Groups, names: Names): Section {
  return {
    key: "favorites",
    kind: "favorites",
    title: names.favorites,
    filter: { favorites: true },
    total: groups.favorites,
  };
}

function recent(groups: Groups, names: Names): Section {
  return { key: "recent", kind: "recent", title: names.recent, filter: { recent: true }, total: groups.recent };
}

/**
 * A view's sections. A search is one section, of what it found. A profile
 * that sees one group has only that group.
 */
export function sectionsOf(
  view: View,
  groups: Groups,
  start: Start | undefined,
  find: string,
  names: Names,
): Section[] {
  const q = find.trim();
  if (q) return [{ key: `q:${q}`, kind: "found", title: names.found, filter: { q }, total: null }];
  const byId = new Map(groups.items.map((g) => [g.id, g]));
  const own: Section[] = [];
  if (groups.favorites > 0) own.push(favorites(groups, names));
  if (groups.recent > 0) own.push(recent(groups, names));
  switch (view.kind) {
    case "favorites":
      return [favorites(groups, names)];
    case "recent":
      return [recent(groups, names)];
    case "group": {
      const group = byId.get(view.id);
      return group ? [groupSection(group, names)] : [];
    }
    case "start": {
      const picked = (start?.groups ?? []).map((id) => byId.get(id)).filter((g): g is Group => !!g);
      return [...own, ...picked.map((g) => groupSection(g, names))];
    }
    case "all":
      if (groups.items.length === 1) return [groupSection(groups.items[0]!, names)];
      if (isMany(groups)) {
        const total = groups.items.reduce((sum, g) => sum + g.channels, 0);
        return [{ key: "every", kind: "every", title: names.every, filter: {}, total }];
      }
      return [...own, ...groups.items.map((g) => groupSection(g, names))];
  }
}

/** The profile's pins, in its order. */
export function pinsOf(start: Start | undefined): string[] {
  return start?.pinned ? start.groups : [];
}

/** A day the guide shows. */
export interface Day {
  /** "2026-12-27". */
  date: string;
  /** The guide's window: from its midnight to 2 AM the next night. */
  from: number;
  to: number;
  /** Whether it was shown as today, which follows the device's time zone: a day chosen keeps its date. */
  asToday: boolean;
  /** What it was before the device's time zone moved its midnight, while it was shown: the guide keeps its place. */
  moved?: Pick<Day, "asToday" | "from">;
}

/** The day `offset` days from today. */
export function dayAt(offset: number): Day {
  const day = new Date();
  // Midnight last: today may have none, where the clocks go forward at it.
  day.setDate(day.getDate() + offset);
  const from = startOfDay(day);
  const end = new Date(from);
  end.setDate(end.getDate() + 1);
  end.setHours(2, 0, 0, 0);
  return { date: dayKey(from), from, to: end.getTime(), asToday: offset === 0 };
}

/** A date's noon: an hour every day has, wherever the device is. */
export function noonOf(date: string): Date {
  return new Date(`${date}T12:00`);
}

/** How many days from today `date` is: below zero once it's past, as today's guide is with midnight gone by. */
export function daysTo(date: string): number {
  return daysFrom(Date.now(), noonOf(date));
}

/** The day `by` days from `date`, as the guide shows it: by the dates, as today may have moved. Today if it's past. */
export function dayOn(date: string, by = 0): Day {
  return dayAt(Math.max(0, daysTo(date) + by));
}

/**
 * `day` where the device is now: itself, unless a change of time zone moved its midnight. Then today is today there,
 * and another day keeps its date.
 */
export function dayHere(day: Day): Day {
  if (startOfDay(noonOf(day.date)) === day.from) return day;
  return { ...(day.asToday ? dayAt(0) : dayOn(day.date)), moved: { asToday: day.asToday, from: day.from } };
}

/** `day` as the guide is come back to: today once it's past, as Earlier day never goes there, else where the device is. */
export function dayOnReturn(day: Day): Day {
  return daysTo(day.date) < 0 ? dayAt(0) : dayHere(day);
}

/** A block of a section's rows, for a day. */
export function blockQuery(filter: Filter, block: number, window: { from: number; to: number }) {
  return {
    queryKey: ["live", "guide", "rows", filter, block, window.from, window.to],
    staleTime: 60_000,
    // Come back to after the day has gone, the guide turns to the new one: the old isn't read again first.
    refetchOnWindowFocus: () => window.to > Date.now(),
    queryFn: () =>
      call(
        api.GET("/api/v1/live/guide", {
          params: {
            query: {
              ...filter,
              cursor: block > 0 ? String(block * BLOCK) : undefined,
              limit: BLOCK,
              from: window.from,
              to: window.to,
            },
          },
        }),
      ),
  };
}

/** Where the channel numbered `number` is in a section, from 0; null when it isn't there. */
export async function placeIn(filter: Filter, number: string): Promise<number | null> {
  const found = await call(api.GET("/api/v1/live/channels/place", { params: { query: { number, ...filter } } }));
  return found.place ?? null;
}

/** The sections laid out: where each starts, in rows and in pixels. */
export interface Layout {
  sections: Section[];
  /** Each section's first row, counting rows (not headings) across sections. */
  rowStart: number[];
  /** Each section's heading's top, in pixels. */
  top: number[];
  rows: number;
  height: number;
  rowH: number;
  headH: number;
  noneH: number;
}

export function layout(sections: Section[], rowH: number, headH: number, noneH: number): Layout {
  const rowStart: number[] = [];
  const top: number[] = [];
  let rows = 0;
  let y = 0;
  for (const s of sections) {
    rowStart.push(rows);
    top.push(y);
    const n = s.total ?? 0;
    rows += n;
    y += headH + (n > 0 ? n * rowH : noneH);
  }
  return { sections, rowStart, top, rows, height: y, rowH, headH, noneH };
}

/** The section a row is in, and its place there. */
export function rowAt(l: Layout, row: number): { section: number; index: number } | null {
  if (row < 0 || row >= l.rows) return null;
  let lo = 0;
  let hi = l.sections.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (l.rowStart[mid]! <= row) lo = mid;
    else hi = mid - 1;
  }
  // Empty sections share a start with the next: the last one with rows there.
  while (lo < l.sections.length - 1 && (l.sections[lo]!.total ?? 0) === 0) lo += 1;
  return { section: lo, index: row - l.rowStart[lo]! };
}

/** A row's top, in pixels. */
export function rowTop(l: Layout, row: number): number {
  const at = rowAt(l, row);
  if (!at) return 0;
  return l.top[at.section]! + l.headH + at.index * l.rowH;
}

/** What's drawn between `y0` and `y1`: headings, rows and "none yet" lines, in order. */
export type Item =
  | { kind: "head"; section: number; top: number }
  | { kind: "none"; section: number; top: number }
  | { kind: "row"; section: number; index: number; row: number; top: number };

export function itemsBetween(l: Layout, y0: number, y1: number): Item[] {
  const out: Item[] = [];
  for (let s = 0; s < l.sections.length; s++) {
    const top = l.top[s]!;
    const n = l.sections[s]!.total ?? 0;
    const bottom = top + l.headH + (n > 0 ? n * l.rowH : l.noneH);
    if (bottom <= y0) continue;
    if (top >= y1) break;
    if (top + l.headH > y0) out.push({ kind: "head", section: s, top });
    if (n === 0) {
      out.push({ kind: "none", section: s, top: top + l.headH });
      continue;
    }
    const first = Math.max(0, Math.floor((y0 - top - l.headH) / l.rowH));
    const last = Math.min(n - 1, Math.floor((y1 - top - l.headH) / l.rowH));
    for (let i = first; i <= last; i++)
      out.push({ kind: "row", section: s, index: i, row: l.rowStart[s]! + i, top: top + l.headH + i * l.rowH });
  }
  return out;
}
