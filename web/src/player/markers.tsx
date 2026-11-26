// What the player knows about a work's timeline beyond its length
// (specs/web.md#the-player): chapters, the intro and the credits, what
// plays next, and pictures for the seek bar's preview. The server's play
// answer carries none of these yet, so the player gets `NO_MARKERS`; the
// pieces that use them (the chapter ticks and list, Skip intro, Up Next,
// the preview's picture) show as soon as it does.
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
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

/** What plays next in a show or a playlist. */
export interface Next {
  work: string;
  title: string;
  /** Its picture, if it has one. */
  picture?: string | null;
}

export interface Markers {
  chapters: Chapter[];
  intro: { start_ms: number; end_ms: number } | null;
  /** Where the credits start, in ms. */
  credits_ms: number | null;
  next: Next | null;
  /** The picture at a time, for the seek bar's preview. */
  preview: ((ms: number) => Sprite | null) | null;
}

/** What the server gives today. */
export const NO_MARKERS: Markers = { chapters: [], intro: null, credits_ms: null, next: null, preview: null };

/** The chapter `ms` is in, if there are chapters. */
export function chapterAt(chapters: Chapter[], ms: number): Chapter | null {
  let found: Chapter | null = null;
  for (const chapter of chapters) if (chapter.start_ms <= ms) found = chapter;
  return found;
}

/** How long Up Next counts down before playing what's next, in seconds. */
export const UP_NEXT_SECONDS = 10;

/**
 * Up Next at the credits: counts down while it plays, then plays what's
 * next, unless the person stays. Seeking back before the credits starts it
 * afresh.
 */
export function useUpNext(markers: Markers, time: number, live: boolean, onGo: (next: Next) => void) {
  const [stayed, setStayed] = useState(false);
  const since = useRef<number | null>(null);
  const gone = useRef(false);
  const inCredits = live && markers.next !== null && markers.credits_ms !== null && time >= markers.credits_ms;
  if (!inCredits) {
    since.current = null;
  } else if (since.current === null || time < since.current) {
    since.current = time;
  }
  const left = since.current === null ? UP_NEXT_SECONDS : Math.max(0, UP_NEXT_SECONDS - (time - since.current) / 1000);
  useEffect(() => {
    if (markers.credits_ms !== null && time < markers.credits_ms) setStayed(false);
  }, [time, markers.credits_ms]);
  useEffect(() => {
    if (inCredits && !stayed && left <= 0 && markers.next && !gone.current) {
      gone.current = true;
      onGo(markers.next);
    }
  });
  return {
    /** The card counting down. */
    counting: inCredits && !stayed,
    /** The pill left once the person stayed. */
    pill: inCredits && stayed,
    left,
    stay: () => setStayed(true),
  };
}

export function UpNext(props: { next: Next; left: number; paused: boolean; onPlay: () => void; onStay: () => void }) {
  const { t } = useTranslation("player");
  const left = Math.ceil(props.left);
  return (
    <section className="p-upnext" aria-labelledby="p-upnext-title">
      {props.next.picture && <img alt="" src={props.next.picture} />}
      <div className="p-upnext-text">
        <h3 id="p-upnext-title">{props.next.title}</h3>
        <p className="p-upnext-count">{props.paused ? t("upNext.paused") : t("upNext.in", { left })}</p>
      </div>
      <div className="p-upnext-actions">
        <button type="button" className="p-action" onClick={props.onPlay}>
          <span className="p-ring" aria-hidden="true" style={{ "--left": String(props.left / UP_NEXT_SECONDS) } as CSSProperties}>
            <svg viewBox="0 0 36 36">
              <circle className="p-ring-track" cx="18" cy="18" r="16" />
              <circle cx="18" cy="18" r="16" />
            </svg>
            <PIcon name="play" />
          </span>
          {t("upNext.playNow")}
        </button>
        <button type="button" className="p-quiet" onClick={props.onStay}>
          {t("upNext.stay")}
        </button>
      </div>
    </section>
  );
}

/** Whether `time` is in the intro, far enough from its end to be worth skipping. */
export function inIntro(markers: Markers, time: number): boolean {
  return markers.intro !== null && time >= markers.intro.start_ms && time < markers.intro.end_ms - 1000;
}
