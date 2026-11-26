// The seek bar (DESIGN.md#the-players-controls): a slider with the time as
// its value text, what's loaded and played, the chapters' ticks and the
// intro as fine stripes, and a preview over the pointer or the thumb: the
// time, the chapter and, where the server has them, a picture.
import { useTranslation } from "react-i18next";
import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { clock } from "../format";
import { t } from "../i18n";
import { chapterAt, type Markers } from "./markers";

/** A time in words, for screen readers: "1 hour 2 minutes 14 seconds". */
export function spoken(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const x = s % 60;
  return [h && t("player:spoken.hours", { count: h }), m && t("player:spoken.minutes", { count: m }), (x || (!h && !m)) && t("player:spoken.seconds", { count: x })]
    .filter(Boolean)
    .join(" ");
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
  /** Being dragged: the controls stay while it is. */
  onDragging: (dragging: boolean) => void;
}) {
  const { t } = useTranslation(["common", "player"]);
  const { length, markers } = props;
  const bar = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLDivElement>(null);
  // Where the pointer or the drag is, in ms; and where its preview sits, in px.
  const [hover, setHover] = useState<{ at: number; left: number } | null>(null);
  const [drag, setDrag] = useState<number | null>(null);
  const [focused, setFocused] = useState(false);
  const shown = drag ?? props.time;
  const share = (ms: number) => (length > 0 ? Math.min(100, Math.max(0, (ms / length) * 100)) : 0);

  /** The time under `clientX`, and where its preview goes. */
  const under = (clientX: number) => {
    const rect = bar.current?.getBoundingClientRect();
    const outer = box.current?.getBoundingClientRect();
    if (!rect || !outer || rect.width === 0) return null;
    const fraction = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    return { at: fraction * length, left: clientX - outer.left };
  };
  /** The preview over the thumb, for the keyboard. */
  const overThumb = (ms: number) => {
    const rect = bar.current?.getBoundingClientRect();
    const outer = box.current?.getBoundingClientRect();
    if (!rect || !outer) return { at: ms, left: 0 };
    return { at: ms, left: rect.left - outer.left + (rect.width * share(ms)) / 100 };
  };

  const down = (event: PointerEvent<HTMLDivElement>) => {
    if (!props.seekable || length <= 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    event.currentTarget.focus({ preventScroll: true });
    const at = under(event.clientX);
    if (!at) return;
    setDrag(at.at);
    setHover(at);
    props.onDragging(true);
  };
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const at = under(event.clientX);
    if (!at) return;
    setHover(at);
    if (drag !== null) setDrag(at.at);
  };
  const up = (event: PointerEvent<HTMLDivElement>) => {
    if (drag === null) return;
    const at = under(event.clientX);
    props.onSeek(at ? at.at : drag);
    setDrag(null);
    setHover(null);
    props.onDragging(false);
  };
  // Cancelled (a system gesture, a rotation): the drag ends where it began.
  const cancel = () => {
    if (drag === null) return;
    setDrag(null);
    setHover(null);
    props.onDragging(false);
  };
  const key = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!props.seekable || length <= 0) return;
    let to: number | null = null;
    if (event.key in STEPS) to = props.time + STEPS[event.key]!;
    else if (event.key === "Home") to = 0;
    else if (event.key === "End") to = length - 1000;
    if (to === null) return;
    event.preventDefault();
    to = Math.min(Math.max(0, to), Math.max(0, length - 1000));
    props.onSeek(to);
    setHover(overThumb(to));
  };

  const preview = hover ?? (focused ? overThumb(shown) : null);
  const chapter = (ms: number) => chapterAt(markers.chapters, ms);
  const sprite = preview && markers.preview ? markers.preview(preview.at) : null;
  const here = chapter(shown);
  return (
    <div className="p-seek" ref={box}>
      <span className="p-time">{clock(shown)}</span>
      <div
        ref={bar}
        className={drag !== null ? "p-bar dragging" : "p-bar"}
        role="slider"
        tabIndex={0}
        aria-label={t("player:seek.label")}
        aria-valuemin={0}
        aria-valuemax={Math.round(length / 1000)}
        aria-valuenow={Math.round(shown / 1000)}
        aria-valuetext={
          here
            ? t("player:seek.valueInChapter", { at: spoken(shown), length: spoken(length), chapter: here.name })
            : t("player:seek.value", { at: spoken(shown), length: spoken(length) })
        }
        aria-disabled={!props.seekable || undefined}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={cancel}
        onPointerLeave={() => drag === null && setHover(null)}
        onKeyDown={key}
        onFocus={() => setFocused(true)}
        onBlur={() => {
          setFocused(false);
          setHover(null);
        }}
      >
        <div className="p-track">
          <span className="p-buffered" style={{ width: `${share(props.loadedTo ?? shown)}%` }} />
          <span className="p-played" style={{ width: `${share(shown)}%` }} />
          {markers.intro && (
            <span
              className="p-range"
              style={{ left: `${share(markers.intro.start_ms)}%`, width: `${share(markers.intro.end_ms) - share(markers.intro.start_ms)}%` }}
            />
          )}
          {markers.chapters.slice(1).map((c) => (
            <span key={c.start_ms} className="p-tick" style={{ left: `${share(c.start_ms)}%` }} />
          ))}
        </div>
        <span className="p-thumb" style={{ left: `${share(shown)}%` }} />
      </div>
      <span className="p-time">{clock(length)}</span>
      {preview && length > 0 && (
        <div className="p-preview" aria-hidden="true" style={{ left: `${Math.max(92, Math.min((box.current?.clientWidth ?? 0) - 92, preview.left))}px` }}>
          {sprite && (
            <span
              className="p-preview-art"
              style={{
                backgroundImage: `url("${sprite.url}")`,
                backgroundPosition: `-${sprite.x}px -${sprite.y}px`,
                width: sprite.width,
                height: sprite.height,
              }}
            />
          )}
          <strong>{clock(preview.at)}</strong>
          {chapter(preview.at) && <small>{chapter(preview.at)!.name}</small>}
        </div>
      )}
    </div>
  );
}
