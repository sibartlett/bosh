// The guide (DESIGN.md#live-tv, "The guide"; specs/web.md#live-tv): channels
// down, time across, now marked. One panel that scrolls both ways, the
// times and the channels kept in view. A view of more than 120 rows draws
// only the rows on screen and six rows' worth either side, in a scroll of
// the whole list's height, asking the server for each window of 50 as it's
// reached, so 25,000 channels scroll as 25 do. The guide is one stop in
// the tab order: the arrows move by program and channel, through rows not
// drawn yet; Home and End go to a row's ends; Enter opens a program (its
// detail) or a channel (to watch it). A number typed goes to its channel.
// Programs too short for words (under 56px) are drawn apart: two or more
// back to back are one "+3" cell that lists them, one alone a cell with a
// dot; the arrows move by what's drawn. On phones and short windows the
// panel fills the window down to the bottom bar.
import { useQueries, useQueryClient } from "@tanstack/react-query";
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type FocusEvent as ReactFocusEvent,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { count, timeOfDay } from "../../format";
import { MINI_GAP } from "../../player/store";
import { useRemote } from "../../remote/socket";
import { directionOf, Icon, matches, NamesLine, PHONE } from "../../ui";
import { directional, onTv, putThere, showWhole } from "../../shell/tv";
import { drawnScale, shown } from "../../ui/focusable";
import { useChannelCasts, watchGoesTo } from "../cast";
import { ChannelLogo } from "../parts";
import { RegionTag, spokenName, twinRegion } from "../region";
import { ProgramPicture } from "../picture";
import { minutesLeft, programLine, progressAt, timeSpan } from "../player/data";
import { airingKey, markWords, type Recording } from "../recordings/data";
import { RecordDot } from "../recordings/Mark";
import type { ChannelView, ProgramView } from "../watch";
import {
  BLOCK,
  blockQuery,
  DRAW_ALL_UP_TO,
  itemsBetween,
  layout,
  rowAt,
  rowTop,
  watchWords,
  type Day,
  type Filter,
  type GuideRow,
  type Layout,
  type Section,
} from "./views";

/** A phone: up to 680px wide, not a TV. */
const onPhone = () => !onTv() && matches(PHONE);
/** A phone, or a short window (a phone on its side): the guide fills the window. */
const filling = () => !onTv() && matches("(max-width: 680px), (max-height: 500px)");

/** The flag can move away from the line only at the visible edges. */
export function clockCenter(now: number, left: number, right: number, width: number): number | null {
  if (now < left || now > right || right - left < width) return null;
  return Math.max(left + width / 2, Math.min(now, right - width / 2));
}

/** How much of the window's foot a phone's bottom bar covers: it isn't drawn elsewhere. */
const barHeight = () => document.querySelector<HTMLElement>(".tabbar")?.offsetHeight ?? 0;

/** Pixels a minute: 5.2 on a desktop, 5 on a phone (a half hour holds a two-line title), 6 on a TV. */
function pixelsAMinute(): number {
  if (onTv()) return 6;
  if (onPhone()) return 5;
  return 5.2;
}

/** Under this width a program has no room for words: 12 minutes on a phone, 11 on a desktop, 10 on a TV. */
export const SHORT_PX = 56;

/** What a row draws: a program, or a run of short ones back to back (two or more). */
export interface Unit {
  start: number;
  stop: number;
  programs: ProgramView[];
}

/**
 * A row's programs in the window, as drawn: each on its own, except that
 * two or more too short for words, back to back (a gap ends a run), are one.
 */
export function unitsOf(programs: readonly ProgramView[], window: { from: number; to: number }, ppm: number): Unit[] {
  const shown = programs.filter((p) => p.stop > window.from && p.start < window.to);
  const short = (p: ProgramView) =>
    ((Math.min(p.stop, window.to) - Math.max(p.start, window.from)) / MINUTE) * ppm < SHORT_PX;
  const units: Unit[] = [];
  for (let i = 0; i < shown.length;) {
    let j = i;
    while (j < shown.length && short(shown[j]!) && (j === i || shown[j]!.start <= shown[j - 1]!.stop)) j++;
    if (j - i >= 2) {
      const run = shown.slice(i, j);
      units.push({ start: run[0]!.start, stop: Math.max(...run.map((p) => p.stop)), programs: run });
      i = j;
    } else {
      units.push({ start: shown[i]!.start, stop: shown[i]!.stop, programs: [shown[i]!] });
      i++;
    }
  }
  return units;
}

const HEAD_H = 36;
/** A section's heading on phones and short windows (guide.css). */
const HEAD_H_FILLING = 30;
const NONE_H = 44;
/** Rows drawn beyond the screen, either side. */
const OVER_ROWS = 6;
const MINUTE = 60_000;
/** A program shows its work's still where its cell is at least this wide (47 minutes on the desktop), so a half hour keeps its words. */
const STILL_FROM = 240;
/**
 * How far the guide scrolls across before a row's cells near its left edge are
 * marked again. Those from three steps behind to four ahead are marked, so a
 * cell's words are sticky before they're needed, whichever way it's swiped.
 * (With a row up to half a step late, that leaves a step and a half to spare
 * going back: a fling of more than that in one frame can reach a cell not yet
 * marked, whose words scroll with it until the next frame.)
 */
const STICK_STEP = 150;
/**
 * Rows due to be marked again are over this many frames, so no frame has them
 * all, and at once when they're half a step late.
 */
const STICK_FRAMES = 6;

/** The one cell that holds the guide's tab stop, and the time it's at (null: the channel; "star": the channel's star). */
interface Active {
  row: number;
  at: number | null | "star";
}

/** The cell a `data-key` names. */
function cellOf(key: string): Active {
  const [row, which] = key.split(":");
  return { row: Number(row), at: which === "c" ? null : which === "s" ? "star" : Number(which) };
}

/**
 * Scrolls no further than shows the row of `cell`, which has focus, whole: the
 * page where the window's edge, the top bar or a phone's bottom bar cuts it, as
 * the panel can be taller than what's left of a zoomed window, then the rows,
 * where a small player covers the cell from the corner it has gone to.
 */
function showRow(scroll: HTMLElement, cell: HTMLElement) {
  const row = cell.closest<HTMLElement>("[role=row]") ?? cell;
  const held = row.getBoundingClientRect();
  const panel = scroll.getBoundingClientRect();
  // The rows were scrolled on while this one loaded: it isn't in sight, and nor is it brought back.
  if (held.bottom <= panel.top || held.top >= panel.bottom) return;
  const foot = globalThis.innerHeight - barHeight();
  showWhole(row, foot);
  if (!document.body.classList.contains("has-mini")) return;
  for (const player of document.querySelectorAll(".player.mini:not([hidden])")) {
    const over = player.getBoundingClientRect();
    const at = cell.getBoundingClientRect();
    const edges = scroll.getBoundingClientRect();
    const { top, bottom } = row.getBoundingClientRect();
    const times = scroll.querySelector(".lv-times")?.getBoundingClientRect().bottom ?? edges.top;
    if (
      Math.max(at.left, edges.left) >= over.right ||
      Math.min(at.right, edges.right) <= over.left ||
      at.top >= over.bottom ||
      at.bottom <= over.top
    )
      continue;
    // Under it where it's at the window's top, else above it.
    const under = over.top + over.bottom < globalThis.innerHeight;
    const by = under ? top - over.bottom - MINI_GAP : bottom - over.top + MINI_GAP;
    const scale = drawnScale(scroll);
    const was = scroll.scrollTop;
    // The rows go no further than keeps this one between the times and their foot.
    scroll.scrollTop +=
      (under ? Math.max(by, Math.min(0, bottom - edges.bottom)) : Math.min(by, Math.max(0, top - times))) / scale;
    // The page goes the rest of the way, as far as the row stays in the window.
    const rest = by - (scroll.scrollTop - was) * scale;
    if (Math.abs(rest) < 1) continue;
    globalThis.scrollBy?.({ top: rest, behavior: "instant" });
    showWhole(row, foot);
  }
}

export interface GuideHandle {
  /** Goes to a row: scrolled into view, focused, at now (or the channel). */
  goTo: (row: number) => void;
}

export function Guide(props: {
  sections: Section[];
  /** A run of short programs chosen: they're listed. */
  onRun: (channel: ChannelView, programs: ProgramView[]) => void;
  /** How many channels there are and how far the guide reaches: after the last row on phones. */
  foot: string;
  window: Day;
  /** The time, by the page's clock. */
  now: number;
  /** Whether the window holds now: today's, and until 2 AM the day before's. */
  hasNow: boolean;
  /** How far down the guide has scrolled, for a view returned to. */
  onProgram: (channel: ChannelView, program: ProgramView) => void;
  onStar: (channel: ChannelView, on: boolean) => void;
  stars: ReadonlyMap<string, boolean>;
  /** Set to go to a row once laid out. */
  goTo: { row: number; n: number } | null;
  /** A heading's empty line, per section kind. */
  noneLine: (section: Section) => string;
  label: string;
  admin: boolean;
  /** The profile's recordings, by airing: the recording mark. */
  marks: ReadonlyMap<string, Recording>;
  /** Something is open over the guide, such as a program's details. */
  covered: boolean;
}) {
  const { t } = useTranslation("live");
  const navigate = useNavigate();
  const client = useQueryClient();
  // Callbacks the rows keep from render to render, so a row redraws only when it changes.
  const latest = useRef(props);
  latest.current = props;
  const onStar = useCallback((channel: ChannelView, on: boolean) => latest.current.onStar(channel, on), []);
  const onProgram = useCallback(
    (channel: ChannelView, program: ProgramView) => latest.current.onProgram(channel, program),
    [],
  );
  const onRun = useCallback(
    (channel: ChannelView, programs: ProgramView[]) => latest.current.onRun(channel, programs),
    [],
  );
  const watch = useCallback(
    (channel: ChannelView) =>
      navigate(`/live/watch/${channel.id}`, {
        state: { name: channel.name, number: channel.number, logo: channel.logo, group: channel.group },
      }),
    [navigate],
  );
  // The channels playing on a device for this profile, and where Watch goes.
  const casting = useChannelCasts();
  const watchTo = watchGoesTo(useRemote())?.name ?? null;
  /** The last cell focus was in, by its place in its section: a row's number changes with the sections above it. */
  const held = useRef<(Active & { section: string; index: number }) | null>(null);
  const laid = useRef<Layout | null>(null);
  const heldAt = (cell: Active) => {
    const place = laid.current && rowAt(laid.current, cell.row);
    return place && { ...cell, section: laid.current!.sections[place.section]!.key, index: place.index };
  };
  const onFocusKey = useCallback((key: string) => {
    // Focus put somewhere else while a move waited for its row: that's where it is now.
    if (!moving.current) waiting.current = null;
    const { row, at } = cellOf(key);
    held.current = heldAt({ row, at });
    // The guide's own move keeps the time it chose, not the cell's start.
    if (moving.current) return;
    setActive((previous) => (previous?.row === row && previous.at === at ? previous : { row, at }));
  }, []);
  const scroller = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const rowsBox = useRef<HTMLDivElement>(null);
  const focusedKey = () => {
    const cell = document.activeElement;
    return cell instanceof HTMLElement && rowsBox.current?.contains(cell) ? cell.dataset.key : undefined;
  };
  const [ppm, setPpm] = useState(pixelsAMinute);
  const [phone, setPhone] = useState(onPhone);
  const [rowH, setRowH] = useState(64);
  const [headH, setHeadH] = useState(() => (filling() ? HEAD_H_FILLING : HEAD_H));
  const [view, setView] = useState({ top: 0, height: 600 });
  const [timesH, setTimesH] = useState(40);
  const { now } = props;

  // Measured: the row's height as the page's CSS has it (phones, TVs), and a section heading's width.
  useLayoutEffect(() => {
    const element = panel.current;
    const scroll = scroller.current;
    if (!element || !scroll) return;
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => soon());
    // The small players up (a film's and a remote can both be), each watched for its size. Looked for
    // again at each measure: one that goes reports a size of nothing as it does, and one replacing it
    // is found then.
    let watched: Element[] = [];
    const smallPlayers = () => {
      const players = document.body.classList.contains("has-mini")
        ? [...document.querySelectorAll(".player.mini")]
        : [];
      for (const old of watched) if (!players.includes(old)) observer?.unobserve(old);
      for (const player of players) if (!watched.includes(player)) observer?.observe(player);
      watched = players;
      return players;
    };
    const measure = () => {
      const players = smallPlayers();
      // Phones and short windows: the panel takes the rest of the window, down to the bottom bar, so the
      // page itself doesn't scroll and the controls above stay put.
      if (onTv()) {
        // TV zoom scales layout pixels. Keep the grid inside the visible screen
        // so moving its internal scroll position also reveals the focused row.
        const bounds = scroll.getBoundingClientRect();
        const scale = scroll.offsetWidth ? bounds.width / scroll.offsetWidth : 1;
        const available = globalThis.innerHeight - bounds.top - globalThis.scrollY;
        scroll.style.height = `${Math.max(240, Math.floor(available / scale) - 8)}px`;
        element.style.removeProperty("--mini-room");
      } else if (filling()) {
        const bar = barHeight();
        const top = scroll.getBoundingClientRect().top + globalThis.scrollY;
        const room = globalThis.innerHeight - top - bar;
        const height = Math.max(200, room);
        scroll.style.height = `${height}px`;
        // Taller than its room, it goes behind the bottom bar: the page scrolls on until it's clear.
        element.style.setProperty("--bar-room", `${height > room ? bar : 0}px`);
        // The small players sit over the panel's foot: the rows scroll clear of the highest.
        const bottom = top - globalThis.scrollY + height;
        const highest = Math.min(Infinity, ...players.map((p) => p.getBoundingClientRect().top));
        element.style.setProperty("--mini-room", `${Number.isFinite(highest) ? Math.max(0, bottom - highest) : 0}px`);
      } else {
        scroll.style.height = "";
        element.style.removeProperty("--mini-room");
      }
      const h = parseFloat(getComputedStyle(element).getPropertyValue("--rowh"));
      if (h > 0) setRowH(h);
      setHeadH(filling() ? HEAD_H_FILLING : HEAD_H);
      setPpm(pixelsAMinute());
      setPhone(onPhone());
      element.style.setProperty("--scw", `${scroll.clientWidth}px`);
      const top = scroll.scrollTop;
      const height = scroll.clientHeight || 600;
      setView((v) => (v.top === top && v.height === height ? v : { top, height }));
      const times = element.querySelector<HTMLElement>(".lv-times");
      if (times?.offsetHeight) setTimesH(times.offsetHeight);
    };
    // Measured again on the next frame, once however many asked: setting the panel's height inside an
    // observer's callback would resize what it watches in the same frame.
    let frame = 0;
    function soon() {
      if (!frame)
        frame = requestAnimationFrame(() => {
          frame = 0;
          measure();
        });
    }
    measure();
    globalThis.addEventListener("resize", soon);
    observer?.observe(scroll);
    observer?.observe(element);
    // What's above the panel growing or shrinking (a notice, the first look) moves it: the page's height changes.
    const page = scroll.closest("main");
    if (page) observer?.observe(page);
    // The page holding the guide (guide.css): a class, as a :has() would be worked out again on each scroll.
    page?.classList.add("has-lv-guide");
    // A small player said to come is loaded on demand: looked for every 200ms, for 10 seconds at most,
    // until it's drawn.
    let looking = 0;
    const lookFor = (tries: number) => {
      looking = 0;
      if (smallPlayers().length) return soon();
      if (tries > 0 && document.body.classList.contains("has-mini"))
        looking = globalThis.setTimeout(() => lookFor(tries - 1), 200);
    };
    let hadMini = document.body.classList.contains("has-mini");
    if (hadMini) lookFor(50);
    const mini =
      typeof MutationObserver === "undefined"
        ? null
        : new MutationObserver(() => {
            const has = document.body.classList.contains("has-mini");
            if (has === hadMini) return;
            hadMini = has;
            clearTimeout(looking);
            soon();
            if (has) lookFor(50);
          });
    mini?.observe(document.body, { attributes: true, attributeFilter: ["class"] });
    return () => {
      page?.classList.remove("has-lv-guide");
      if (frame) cancelAnimationFrame(frame);
      clearTimeout(looking);
      observer?.disconnect();
      mini?.disconnect();
      globalThis.removeEventListener("resize", soon);
    };
  }, []);

  // ---- The rows: laid out from the sections' counts, corrected by what the server says ----
  const [totals, setTotals] = useState<ReadonlyMap<string, number>>(new Map());
  const sections = useMemo(
    () => props.sections.map((s) => (totals.has(s.key) ? { ...s, total: totals.get(s.key)! } : s)),
    [props.sections, totals],
  );
  const l = useMemo(() => layout(sections, rowH, headH, NONE_H), [sections, rowH, headH]);
  laid.current = l;
  const drawAll = l.rows <= DRAW_ALL_UP_TO;
  const y0 = drawAll ? 0 : Math.max(0, view.top - timesH - OVER_ROWS * rowH);
  const y1 = drawAll ? l.height : view.top - timesH + view.height + OVER_ROWS * rowH;
  const items = useMemo(() => itemsBetween(l, y0, y1), [l, y0, y1]);

  // The blocks of 50 rows the items need, and a search's first, for its count.
  const blocks = useMemo(() => {
    const out = new Map<string, { section: Section; block: number }>();
    for (const item of items) {
      if (item.kind !== "row") continue;
      const section = sections[item.section]!;
      const block = Math.floor(item.index / BLOCK);
      out.set(`${section.key}:${block}`, { section, block });
    }
    for (const section of sections) if (section.total === null) out.set(`${section.key}:0`, { section, block: 0 });
    return [...out.entries()];
  }, [items, sections]);
  const results = useQueries({
    queries: blocks.map(([, { section, block }]) => blockQuery(section.filter, block, props.window)),
  });
  const pages = new Map<string, GuideRow[]>();
  blocks.forEach(([key], i) => {
    const data = results[i]?.data;
    if (data) pages.set(key, data.rows);
  });
  // What the server counts wins over the groups' counts: a favorite starred since, a search.
  useEffect(() => {
    let changed = false;
    const next = new Map(totals);
    blocks.forEach(([, { section, block }], i) => {
      const data = results[i]?.data;
      if (!data || block !== 0 || next.get(section.key) === data.total) return;
      if (section.total === data.total && !next.has(section.key)) return;
      next.set(section.key, data.total);
      changed = true;
    });
    if (changed) setTotals(next);
  });
  useEffect(() => setTotals(new Map()), [props.sections]);
  const failed = results.find((r) => r.error)?.error ?? null;

  const rowOf = (section: Section, index: number): GuideRow | null =>
    pages.get(`${section.key}:${Math.floor(index / BLOCK)}`)?.[index % BLOCK] ?? null;
  const rowData = (row: number): GuideRow | null => {
    const at = rowAt(l, row);
    return at ? rowOf(sections[at.section]!, at.index) : null;
  };

  // ---- Scrolling: the window drawn follows ----
  // A program begun before the left edge keeps its words in view by itself
  // (guide.css: they're sticky), so scrolling lays nothing out. Only cells
  // near the left edge are marked to stick (data-edge, an attribute React
  // leaves alone): each sticky title is a layer, and a thousand of them slow
  // every frame. A row marks its own cells as it's drawn, and again each
  // STICK_STEP scrolled across, not each frame.
  const markedAt = useRef(new WeakMap<Element, number>());
  /** How far across the guide was when last looked at: asking again would lay out what was just drawn. */
  const across = useRef(0);
  const markRow = useCallback((row: Element) => {
    const at = across.current;
    markedAt.current.set(row, at);
    for (const cell of row.querySelectorAll<HTMLElement>(".lv-cell")) {
      // A short cell has no words to hold, and may have had them before the scale changed.
      const x = Number(cell.dataset.x);
      const edge =
        !cell.classList.contains("is-short") &&
        x < at + 4 * STICK_STEP &&
        x + Number(cell.dataset.w) > at - 3 * STICK_STEP;
      if (cell.hasAttribute("data-edge") !== edge) cell.toggleAttribute("data-edge", edge);
    }
  }, []);
  // An episode's name written right to left (NamesLine) begins at its right. In a program begun before the left edge
  // it's cut to the part that's seen, or its beginning would be what goes: as a row is drawn and once scrolling rests.
  const cutNames = useCallback((within: Element) => {
    for (const line of within.querySelectorAll<HTMLElement>(".lv-cell small > span")) {
      const { x, w } = line.closest<HTMLElement>(".lv-cell")!.dataset;
      const gone = across.current - Number(x);
      const seen = Number(w) - gone;
      line.style.setProperty("--seen", gone > 0 && seen > 0 ? `${seen}px` : "");
    }
  }, []);
  const rowDrawn = useCallback(
    (row: Element) => {
      markRow(row);
      cutNames(row);
    },
    [markRow, cutNames],
  );
  /** Marks the rows that are due. */
  const markRows = () => {
    const rows = rowsBox.current?.children;
    if (!scroller.current || !rows) return;
    across.current = scroller.current.scrollLeft;
    let share = Math.ceil(rows.length / STICK_FRAMES);
    for (const row of rows) {
      const moved = Math.abs(across.current - (markedAt.current.get(row) ?? across.current));
      if (moved >= 1.5 * STICK_STEP || (moved >= STICK_STEP && share-- > 0)) markRow(row);
    }
  };
  useEffect(() => {
    const scroll = scroller.current;
    if (!scroll) return;
    let frame = 0;
    let rest: ReturnType<typeof setTimeout> | undefined;
    let left = scroll.scrollLeft;
    const scrolled = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        setView((v) =>
          v.top === scroll.scrollTop && v.height === scroll.clientHeight
            ? v
            : { top: scroll.scrollTop, height: scroll.clientHeight || v.height },
        );
        if (scroll.scrollLeft !== left) {
          left = scroll.scrollLeft;
          placeClock();
          markRows();
          clearTimeout(rest);
          rest = setTimeout(() => rowsBox.current && cutNames(rowsBox.current), 150);
        }
      });
    };
    scroll.addEventListener("scroll", scrolled, { passive: true });
    return () => {
      scroll.removeEventListener("scroll", scrolled);
      cancelAnimationFrame(frame);
      clearTimeout(rest);
    };
  }, []);

  // Today opens at the half hour at least 30 minutes before now, so what's
  // on keeps its title (on a phone the half hour at or before now, so what's
  // on starts at the left with its title); another day at 6 PM.
  const width = ((props.window.to - props.window.from) / MINUTE) * ppm;
  const xOf = (ms: number) => ((ms - props.window.from) / MINUTE) * ppm;
  const openingLeft = () => {
    if (props.hasNow) {
      const half = Math.floor((now - (phone ? 0 : 30 * MINUTE)) / (30 * MINUTE)) * 30 * MINUTE;
      return Math.max(0, xOf(half));
    }
    const six = new Date(props.window.from);
    six.setHours(18, 0, 0, 0);
    return xOf(six.getTime());
  };
  const placed = useRef(props.window.from);
  useLayoutEffect(() => {
    const { moved } = props.window;
    const another = placed.current !== props.window.from;
    placed.current = props.window.from;
    const scroll = scroller.current;
    if (!scroll) return;
    if (another && moved) return keepHour(scroll, moved);
    scroll.scrollLeft = openingLeft();
    // Another day, as when come back to overnight: a program focus was on gives way to what's on now in its row.
    if (another) refocus(() => (props.hasNow ? now : leftTime()));
  }, [props.window.from, ppm]);
  /**
   * The device's time zone moved this day's midnight: today stays at the same time, with what was on, and another day,
   * or today where it hasn't got that time, at the same hour of the day. Focus goes with it.
   */
  const keepHour = (scroll: HTMLElement, was: NonNullable<Day["moved"]>) => {
    const { from, to } = props.window;
    const left = was.from + (scroll.scrollLeft / ppm) * MINUTE;
    // Today opens up to an hour before now: a midnight between the two is where it starts.
    const same = was.asToday && left > from - 60 * MINUTE && left < to;
    const by = same ? 0 : from - was.from;
    const edge = Math.max(left + by, from);
    scroll.scrollLeft = xOf(edge);
    // A program out of view behind the left edge gives way to the one at it.
    refocus((at) => (same && at >= from ? at : Math.max(at + by, edge)));
  };
  /** Focus on a program, or to go back to one, goes to the time `to` gives in its row as the day drawn changes. */
  const refocus = (to: (at: number) => number) => {
    const last = held.current;
    if (!last) return;
    const was = active?.row === last.row ? active.at : last.at;
    held.current = { ...last, at: typeof was === "number" ? to(was) : was };
    const focus = document.activeElement ?? document.body;
    if (props.covered || (focus !== document.body && !rowsBox.current?.contains(focus))) return;
    // The day's rows load again: focus waits for its own, which stays where it is on the screen.
    waiting.current = { row: last.row, from: focus, back: true };
    setActive({ row: last.row, at: held.current.at });
  };
  // The rows marked themselves as they were drawn; the opening place above
  // may be further across than that.
  useLayoutEffect(() => {
    markRows();
    if (rowsBox.current) cutNames(rowsBox.current);
  }, [ppm, props.window.from]);

  // ---- The tab stop, and moving it ----
  const [active, setActive] = useState<Active | null>(null);
  // A move under way, as its row may still be loading: where to, what had focus as it began, and
  // whether it only takes focus back to where it was.
  const waiting = useRef<{ row: number; from: Element; back: boolean } | null>(null);
  const moving = useRef(false);
  useEffect(() => {
    if (!waiting.current && !focusedKey()) setActive(null);
  }, [props.sections, props.window.from]);
  // A list that grows or shrinks above the cell focus is in changes its row's number.
  useEffect(() => {
    const key = focusedKey();
    if (!key || waiting.current) return;
    const here = cellOf(key);
    held.current = heldAt(here);
    setActive((was) => (was?.row === here.row ? was : here));
  }, [l, props.window.from]);
  /** The time at the left of what's in view. */
  const leftTime = () => props.window.from + ((scroller.current?.scrollLeft ?? 0) / ppm) * MINUTE;
  const at = props.hasNow ? now : leftTime();
  /** What's drawn in a row: its programs, short ones run together. */
  const unitsIn = (programs: readonly ProgramView[]) => unitsOf(programs, props.window, ppm);
  /** What's drawn of `row` at `time`: the one on then, else the next, else the last. */
  const programAt = (programs: readonly ProgramView[], time: number): Unit | null => {
    const shown = unitsIn(programs);
    return (
      shown.find((p) => p.start <= time && time < p.stop) ?? shown.find((p) => p.start > time) ?? shown.at(-1) ?? null
    );
  };
  /** The key of what holds the stop in a row, as drawn. */
  const keyIn = (row: number, time: Active["at"]): string | null => {
    const data = rowData(row);
    if (!data) return null;
    // A phone draws no stars: a window made that narrow is on the channel.
    if (time === null || (time === "star" && phone)) return `${row}:c`;
    if (time === "star") return `${row}:s`;
    const unit = programAt(data.programs, time);
    return unit ? `${row}:${unit.start}` : `${row}:c`;
  };
  const drawnRows = items.filter((i): i is Extract<typeof i, { kind: "row" }> => i.kind === "row");
  // Below the row of times, which covers the rows scrolled past: those whole first, then those cut off.
  const inView = { top: view.top, foot: view.top + view.height - timesH };
  const visibleRows = drawnRows.filter((i) => i.top + rowH > inView.top && i.top < inView.foot);
  const whole = visibleRows.filter((i) => i.top >= inView.top && i.top + rowH <= inView.foot);
  let stop: string | null = active ? keyIn(active.row, active.at) : null;
  if (!stop || !drawnRows.some((i) => i.row === active?.row)) {
    stop = null;
    for (const item of visibleRows.length ? [...whole, ...visibleRows] : drawnRows) {
      stop = keyIn(item.row, at);
      if (stop) break;
    }
  }

  // On a TV, what a remote's focus is on, or goes to from outside the guide: always something, as the line
  // keeps its room, but for a move to a row still loading.
  const loading = active !== null && !rowData(active.row) && drawnRows.some((i) => i.row === active.row);
  const stopCell = stop !== null && !loading && onTv() ? cellOf(stop) : null;
  const stopRow = stopCell && rowData(stopCell.row);
  const stopProgram = stopRow && unitsIn(stopRow.programs).find((p) => p.start === stopCell.at);
  const stopUnder = stopCell && sections[drawnRows.find((i) => i.row === stopCell.row)?.section ?? -1]?.region;
  /** Scrolls row `row` into view (with `time`'s cell where there's one). */
  const reveal = (row: number, time: Active["at"], center = false) => {
    const scroll = scroller.current;
    if (!scroll) return;
    const top = rowTop(l, row);
    const area = scroll.clientHeight - timesH;
    // The small player sits over the guide's foot: what's focused scrolls clear of it,
    // before focus lands and moves it to another corner. showRow does what's left.
    const mini = document.body.classList.contains("has-mini") ? Math.min(240, area / 3) : 0;
    if (center) scroll.scrollTop = Math.max(0, top - area / 2 + rowH / 2);
    else if (top < scroll.scrollTop) scroll.scrollTop = top;
    else if (top + rowH > scroll.scrollTop + area - mini) scroll.scrollTop = top + rowH - area + mini;
    if (typeof time === "number") {
      const data = rowData(row);
      const program = data ? programAt(data.programs, time) : null;
      if (program) {
        const chw = panel.current ? parseFloat(getComputedStyle(panel.current).getPropertyValue("--chw")) || 220 : 220;
        const x = xOf(Math.max(program.start, props.window.from));
        const w = xOf(Math.min(program.stop, props.window.to)) - x;
        const visible = scroll.clientWidth - chw;
        if (x < scroll.scrollLeft) scroll.scrollLeft = x;
        else if (x + Math.min(w, visible) > scroll.scrollLeft + visible)
          scroll.scrollLeft = x + Math.min(w, visible) - visible;
      }
    } else scroll.scrollLeft = scroll.scrollLeft;
    setView({ top: scroll.scrollTop, height: scroll.clientHeight || view.height });
    markRows();
  };
  const moveTo = (next: Active, center = false, back = false) => {
    waiting.current = { row: next.row, from: document.activeElement ?? document.body, back };
    setActive(next);
    reveal(next.row, next.at, center);
  };
  // The cell focus was in went, behind what's open over the guide or as the
  // list changed (its star taken away), and focus is nowhere: it goes back to
  // that place, or the last row left of its section.
  const wasCovered = useRef(props.covered);
  useLayoutEffect(() => {
    const uncovered = wasCovered.current;
    wasCovered.current = props.covered;
    const last = held.current;
    const move = waiting.current;
    const now = document.activeElement ?? document.body;
    if (move && putThere(now)) move.from = now;
    if (props.covered || !last || !l.rows || (now !== document.body && !(move?.back && now === move.from))) return;
    // On its way somewhere else, that's still there.
    if (move && !move.back && active && active.row < l.rows) return;
    const s = sections.findIndex((section) => section.key === last.section);
    const total = sections[s]?.total ?? 0;
    const row = total ? l.rowStart[s]! + Math.min(last.index, total - 1) : Math.min(last.row, l.rows - 1);
    if (move && active?.row === row) return;
    // Scrolled out of the rows drawn: going back would undo the scroll.
    if (!move && !uncovered && last.index < total && !drawnRows.some((i) => i.row === row)) held.current = null;
    else moveTo({ row, at: active?.row === last.row ? active.at : last.at }, false, true);
  });
  useLayoutEffect(() => {
    if (!waiting.current || !stop || active?.row !== waiting.current.row) return;
    // Focus went elsewhere while the row loaded: it stays there.
    const now = document.activeElement;
    if (now && now !== document.body && now !== waiting.current.from && !panel.current?.contains(now)) {
      waiting.current = null;
      return;
    }
    const element = rowsBox.current?.querySelector<HTMLElement>(`[data-key="${stop}"]`);
    if (element && stop === keyIn(active.row, active.at)) {
      moving.current = true;
      element.focus({ preventScroll: true });
      moving.current = false;
      // It can't have it (no longer drawn): asking again each time it's drawn would never end.
      const has = document.activeElement === element;
      if (!has) held.current = null;
      if (onTv()) panel.current?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
      // Focus only going back stays where it is on the screen.
      if (has && !waiting.current.back && scroller.current) showRow(scroller.current, element);
      waiting.current = null;
    }
  });
  // Focus left the rows for somewhere else on the page, not for what opens over them: no place to go back to.
  const onBlur = (event: ReactFocusEvent<HTMLDivElement>) => {
    // The window lost focus, not the cell.
    if (props.covered || document.activeElement === event.target) return;
    if (!event.currentTarget.contains(event.relatedTarget)) held.current = null;
  };
  // Asked to go to a row (a number typed, Now).
  useEffect(() => {
    if (!props.goTo) return;
    moveTo(
      { row: Math.max(0, Math.min(l.rows - 1, props.goTo.row)), at: props.hasNow ? Date.now() : leftTime() },
      true,
    );
  }, [props.goTo?.n]);

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const target = (event.target as HTMLElement).closest<HTMLElement>("[data-key]");
    if (!target || event.altKey || event.ctrlKey || event.metaKey) return;
    const [rowText, which] = (target.dataset.key ?? "").split(":");
    const row = Number(rowText);
    // Let desktop directional navigation take Up to the toolbar. Tab entry
    // keeps the guide's normal key handling. TV handles exits on capture.
    if (row === 0 && event.key === "ArrowUp" && directional() && !event.shiftKey) return;
    const data = rowData(row);
    const programs = unitsIn(data?.programs ?? []);
    // A phone draws no stars.
    const starred = () => {
      const star = target.closest("[role=row]")?.querySelector(".lv-star");
      return !!star && shown(star);
    };
    const here = programs.findIndex((p) => String(p.start) === which);
    const current = here >= 0 ? programs[here]! : null;
    // Keep the chosen instant across channels with different program lengths.
    const mid = current
      ? typeof active?.at === "number" && active.at > current.start && active.at < current.stop
        ? active.at
        : current.start <= now && now < current.stop
          ? now
          : current.start
      : null;
    const page = Math.max(1, Math.floor((view.height - timesH) / rowH) - 1);
    let next: Active | null = null;
    switch (event.key) {
      case "ArrowRight":
        if (which === "c" && starred()) next = { row, at: "star" };
        else if (here < 0)
          next = programs.length ? { row, at: (programAt(data?.programs ?? [], at) ?? programs[0]!).start } : null;
        else if (here < programs.length - 1) next = { row, at: programs[here + 1]!.start };
        break;
      case "ArrowLeft":
        if (here > 0) next = { row, at: programs[here - 1]!.start };
        else if (here === 0 && starred()) next = { row, at: "star" };
        else if (which !== "c") next = { row, at: null };
        break;
      case "ArrowDown":
      case "ArrowUp":
      case "PageDown":
      case "PageUp": {
        const by =
          event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : event.key === "PageDown" ? page : -page;
        const to = Math.max(0, Math.min(l.rows - 1, row + by));
        if (to !== row) next = { row: to, at: which === "s" ? "star" : mid };
        break;
      }
      case "Home":
        next = { row, at: null };
        break;
      case "End":
        if (programs.length) next = { row, at: programs.at(-1)!.start };
        break;
      default:
        return;
    }
    event.preventDefault();
    if (next) moveTo(next);
  };

  // ---- Drawn ----
  const ticks: { x: number; label: string }[] = [];
  const nowX = props.hasNow ? xOf(now) : null;
  for (let ms = props.window.from; ms < props.window.to; ms += 30 * MINUTE)
    ticks.push({ x: xOf(ms), label: timeOfDay(ms) });

  // Keep the clock on the visible side of the sticky channel column.
  // The line still marks the exact time. Don't pin a clock for an offscreen time.
  const ticksBox = useRef<HTMLDivElement>(null);
  function placeClock() {
    const box = ticksBox.current;
    const scroll = scroller.current;
    if (!box || !scroll) return;
    const flag = box.querySelector<HTMLElement>(".lv-now-flag");
    if (flag) {
      const now = Number(flag.dataset.x);
      const left = scroll.scrollLeft;
      const right = left + scroll.clientWidth - box.offsetLeft;
      const center = clockCenter(now, left, right, flag.offsetWidth);
      flag.style.visibility = center === null ? "hidden" : "";
      if (center !== null) flag.style.left = center + "px";
    }
    // Measure in layout pixels, including on a zoomed TV.
    const middle = flag?.offsetLeft ?? 0;
    const radius = (flag?.offsetWidth ?? 0) / 2 + 6;
    for (const tick of box.querySelectorAll<HTMLElement>(".lv-tick")) {
      const covered =
        !!flag &&
        !flag.style.visibility &&
        tick.offsetLeft < middle + radius &&
        tick.offsetLeft + tick.offsetWidth > middle - radius;
      tick.classList.toggle("is-covered", covered);
    }
  }
  // Again as the time, the scale or the day changes, not each time rows are drawn: it measures.
  useLayoutEffect(placeClock, [now, ppm, props.window.from, props.window.to, props.hasNow]);
  useLayoutEffect(() => {
    const scroll = scroller.current;
    if (!scroll || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(placeClock);
    observer.observe(scroll);
    const flag = ticksBox.current?.querySelector(".lv-now-flag");
    if (flag) observer.observe(flag);
    return () => observer.disconnect();
  }, [props.hasNow]);

  return (
    <>
      {failed && (
        <p role="alert" className="lv-notice trouble">
          <Icon name="alert" className="lv-icon" />
          <span>{failed.message}</span>
          <button
            type="button"
            className="lv-btn secondary small"
            onClick={() => void client.refetchQueries({ queryKey: ["live", "guide", "rows"] })}
          >
            {t("guide.tryAgain")}
          </button>
        </p>
      )}
      <div
        ref={panel}
        className="lv-guide"
        data-lv-guide=""
        style={{ "--w": `${width}px`, "--ppm": `${ppm}px` } as CSSProperties}
      >
        {onTv() && (
          <div className="lv-focused">
            {stopProgram ? (
              <>
                <bdi dir="ltr">
                  <NamesLine
                    text={stopProgram.programs.map((p) => p.title).join(" · ")}
                    names={stopProgram.programs.map((p) => p.title)}
                    wraps
                  />
                </bdi>{" "}
                <span>
                  {timeOfDay(stopProgram.start)} – {timeOfDay(stopProgram.stop)}
                </span>
              </>
            ) : (
              stopRow && (
                <>
                  <bdi>
                    <RegionTag region={twinRegion(stopRow.channel, stopUnder)} className="lv-region" />
                    {stopRow.channel.name}
                  </bdi>{" "}
                  <span>{stopRow.channel.number}</span>
                </>
              )
            )}
          </div>
        )}
        <div ref={scroller} className="lv-guide-scroll" tabIndex={-1} onKeyDown={onKeyDown}>
          <div className="lv-times" aria-hidden="true">
            <span className="lv-corner">{props.label}</span>
            <div ref={ticksBox} className="lv-ticks" style={{ width }}>
              {ticks.map((tick) => (
                <span key={tick.x} className="lv-tick" style={{ left: tick.x }}>
                  <span>{tick.label}</span>
                </span>
              ))}
              {nowX !== null && nowX >= 0 && nowX <= width && (
                <span className="lv-now-flag" data-x={nowX}>
                  {timeOfDay(now)}
                </span>
              )}
            </div>
          </div>
          <div
            ref={rowsBox}
            className={nowX === null ? "lv-rows" : "lv-rows has-now"}
            role="grid"
            aria-label={props.label}
            aria-rowcount={l.rows}
            style={{ height: l.height, "--now": nowX === null ? undefined : `${nowX}px` } as CSSProperties}
            onBlur={onBlur}
          >
            {items.map((item) => {
              const section = sections[item.section]!;
              if (item.kind === "head") {
                // One written right to left is cut at its own end: run past the edge, it would lose its beginning.
                const cut = directionOf(section.title) === "rtl" ? "min-w-0" : undefined;
                return (
                  <div key={`h:${section.key}`} className="lv-item" role="none" style={{ top: item.top }}>
                    <div className="lv-sect-head" role="row">
                      <div role="rowheader" className={cut}>
                        <h2 className={cut}>
                          {section.kind === "favorites" && <Icon name="star" className="lv-icon fill-current" />}
                          <RegionTag region={section.region} className="lv-region" />
                          <span className="lv-sect-name" dir="auto">
                            {section.title}
                          </span>
                          <small>{section.total === null ? "" : count(section.total)}</small>
                        </h2>
                      </div>
                    </div>
                  </div>
                );
              }
              if (item.kind === "none")
                return (
                  <div key={`n:${section.key}`} className="lv-item" role="none" style={{ top: item.top }}>
                    <p className="lv-sect-none">{props.noneLine(section)}</p>
                  </div>
                );
              const data = rowOf(section, item.index);
              return (
                <Row
                  castOn={data ? (casting.get(data.channel.id)?.name ?? null) : null}
                  watchTo={watchTo}
                  key={`r:${section.key}:${item.index}`}
                  row={item.row}
                  top={item.top}
                  data={data}
                  under={section.region ?? null}
                  window={props.window}
                  ppm={ppm}
                  now={now}
                  today={props.hasNow}
                  width={width}
                  stop={stop?.startsWith(`${item.row}:`) ? stop : null}
                  star={data ? (props.stars.get(data.channel.id) ?? data.channel.favorite) : false}
                  admin={props.admin}
                  marks={props.marks}
                  phone={phone}
                  onStar={onStar}
                  onProgram={onProgram}
                  onRun={onRun}
                  onWatch={watch}
                  onFocusKey={onFocusKey}
                  onDrawn={rowDrawn}
                />
              );
            })}
          </div>
          <p className="lv-guide-foot is-inside">{props.foot}</p>
        </div>
      </div>
    </>
  );
}

/** A row of the guide: the channel, and its programs across the day. */
const Row = memo(function Row(props: {
  row: number;
  top: number;
  data: GuideRow | null;
  /** The region of the heading the row is under, which its region chip doesn't repeat. */
  under: string | null;
  window: { from: number; to: number };
  ppm: number;
  now: number;
  today: boolean;
  width: number;
  stop: string | null;
  star: boolean;
  admin: boolean;
  marks: ReadonlyMap<string, Recording>;
  /** On a phone: a narrow cell gives its title the time line's room. */
  phone: boolean;
  onStar: (channel: ChannelView, on: boolean) => void;
  onProgram: (channel: ChannelView, program: ProgramView) => void;
  onRun: (channel: ChannelView, programs: ProgramView[]) => void;
  onWatch: (channel: ChannelView) => void;
  onFocusKey: (key: string) => void;
  /** The row was drawn, or drawn again: its cells near the edge are marked. */
  onDrawn: (row: Element) => void;
  /** The device this channel plays on for this profile, by its name. */
  castOn: string | null;
  /** The device Watch goes to, by its name; null for this browser. */
  watchTo: string | null;
}) {
  const { t } = useTranslation("live");
  const { data, window, ppm } = props;
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (box.current) props.onDrawn(box.current);
  });
  if (!data)
    return (
      <div className="lv-item" role="none" style={{ top: props.top }}>
        <div className="lv-row is-loading" role="row" aria-rowindex={props.row + 1}>
          <div className="lv-chan" role="rowheader">
            <span className="lv-chan-link" aria-busy="true">
              <span className="lv-skel lv-skel-logo" />
              <span className="lv-skel lv-skel-name" />
            </span>
          </div>
          <div className="lv-track" />
        </div>
      </div>
    );
  const { channel } = data;
  const xOf = (ms: number) => ((ms - window.from) / MINUTE) * ppm;
  const programs = data.programs.filter((p) => p.stop > window.from && p.start < window.to);
  const units = unitsOf(programs, window, ppm);
  const lastEnd = programs.length ? Math.max(...programs.map((p) => p.stop)) : window.from;
  const key = (which: string) => `${props.row}:${which}`;
  const spoken = spokenName(channel, props.under);
  const label = channel.number ? `${channel.number} ${spoken}` : spoken;
  const region = twinRegion(channel, props.under);
  return (
    <div ref={box} className="lv-item" role="none" style={{ top: props.top }}>
      <div className={channel.offline ? "lv-row is-offline" : "lv-row"} role="row" aria-rowindex={props.row + 1}>
        <div className="lv-chan" role="rowheader">
          <a
            className="lv-chan-link"
            href={`/live/watch/${channel.id}`}
            data-key={key("c")}
            tabIndex={props.stop === key("c") ? 0 : -1}
            aria-label={watchWords({ ...props, name: label, offline: channel.offline })}
            onFocus={() => props.onFocusKey(key("c"))}
            onClick={(event) => {
              event.preventDefault();
              props.onWatch(channel);
            }}
          >
            <span className="lv-chan-plate">
              <ChannelLogo
                id={channel.id}
                name={channel.name}
                logo={channel.logo}
                plate={channel.logo_plate}
                offline={channel.offline}
                className="lv-logo"
              />
              {channel.offline && (
                <i className="lv-off-badge">
                  <Icon name="offline" className="lv-icon" />
                </i>
              )}
            </span>
            {/* One paragraph on a phone, so the name's end is the whole's; a twin's name isn't drawn there. */}
            <span className="lv-chan-text" dir={props.phone && !region ? directionOf(channel.name) : undefined}>
              {channel.number && (
                <b>
                  {channel.number}
                  <i> </i>
                </b>
              )}
              <span className={region ? "lv-chan-name has-region" : "lv-chan-name"}>
                <RegionTag region={region} className="lv-region" />
                <span dir="auto">{channel.name}</span>
              </span>{" "}
              {channel.offline ? (
                <small className="lv-off">{t("guide.offline")}</small>
              ) : (
                props.castOn && (
                  <small className="lv-oncast">
                    <Icon name="cast" className="lv-icon" />
                    <span dir="auto" className="text-left">
                      {props.castOn}
                    </span>
                  </small>
                )
              )}
            </span>
          </a>
          <button
            type="button"
            className="lv-star tap-room"
            data-key={key("s")}
            tabIndex={props.stop === key("s") ? 0 : -1}
            onFocus={() => props.onFocusKey(key("s"))}
            aria-pressed={props.star}
            aria-label={props.star ? t("guide.unstar", { name: spoken }) : t("guide.star", { name: spoken })}
            title={props.star ? t("guide.unstarShort") : t("guide.starShort")}
            onClick={() => props.onStar(channel, !props.star)}
          >
            <Icon name="star" className={props.star ? "lv-icon fill-current" : "lv-icon"} />
          </button>
        </div>
        <div className="lv-track" role="presentation">
          {units.map((unit) => {
            if (unit.programs.length > 1)
              return (
                <RunCell
                  key={unit.start}
                  unit={unit}
                  channel={channel}
                  x={xOf(Math.max(unit.start, window.from))}
                  w={Math.max(2, xOf(Math.min(unit.stop, window.to)) - xOf(Math.max(unit.start, window.from)) - 2)}
                  window={window}
                  now={props.now}
                  marks={props.marks}
                  castOn={props.castOn}
                  cellKey={key(String(unit.start))}
                  stop={props.stop}
                  onRun={props.onRun}
                  onFocusKey={props.onFocusKey}
                />
              );
            const p = unit.programs[0]!;
            const x = xOf(Math.max(p.start, window.from));
            const w = Math.max(2, xOf(Math.min(p.stop, window.to)) - x - 2);
            const short = w + 2 < SHORT_PX;
            // A narrow one on a phone gives its title the time line's room.
            const narrow = !short && props.phone && w < 120;
            const direction = directionOf(p.title);
            const art = !!p.work && w >= STILL_FROM;
            const past = props.now >= p.stop;
            const on = p.start <= props.now && props.now < p.stop;
            const left = minutesLeft(p, props.now);
            const line = programLine(p);
            const detail = [on ? t("guide.left", { count: left }) : timeOfDay(p.start), w > 120 && line];
            const under = detail.filter(Boolean).join(" · ");
            // Its words as shown, then what there's no room for.
            const words = [p.title, under];
            if (p.new) words.push(t("guide.newTag"));
            if (p.live) words.push(t("guide.liveTag"));
            if (line && w <= 120) words.push(line);
            if (on) words.push(t("guide.at", { time: timeOfDay(p.start) }), t("guide.onNowShort"));
            const mark = past ? undefined : props.marks.get(airingKey(channel.id, p.start));
            if (mark) words.push(markWords(mark));
            const records = mark && mark.state !== "conflict";
            const cast = on && props.castOn;
            if (cast) words.push(t("cast.playingOnNow", { device: props.castOn }));
            return (
              <button
                key={p.start}
                type="button"
                role="gridcell"
                className={[
                  "lv-cell",
                  on && "is-now",
                  cast && "is-cast",
                  past && "is-past",
                  mark?.state === "conflict" && "is-clash",
                  // Too short for words: an outlined cell with a dot, the recording mark's when it records.
                  short && "is-short",
                  short && records && "is-rec",
                  narrow && "is-narrow",
                  direction === "rtl" && "is-rtl",
                ]
                  .filter(Boolean)
                  .join(" ")}
                style={{ left: x, width: w }}
                data-x={x}
                data-w={w}
                data-key={key(String(p.start))}
                tabIndex={props.stop === key(String(p.start)) ? 0 : -1}
                aria-label={words.join(", ")}
                onFocus={() => props.onFocusKey(key(String(p.start)))}
                onClick={() => props.onProgram(channel, p)}
              >
                {art && <ProgramPicture work={p.work} movie={p.movie} width={72} className="lv-cell-art" />}
                <span className="lv-cell-clip">
                  <span className="lv-cell-words">
                    <span className="lv-cell-text">
                      <strong dir={direction}>
                        {records || cast ? (
                          <span className="lv-cell-marked">
                            <span className="lv-cell-marks">
                              {records && <RecordDot now={mark.state === "recording"} />}
                              {/* Room for one mark: the channel beside it says it's casting. */}
                              {cast && !(narrow && records) && <Icon name="cast" className="lv-cell-cast" />}
                            </span>
                            {p.title}
                          </span>
                        ) : (
                          p.title
                        )}
                      </strong>{" "}
                      <small>
                        <NamesLine text={under} names={[p.subtitle]} />
                      </small>
                    </span>{" "}
                    {(p.new || p.live) && w > 100 && !props.phone && (
                      <span className="lv-cell-tags">
                        {p.new && <span className="lv-tag">{t("guide.newTag")}</span>}{" "}
                        {p.live && <span className="lv-tag">{t("guide.liveTag")}</span>}
                      </span>
                    )}
                  </span>
                </span>
                {on && <span className="lv-cell-progress" style={{ width: `${progressAt(p, props.now) * 100}%` }} />}
              </button>
            );
          })}
          {programs.length === 0 ? (
            <span className="lv-noguide" style={{ left: 0, width: props.width - 2 }}>
              <span className="lv-noguide-text">
                {t("guide.noGuide")}
                <small>{props.admin ? t("guide.noGuideAdmin") : t("guide.noGuideLine")}</small>
              </span>
            </span>
          ) : (
            lastEnd < window.to &&
            lastEnd > props.now && (
              <span
                className="lv-noguide is-end"
                style={{ left: xOf(lastEnd), width: Math.max(0, xOf(window.to) - xOf(lastEnd) - 2) }}
              >
                <span className="lv-noguide-text">
                  {t("guide.ends")}
                  <small>{t("guide.endsLine")}</small>
                </span>
              </span>
            )
          )}
        </div>
      </div>
    </div>
  );
});

/** A run of short programs: "+3" over its start time, opening a list of them. */
function RunCell(props: {
  unit: Unit;
  channel: ChannelView;
  x: number;
  w: number;
  window: { from: number; to: number };
  now: number;
  marks: ReadonlyMap<string, Recording>;
  /** The device the channel's playing on, by its name. */
  castOn: string | null;
  cellKey: string;
  stop: string | null;
  onRun: (channel: ChannelView, programs: ProgramView[]) => void;
  onFocusKey: (key: string) => void;
}) {
  const { t } = useTranslation("live");
  const { unit, channel, x, w } = props;
  const a = Math.max(unit.start, props.window.from);
  const b = Math.min(unit.stop, props.window.to);
  const on = a <= props.now && props.now < b;
  const past = props.now >= b;
  const marks = past
    ? []
    : unit.programs.flatMap((p) => {
        const mark = props.marks.get(airingKey(channel.id, p.start));
        return mark && props.now < p.stop ? [mark] : [];
      });
  const records = marks.some((m) => m.state !== "conflict");
  const clash = marks.some((m) => m.state === "conflict");
  const words = [
    // As shown, first.
    `+${unit.programs.length} ${timeOfDay(a)}`,
    t("guide.runLabel", {
      count: unit.programs.length,
      span: timeSpan(a, b),
      names: unit.programs.map((p) => p.title).join(", "),
    }),
  ];
  if (on) words.push(t("guide.onNowShort"));
  if (records) words.push(t("guide.runRecords"));
  const missed = marks.find((m) => m.state === "conflict");
  if (missed) words.push(markWords(missed));
  const cast = on && props.castOn;
  if (cast) words.push(t("cast.playingOnNow", { device: props.castOn }));
  return (
    <button
      type="button"
      role="gridcell"
      className={["lv-cell", "lv-cell-run", on && "is-now", cast && "is-cast", past && "is-past", clash && "is-clash"]
        .filter(Boolean)
        .join(" ")}
      style={{ left: x, width: w }}
      data-x={x}
      data-w={w}
      data-key={props.cellKey}
      tabIndex={props.stop === props.cellKey ? 0 : -1}
      aria-label={words.join(", ")}
      aria-haspopup="dialog"
      onFocus={() => props.onFocusKey(props.cellKey)}
      onClick={() => props.onRun(channel, unit.programs)}
    >
      <span className="lv-cell-words">
        <span className="lv-cell-text">
          <strong>
            {records && <RecordDot now={marks.some((m) => m.state === "recording")} />}
            {cast && <Icon name="cast" className="lv-cell-cast" />}+{unit.programs.length}
          </strong>{" "}
          <small>{timeOfDay(a)}</small>
        </span>
      </span>
      {on && <span className="lv-cell-progress" style={{ width: `${((props.now - a) / (b - a)) * 100}%` }} />}
    </button>
  );
}

export type { Filter, Layout };
