// What the player knows about a work's timeline beyond its length
// (specs/web.md#the-player): chapters, the intro and the credits, and
// pictures for the seek bar's preview. The server's play answer carries
// them (`markers`, `chapters`, and `previews` once they're made, or later
// `previews_ready` on the event stream); the pieces that use them (the
// chapter ticks and list, Skip intro) show where it has them. What plays
// next is the queue's: Up next at the credits comes from a report's answer.
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import type { Entry, NextUp } from "../queue/data";
import { QIcon } from "../queue/icons";
import type { components } from "../schema";
import { PIcon } from "./icons";

/** Seek previews as the server gives them: thumbnails tiled into sheets. */
export type Previews = components["schemas"]["PreviewsAnswer"];

export interface Chapter {
  start_ms: number;
  name: string;
  /** Named here by its place ("Chapter 3"): the file names none. */
  numbered?: boolean;
}

/**
 * A picture from a sheet of them: the sheet, the thumbnail's column and row
 * in it, the sheet's columns and rows, and the thumbnail's width over its
 * height, so it's drawn at its own shape at whatever size it's shown.
 */
export interface Sprite {
  url: string;
  column: number;
  row: number;
  columns: number;
  rows: number;
  ratio: number;
}

export interface Markers {
  chapters: Chapter[];
  /** The intros, in order: an episode's, or each part's. */
  intros: { start_ms: number; end_ms: number }[];
  /** Where the credits start, in ms. */
  credits_ms: number | null;
  /** The picture at a time, for the seek bar's preview. */
  preview: ((ms: number) => Sprite | null) | null;
}

/** Before the server's answer. */
export const NO_MARKERS: Markers = { chapters: [], intros: [], credits_ms: null, preview: null };

type MarkerAnswer = components["schemas"]["MarkerAnswer"];
type ChapterAnswer = components["schemas"]["ChapterAnswer"];

/**
 * The play answer's markers and chapters as the player uses them: the
 * intros in order; where the credits start, as the server takes them for
 * watched and Up next (the last credits in the copy's second half,
 * specs/playback.md#progress-and-markers); the chapters in order, one the
 * file doesn't name called by `numbered` (its place, from 1).
 */
export function markersFrom(
  markers: MarkerAnswer[] | undefined,
  chapters: ChapterAnswer[] | undefined,
  length: number,
  previews: Previews | null | undefined,
  numbered: (n: number) => string = (n) => String(n),
): Markers {
  const all = (markers ?? []).filter((m) => m.end_ms > m.start_ms && m.start_ms >= 0);
  const intros = all
    .filter((m) => m.kind === "intro")
    .map((m) => ({ start_ms: m.start_ms, end_ms: m.end_ms }))
    .sort((a, b) => a.start_ms - b.start_ms);
  const credits = all.filter((m) => m.kind === "credits" && length > 0 && m.start_ms >= length / 2 && m.start_ms < length).map((m) => m.start_ms);
  return {
    chapters: [...(chapters ?? [])].sort((a, b) => a.start_ms - b.start_ms).map((c, i) => (c.name.trim() ? c : { ...c, name: numbered(i + 1), numbered: true })),
    intros,
    credits_ms: credits.length > 0 ? Math.max(...credits) : null,
    preview: spriteFrom(previews),
  };
}

/** How long before the end the server names what's next where the credits don't say (specs/playback.md#the-queue). */
export const NEXT_BEFORE_END_MS = 30_000;

/** Where a report's answer starts naming what's next: the credits, else 30 seconds before the end, never later than that. */
export function nextFrom(markers: Markers, length: number): number {
  const beforeEnd = length - NEXT_BEFORE_END_MS;
  return markers.credits_ms === null ? beforeEnd : Math.min(markers.credits_ms, beforeEnd);
}

/**
 * The picture at a time from a file's seek previews: thumbnail `k` shows
 * `k × interval_ms`, left to right and top to bottom across the sheets in
 * order. `null` for previews that make no sense (none, or a sheet missing).
 */
export function spriteFrom(previews: Previews | null | undefined): ((ms: number) => Sprite | null) | null {
  if (!previews) return null;
  const { width, height, interval_ms, columns, rows, count, sheets } = previews;
  if (width <= 0 || height <= 0 || interval_ms <= 0 || columns <= 0 || rows <= 0 || count <= 0 || sheets.length === 0) return null;
  const perSheet = columns * rows;
  return (ms: number) => {
    const k = Math.min(count - 1, Math.max(0, Math.floor(ms / interval_ms)));
    const url = sheets[Math.floor(k / perSheet)];
    if (!url) return null;
    const n = k % perSheet;
    return { url, column: n % columns, row: Math.floor(n / columns), columns, rows, ratio: width / height };
  };
}

/** The chapter `ms` is in, if there are chapters. */
export function chapterAt(chapters: Chapter[], ms: number): Chapter | null {
  let found: Chapter | null = null;
  for (const chapter of chapters) if (chapter.start_ms <= ms) found = chapter;
  return found;
}

/**
 * Up next at the credits (specs/playback.md#the-queue), as a report's
 * answer names it from the credits (else 30 seconds before the end): with autoplay, a count
 * of `count_s` seconds of playing, then what's next plays, unless the
 * person stays; without it (autoplay off, or Still watching? after three
 * in a row played on their own), the same card, waiting for a press. A
 * new `next` (another entry, or one named afresh after a seek back) starts
 * the count again.
 */
export function useUpNext(next: NextUp | null, time: number, live: boolean, autoplay: boolean, onGo: (entry: Entry) => void) {
  const [stayed, setStayed] = useState<string | null>(null);
  const since = useRef<{ entry: string; at: number } | null>(null);
  const gone = useRef<string | null>(null);
  const shown = live && next !== null;
  const asking = shown && next.still_watching;
  const counting = shown && next.autoplay && autoplay && !asking && stayed !== next.entry.id;
  if (!counting) since.current = null;
  else if (since.current?.entry !== next.entry.id || time < since.current.at) since.current = { entry: next.entry.id, at: time };
  const seconds = next?.count_s || UP_NEXT_SECONDS;
  const left = since.current === null ? seconds : Math.max(0, seconds - (time - since.current.at) / 1000);
  // Nothing next any more (a seek back): staying is forgotten.
  useEffect(() => {
    if (!next) setStayed(null);
  }, [next]);
  useEffect(() => {
    if (counting && left <= 0 && next && gone.current !== next.entry.id) {
      gone.current = next.entry.id;
      onGo(next.entry);
    }
  });
  return {
    /** The card shows: counting, waiting, or asking. */
    card: shown && stayed !== next.entry.id,
    counting,
    /** Still watching? waits for a press. */
    asking,
    /** The pill left once the person stayed. */
    pill: shown && stayed === next.entry.id,
    left,
    seconds,
    stay: () => next && setStayed(next.entry.id),
  };
}

/** How long Up Next counts down before playing what's next, in seconds, where the server doesn't say. */
export const UP_NEXT_SECONDS = 10;

/**
 * Up next's card (DESIGN.md#the-queue): the still, what's next, where it
 * comes from and the count, with Play now (its ring running down), Stay
 * and Queue; waiting, no ring and no count; asking, "Still watching?".
 */
export function UpNext(props: {
  title: string;
  picture?: string | null;
  /** "In your queue", "Next in Slow Horses". */
  from: string;
  left: number;
  seconds: number;
  paused: boolean;
  counting: boolean;
  asking: boolean;
  onPlay: () => void;
  onStay: () => void;
  onQueue: () => void;
}) {
  const { t } = useTranslation("queue");
  const left = Math.ceil(props.left);
  const [pictureFailed, setPictureFailed] = useState(false);
  return (
    <section className={props.counting ? "p-upnext" : "p-upnext is-waiting"} aria-labelledby="p-upnext-title">
      {props.picture && !pictureFailed && <img alt="" src={props.picture} onError={() => setPictureFailed(true)} />}
      <div className="p-upnext-text">
        <h3 id="p-upnext-title">{props.asking ? t("upNextCard.stillWatching") : props.title}</h3>
        <p className="p-upnext-count">
          {props.asking
            ? t("next", { title: props.title })
            : !props.counting
              ? t("upNextCard.off", { from: props.from })
              : props.paused
                ? t("upNextCard.paused", { from: props.from })
                : t("upNextCard.counting", { from: props.from, left })}
        </p>
      </div>
      <div className="p-upnext-actions">
        <button type="button" className="p-action" onClick={props.onPlay}>
          {props.counting ? (
            <span className="p-ring" aria-hidden="true" style={{ "--left": String(props.left / props.seconds) } as CSSProperties}>
              <svg viewBox="0 0 36 36">
                <circle className="p-ring-track" cx="18" cy="18" r="16" />
                <circle cx="18" cy="18" r="16" />
              </svg>
              <PIcon name="play" />
            </span>
          ) : (
            <PIcon name="play" />
          )}
          {props.asking ? t("upNextCard.keepWatching") : props.counting ? t("upNextCard.playNow") : t("upNextCard.play")}
        </button>
        <button type="button" className="p-quiet" onClick={props.onStay}>
          {props.counting ? t("upNextCard.stay") : t("upNextCard.notNow")}
        </button>
        <button type="button" className="p-quiet p-upnext-queue" onClick={props.onQueue}>
          <QIcon name="queue" className="p-icon" />
          {/* On phones the icon alone, so the three fit; the word stays for screen readers. */}
          <span className="p-upnext-word">{t("upNextCard.queue")}</span>
        </button>
      </div>
    </section>
  );
}

/** The intro `time` is in, far enough from its end to be worth skipping; null if none. */
export function inIntro(markers: Markers, time: number): { start_ms: number; end_ms: number } | null {
  return markers.intros.find((intro) => time >= intro.start_ms && time < intro.end_ms - 1000) ?? null;
}
