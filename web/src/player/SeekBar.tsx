// The seek bar (DESIGN.md#the-players-controls): a slider with the time as
// its value text, what's loaded and played, the chapters' ticks, the
// intro as fine upright stripes and the credits as slanted ones, and a
// preview over the pointer, the finger dragging or, for the keyboard and a
// TV's remote, the thumb: the picture from the file's seek previews once
// they're made, the time and what's there, "Intro", "Credits" or the
// chapter (DESIGN.md#the-players-controls, "The seek bar's preview").
import { useTranslation } from "react-i18next";
import { useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { clock } from "../format";
import { t } from "../i18n";
import { placeAt, type Markers, type Range, type Sprite } from "./markers";

/** A time in words, for screen readers: "1 hour 2 minutes 14 seconds". */
export function spoken(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const x = s % 60;
  return [
    h && t("player:spoken.hours", { count: h }),
    m && t("player:spoken.minutes", { count: m }),
    (x || (!h && !m)) && t("player:spoken.seconds", { count: x }),
  ]
    .filter(Boolean)
    .join(" ");
}

/**
 * What's at a time, in words: "Intro", "Credits", the chapter ("The
 * Heist", "Chapter 6"), or a marker and a chapter the file names, "Intro ·
 * The Heist" for the eye or, `spoken`, "Intro, The Heist" for a screen
 * reader. Null for nothing.
 */
export function placeName(markers: Markers, ms: number, length: number, spoken = false): string | null {
  const { marker, chapter } = placeAt(markers, ms, length);
  const markerName = marker && t(`player:seek.${marker}`);
  const chapterName = chapter && (chapter.name ?? t("player:panels.chapterNumbered", { n: chapter.place }));
  if (markerName && chapterName)
    return t(spoken ? "player:seek.markerInChapterSpoken" : "player:seek.markerInChapter", {
      marker: markerName,
      chapter: chapterName,
    });
  return markerName || chapterName || null;
}

/**
 * How a thumbnail is drawn from its sheet: the sheet scaled to the
 * columns and rows it holds, moved to the thumbnail's column and row, at
 * the thumbnail's own shape (a 2.39:1 film's is short and wide).
 */
export function spriteStyle(sprite: Sprite): CSSProperties {
  const at = (n: number, of: number) => (of > 1 ? (n / (of - 1)) * 100 : 0);
  return {
    backgroundImage: `url("${sprite.url}")`,
    backgroundSize: `${sprite.columns * 100}% ${sprite.rows * 100}%`,
    backgroundPosition: `${at(sprite.column, sprite.columns)}% ${at(sprite.row, sprite.rows)}%`,
    aspectRatio: String(sprite.ratio),
  };
}

const STEPS: Record<string, number> = {
  ArrowLeft: -5_000,
  ArrowDown: -5_000,
  ArrowRight: 5_000,
  ArrowUp: 5_000,
  PageDown: -60_000,
  PageUp: 60_000,
};

export function SeekBar(props: {
  time: number;
  length: number;
  loadedTo: number | null;
  markers: Markers;
  /** The server lets this stream seek. */
  seekable: boolean;
  onSeek: (ms: number) => void;
  seekFrom?: () => number;
  /** Being dragged: the controls stay while it is. */
  onDragging: (dragging: boolean) => void;
}) {
  const { t } = useTranslation(["common", "player"]);
  const { length, markers } = props;
  const bar = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const preview = useRef<HTMLDivElement>(null);
  // Where the pointer or the drag is, in ms; and where its preview sits, in px.
  const [hover, setHover] = useState<{ at: number; left: number } | null>(null);
  const [drag, setDrag] = useState<number | null>(null);
  // Focus from the keyboard or a remote, which puts the preview over the
  // thumb; a click or a tap focuses the bar too, and shows none once it's done.
  const [focused, setFocused] = useState(false);
  const pointed = useRef(false);
  // A finger, whose preview shows only once it drags, never on a tap.
  const finger = useRef(false);
  // Down on the bar now: read as events come, before the drag's state renders.
  const holding = useRef(false);
  const shown = drag ?? props.time;
  const share = (ms: number) => (length > 0 ? Math.min(100, Math.max(0, (ms / length) * 100)) : 0);

  // Where the preview goes is in the page's pixels, from the bar's offset
  // in the seek row: a TV's page is zoomed (tv.css), and a measured box's
  // pixels are the screen's, or not, as the browser's version has it; the
  // share along the bar is the same either way.
  /** The time under `clientX`, and where its preview goes. */
  const under = (clientX: number) => {
    const el = bar.current;
    const rect = el?.getBoundingClientRect();
    if (!el || !rect || rect.width === 0) return null;
    const fraction = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    return { at: fraction * length, left: el.offsetLeft + fraction * el.offsetWidth };
  };
  /** The preview over the thumb, for the keyboard. */
  const overThumb = (ms: number) => {
    const el = bar.current;
    if (!el) return { at: ms, left: 0 };
    return { at: ms, left: el.offsetLeft + (el.offsetWidth * share(ms)) / 100 };
  };

  const down = (event: PointerEvent<HTMLDivElement>) => {
    // Focused by this press (not already): its focus shows no preview, seeking or not.
    pointed.current = document.activeElement !== event.currentTarget;
    // Focused now, so its focus is this press's, whatever the browser does after.
    event.currentTarget.focus({ preventScroll: true });
    if (!props.seekable || length <= 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    setFocused(false);
    const at = under(event.clientX);
    if (!at) return;
    finger.current = event.pointerType === "touch";
    holding.current = true;
    setDrag(at.at);
    if (!finger.current) setHover(at);
    props.onDragging(true);
  };
  const move = (event: PointerEvent<HTMLDivElement>) => {
    // A finger only says where it is while it's down.
    if (event.pointerType === "touch" && !holding.current) return;
    const at = under(event.clientX);
    if (!at) return;
    setHover(at);
    if (holding.current) setDrag(at.at);
  };
  const up = (event: PointerEvent<HTMLDivElement>) => {
    holding.current = false;
    // A press that didn't focus the bar leaves the next focus its own.
    pointed.current = false;
    if (drag === null) return;
    const at = under(event.clientX);
    props.onSeek(at ? at.at : drag);
    setDrag(null);
    setHover(null);
    props.onDragging(false);
  };
  // Cancelled (a system gesture, a rotation): the drag ends where it began.
  const cancel = () => {
    holding.current = false;
    pointed.current = false;
    if (drag === null) return;
    setDrag(null);
    setHover(null);
    props.onDragging(false);
  };
  const key = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!props.seekable || length <= 0) return;
    let to: number | null = null;
    if (event.key in STEPS) to = (props.seekFrom?.() ?? props.time) + STEPS[event.key]!;
    else if (event.key === "Home") to = 0;
    else if (event.key === "End") to = length - 1000;
    if (to === null) return;
    event.preventDefault();
    to = Math.min(Math.max(0, to), Math.max(0, length - 1000));
    props.onSeek(to);
    // Over the thumb from now, wherever the pointer was.
    setFocused(true);
    setHover(null);
  };

  const spot = hover ?? (focused ? overThumb(shown) : null);
  const sprite = spot && markers.preview ? markers.preview(spot.at) : null;
  const spotName = spot ? placeName(markers, spot.at, length) : null;
  const here = placeName(markers, shown, length, true);
  // Where the pointer is on the bar, when the preview isn't the thumb's.
  const pointer = hover && drag === null ? share(hover.at) : null;
  // The preview kept inside the bar's ends by half its own width, as drawn.
  const left = spot?.left;
  const pictured = sprite !== null;
  useLayoutEffect(() => {
    const el = preview.current;
    const outer = box.current;
    if (!el || !outer || left === undefined) return;
    const half = el.offsetWidth / 2;
    el.style.left = `${Math.max(half, Math.min(outer.clientWidth - half, left))}px`;
    // A preview newly drawn (the length just known) is placed too.
  }, [left, pictured, length, spot !== null]);
  const range = (r: Range, i: number, className: string) => (
    <span
      key={`${className}-${i}`}
      className={className}
      style={{ left: `${share(r.start_ms)}%`, width: `${share(r.end_ms) - share(r.start_ms)}%` }}
    />
  );
  return (
    <div className="p-seek" ref={box}>
      <span className="p-time">{clock(shown)}</span>
      <div
        ref={bar}
        className={drag !== null ? "p-bar dragging" : pointer !== null ? "p-bar hovering" : "p-bar"}
        style={pointer !== null ? ({ "--hover": `${pointer}%` } as CSSProperties) : undefined}
        role="slider"
        tabIndex={0}
        aria-label={t("player:seek.label")}
        aria-valuemin={0}
        aria-valuemax={Math.round(length / 1000)}
        aria-valuenow={Math.round(shown / 1000)}
        aria-valuetext={
          here
            ? t("player:seek.valueInChapter", { at: spoken(shown), length: spoken(length), chapter: here })
            : t("player:seek.value", { at: spoken(shown), length: spoken(length) })
        }
        aria-disabled={!props.seekable || undefined}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={cancel}
        onPointerLeave={() => drag === null && setHover(null)}
        onKeyDown={key}
        onFocus={() => {
          // Focus a pointer gave shows no preview of its own.
          setFocused(!pointed.current);
          pointed.current = false;
        }}
        onBlur={() => {
          pointed.current = false;
          setFocused(false);
          setHover(null);
        }}
      >
        <div className="p-track">
          <span className="p-buffered" style={{ width: `${share(props.loadedTo ?? shown)}%` }} />
          <span className="p-played" style={{ width: `${share(shown)}%` }} />
          {markers.intros.map((intro, i) => range(intro, i, "p-range"))}
          {markers.credits.map((credits, i) => range(credits, i, "p-range p-range-credits"))}
          {markers.chapters.slice(1).map((c) => (
            <span key={c.start_ms} className="p-tick" style={{ left: `${share(c.start_ms)}%` }} />
          ))}
        </div>
        <span className="p-thumb" style={{ left: `${share(shown)}%` }} />
      </div>
      <span className="p-time">{clock(length)}</span>
      {spot && length > 0 && (
        // The slider's value text already says the time and what's there.
        <div ref={preview} className="p-preview" aria-hidden="true" data-testid="seek-preview">
          {sprite && <span className="p-preview-art" style={spriteStyle(sprite)} />}
          <strong>{clock(spot.at)}</strong>
          {spotName && <small dir="auto">{spotName}</small>}
        </div>
      )}
    </div>
  );
}
