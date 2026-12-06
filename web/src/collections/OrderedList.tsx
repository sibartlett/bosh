// Reordering a list (DESIGN.md#reordering-a-list): the queue's rows on
// paper. A grip, the number, the picture, the title and its line, then Move
// up, Move down and Remove as round buttons; the picture and title play
// it. On a desk the buttons show on the row pointed at or holding focus;
// on a touch screen the grip goes (nothing drags) and the buttons are
// 44px; on phones one ⋯ per row swaps them in over the row's end. The
// first's Move up and the last's Move down are disabled, not hidden.
// Removing says so with Undo and focus moves to the next row; moving is
// said to screen readers ("Moved to 3 of 5.") and focus stays on the
// button, in its new row. On a TV the buttons show on the row with focus.
// A smart list's rows are numbered, without Move or Remove.
import { useEffect, useRef, useState, type DragEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { WorkInfo } from "../api";
import { count } from "../format";
import { episodeOf } from "../shows/cards";
import { episodeCode, episodePath } from "../shows/episodes";
import { sized } from "../pictures";
import { Icon, kindIcon, VirtualList } from "../ui";
import { MissingArt } from "../browse";

/** A row's height before it's measured. */
const ROW_HEIGHT = 85;

export interface Row {
  /** What Move and Remove name: an entry's id, or a work's. */
  key: string;
  work: WorkInfo;
}

/** Whether this is a TV's browser (shell/tv.ts), where nothing drags. */
function onTv(): boolean {
  return typeof document !== "undefined" && document.documentElement.classList.contains("tv");
}

/** A row's line: an episode's show and number, a film's year and genre, a show's seasons. */
function lineOf(
  work: WorkInfo,
  t: (key: "ordered.seasons", options: { count: number; shown: string }) => string,
): string {
  const episode = episodeOf(work);
  if (episode)
    return [episode.show_title, episode.season != null ? episodeCode(episode.season, episode.number) : null]
      .filter(Boolean)
      .join(" · ");
  if (work.kind === "show")
    return [work.year, work.seasons ? t("ordered.seasons", { count: work.seasons, shown: count(work.seasons) }) : null]
      .filter((p) => p != null)
      .join(" · ");
  return work.year != null ? String(work.year) : "";
}

/** Where a row's title goes: its page, an episode's row on its show's. */
function pageOf(work: WorkInfo): string {
  const episode = episodeOf(work);
  return episode ? episodePath(episode.show, episode.season ?? 1, episode.number) : `/works/${work.id}`;
}

function Art({ work }: { work: WorkInfo }) {
  const episode = episodeOf(work);
  const picture = episode?.still ?? work.poster;
  const still = !!episode?.still;
  return (
    <span className={still ? "ord-art still" : "ord-art"}>
      {picture ? (
        <img src={picture.address} {...sized(picture, "auto, 88px")} alt="" loading="lazy" decoding="async" />
      ) : (
        <MissingArt
          icon={kindIcon(work.kind === "show" ? "shows" : "movies")}
          className={still ? "is-still" : undefined}
        />
      )}
    </span>
  );
}

export function OrderedList(props: {
  rows: Row[];
  /** A smart list: numbered, without Move or Remove. */
  fixed?: boolean;
  /** Its name, for the list's label. */
  label: string;
  onMove?: (key: string, to: number) => Promise<void>;
  onRemove?: (row: Row, at: number) => Promise<void>;
  /** Plays from a row; left out, the title opens its page. */
  onPlay?: (at: number) => void;
  /** Says something to screen readers only. */
  say: (text: string) => void;
  /** Which list this is, so its rows' heights are kept for coming back to it. */
  place?: string;
}) {
  const { t } = useTranslation("collections");
  const { rows } = props;
  const root = useRef<HTMLDivElement>(null);
  const focusNext = useRef<string | null>(null);
  const [shown, setShown] = useState<string | null>(null);
  const [drag, setDrag] = useState<{ key: string; order: string[] } | null>(null);
  // A drag ends wherever it does, its row still drawn or not: its end
  // goes to the row, drawn or gone; the mouse moving again says it ended.
  const dragging = drag !== null;
  useEffect(() => {
    if (!dragging) return;
    const end = () => setDrag(null);
    window.addEventListener("dragend", end);
    window.addEventListener("mousemove", end);
    return () => {
      window.removeEventListener("dragend", end);
      window.removeEventListener("mousemove", end);
    };
  }, [dragging]);
  const busy = useRef(false);
  const draggable = !props.fixed && !onTv();

  useEffect(() => {
    const selector = focusNext.current;
    if (!selector) return;
    focusNext.current = null;
    root.current?.querySelector<HTMLElement>(selector)?.focus();
  });

  const move = async (row: Row, at: number, by: number) => {
    const to = at + by;
    if (busy.current || to < 0 || to >= rows.length || !props.onMove) return;
    busy.current = true;
    try {
      focusNext.current = `[data-row="${row.key}"] [data-o="${by < 0 ? "up" : "down"}"]`;
      await props.onMove(row.key, to);
      props.say(t("ordered.moved", { at: count(to + 1), of: count(rows.length) }));
    } finally {
      busy.current = false;
    }
  };
  const remove = async (row: Row, at: number) => {
    if (busy.current || !props.onRemove) return;
    busy.current = true;
    const next = rows[at + 1] ?? rows[at - 1];
    focusNext.current = next ? `[data-row="${next.key}"] .ord-main` : null;
    try {
      await props.onRemove(row, at);
    } finally {
      busy.current = false;
    }
  };

  const dragStart = (event: DragEvent, row: Row) => {
    setDrag({ key: row.key, order: rows.map((r) => r.key) });
    event.currentTarget.addEventListener("dragend", () => setDrag(null), { once: true });
    event.dataTransfer.effectAllowed = "move";
    try {
      event.dataTransfer.setData("text/plain", row.key);
    } catch {
      // A browser that won't carry it still drags.
    }
  };
  const dragOver = (event: DragEvent, over: Row) => {
    if (!drag) return;
    event.preventDefault();
    if (over.key === drag.key) return;
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const before = event.clientY < box.top + box.height / 2;
    const order = drag.order.filter((key) => key !== drag.key);
    order.splice(order.indexOf(over.key) + (before ? 0 : 1), 0, drag.key);
    if (order.join() !== drag.order.join()) setDrag({ ...drag, order });
  };
  const drop = (event: DragEvent) => {
    if (!drag || !props.onMove) return;
    event.preventDefault();
    const { key, order } = drag;
    const to = order.indexOf(key);
    const from = rows.findIndex((r) => r.key === key);
    setDrag(null);
    if (to === from || to < 0) return;
    focusNext.current = `[data-row="${key}"] .ord-main`;
    void props.onMove(key, to).then(() => props.say(t("ordered.moved", { at: count(to + 1), of: count(rows.length) })));
  };
  const ordered = drag ? drag.order.map((key) => rows.find((r) => r.key === key)).filter((r): r is Row => !!r) : rows;

  return (
    <div ref={root}>
      <VirtualList
        as="ol"
        className={props.fixed ? "ord numbered" : "ord"}
        aria-label={props.label}
        onDragOver={(event) => drag && event.preventDefault()}
        onDrop={drop}
        items={ordered}
        itemKey={(row) => row.key}
        estimate={ROW_HEIGHT}
        place={props.place}
        keep={drag?.key}
      >
        {(row, index) => {
          // An episode is named with its show and number, as its line shows them.
          const name = episodeOf(row.work) ? `${row.work.title}, ${lineOf(row.work, t)}` : row.work.title;
          const at = rows.indexOf(row);
          const main = (
            <>
              <Art work={row.work} />
              <span className="ord-text">
                <strong>
                  <bdi>{row.work.title}</bdi>
                </strong>
                <small>{lineOf(row.work, t)}</small>
              </span>
            </>
          );
          return (
            <li
              className={["ord-row", drag?.key === row.key ? "dragging" : null, shown === row.key ? "show-ctl" : null]
                .filter(Boolean)
                .join(" ")}
              data-row={row.key}
              draggable={draggable}
              onDragStart={draggable ? (event) => dragStart(event, row) : undefined}
              onDragOver={draggable ? (event) => dragOver(event, row) : undefined}
              onDragEnd={() => setDrag(null)}
            >
              {!props.fixed && (
                <span className="ord-grip" aria-hidden="true" title={t("ordered.drag")}>
                  <Icon name="grip" />
                </span>
              )}
              <span className="ord-n" aria-hidden="true">
                {count(index + 1)}
              </span>
              {props.onPlay ? (
                <button
                  type="button"
                  className="ord-main"
                  aria-label={t("ordered.play", { title: name })}
                  onClick={() => props.onPlay?.(at)}
                >
                  {main}
                </button>
              ) : (
                <Link className="ord-main" to={pageOf(row.work)}>
                  {main}
                </Link>
              )}
              {!props.fixed && (
                <>
                  <button
                    type="button"
                    className="ord-menu"
                    aria-label={t("ordered.change", { title: name })}
                    aria-expanded={shown === row.key}
                    onClick={() => setShown(shown === row.key ? null : row.key)}
                  >
                    <Icon name="more" />
                  </button>
                  <span className="ord-ctl">
                    <button
                      type="button"
                      className="ord-btn"
                      data-o="up"
                      aria-label={t("ordered.moveUp", { title: name })}
                      title={t("ordered.moveUpShort")}
                      aria-disabled={index === 0 || undefined}
                      onClick={() => void move(row, at, -1)}
                    >
                      <Icon name="up" />
                    </button>
                    <button
                      type="button"
                      className="ord-btn"
                      data-o="down"
                      aria-label={t("ordered.moveDown", { title: name })}
                      title={t("ordered.moveDownShort")}
                      aria-disabled={index === rows.length - 1 || undefined}
                      onClick={() => void move(row, at, 1)}
                    >
                      <Icon name="down" />
                    </button>
                    {props.onRemove && (
                      <button
                        type="button"
                        className="ord-btn"
                        data-o="remove"
                        aria-label={t("ordered.remove", { title: name })}
                        title={t("ordered.removeShort")}
                        onClick={() => void remove(row, at)}
                      >
                        <Icon name="close" />
                      </button>
                    )}
                  </span>
                </>
              )}
            </li>
          );
        }}
      </VirtualList>
    </div>
  );
}
