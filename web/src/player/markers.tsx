// What the player knows about a work's timeline beyond its length
// (specs/web.md#the-player): chapters, the intro and the credits, and
// pictures for the seek bar's preview. The server's play answer carries
// none of these yet, so the player gets `NO_MARKERS`; the pieces that use
// them (the chapter ticks and list, Skip intro, the preview's picture) show
// as soon as it does. What plays next is the queue's: Up next at the
// credits comes from a report's answer.
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import type { Entry, NextUp } from "../queue/data";
import { QIcon } from "../queue/icons";
import { PIcon } from "./icons";

export interface Chapter {
  start_ms: number;
  name: string;
}

/** A picture from a sheet of them (trickplay): the sheet, and where in it, in px. */
export interface Sprite {
  url: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Markers {
  chapters: Chapter[];
  intro: { start_ms: number; end_ms: number } | null;
  /** Where the credits start, in ms. */
  credits_ms: number | null;
  /** The picture at a time, for the seek bar's preview. */
  preview: ((ms: number) => Sprite | null) | null;
}

/** What the server gives today. */
export const NO_MARKERS: Markers = { chapters: [], intro: null, credits_ms: null, preview: null };

/** The chapter `ms` is in, if there are chapters. */
export function chapterAt(chapters: Chapter[], ms: number): Chapter | null {
  let found: Chapter | null = null;
  for (const chapter of chapters) if (chapter.start_ms <= ms) found = chapter;
  return found;
}

/**
 * Up next at the credits (specs/playback.md#the-queue), as a report's
 * answer names it from 30 seconds before the end: with autoplay, a count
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

/** Whether `time` is in the intro, far enough from its end to be worth skipping. */
export function inIntro(markers: Markers, time: number): boolean {
  return markers.intro !== null && time >= markers.intro.start_ms && time < markers.intro.end_ms - 1000;
}
