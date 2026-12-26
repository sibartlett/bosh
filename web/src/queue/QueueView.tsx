// The queue's view (DESIGN.md#the-queue; mockups/web/queue.js): Now
// playing, Up next (the titles added by hand, which play first, each
// moved by dragging or by Move up and Move down, and removed, with Undo),
// then the source's next three, which play in order. Drawn the same in the
// player's panel (night) and in the cast menu (paper): `queue.css` draws
// the rows, each surface its colors.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type DragEvent } from "react";
import { useTranslation } from "react-i18next";
import { Failure } from "../api";
import { forNow, inTurn } from "../askedAs";
import { change as lists, refreshPlaylists } from "../collections/data";
import { PlaylistPicker } from "../collections/PlaylistPicker";
import { duration } from "../format";
import { onTv } from "../shell/tv";
import { directionOf, inDragOrder, NamesIn, NamesLine, UndoNote, useDragOrder, useMediaQuery } from "../ui";
import {
  change,
  entryLabel,
  entryPictures,
  episodeLine,
  queueKey,
  rowLine,
  rowTitle,
  type Entry,
  type Queue,
} from "./data";
import { QIcon } from "./icons";
import "./queue.css";

/** What a change said, at the view's top, and how to take it back. */
interface Note {
  text: string;
  undo?: () => Promise<Queue>;
}

/** At most this many changes a second go to the server (it refuses more than 10). */
const CHANGES_AT_ONCE = 9;
const PACE_MS = 1100;
/** At most this many titles go in one Add (the server's ADD_AT_MOST). */
const ADD_AT_ONCE = 100;

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** An Undo that went partway: why it stopped, and Undo again for the rest. */
class PartlyUndone extends Error {
  constructor(
    readonly why: unknown,
    readonly rest: () => Promise<Queue>,
  ) {
    super(why instanceof Error ? why.message : String(why));
  }
}

/** Whether a change was refused as the queue had changed, not as it's full or the session had switched profile. */
const changed = (error: unknown) => error instanceof Failure && error.code === "conflict";

/** Whether a change was refused for now, and made nothing: the queue's full, too many changes were sent at once, or the profile's limits can't be read. */
const refusedForNow = (error: unknown) =>
  error instanceof Failure &&
  (error.code === "queue_full" || error.details.why === "limits_unreadable" || error.status === 429);

/** An entry's still, the other picture failing that, else the empty frame. */
function Art({ entry }: { entry: Entry }) {
  const pictures = entryPictures(entry);
  const [tried, setTried] = useState(0);
  return (
    <span className="q-art">
      {tried < pictures.length && (
        <img src={pictures[tried]} alt="" loading="lazy" decoding="async" onError={() => setTried((n) => n + 1)} />
      )}
    </span>
  );
}

/** Where a title takes two lines, and who added it as many as it needs (queue.css). */
const TOUCH = "(pointer: coarse)";

/** A row's words: its title, its line, and who added it from another device. */
function Words({
  entry,
  ownDevice,
  line = rowLine(entry),
}: {
  entry: Entry;
  ownDevice?: string | null;
  line?: string;
}) {
  const { t } = useTranslation("queue");
  const by = entry.added_by?.device;
  const touch = useMediaQuery(TOUCH);
  return (
    <span className="q-text">
      <strong dir="auto">{rowTitle(entry)}</strong>
      {line && (
        <small>
          <NamesLine text={line} names={[entry.title]} />
        </small>
      )}
      {by && by !== ownDevice && (
        <small className="q-by">
          <NamesLine text={t("addedOn", { device: by })} names={[by]} wraps={touch} />
        </small>
      )}
    </span>
  );
}

export function QueueView(props: {
  queue: Queue;
  /** Its ids' start, so headings are unique per surface. */
  id: string;
  /** What plays now's line: the time left, Playing or Paused. */
  nowLine?: string | null;
  /** What plays now is an extra, which nothing follows. */
  alone?: boolean;
  /** The device whose queue this is, by the name the server gives it: its own additions aren't labeled. */
  ownDevice?: string | null;
  /** Plays an entry now; left out, the rows aren't buttons. */
  onPlay?: (entry: Entry) => void;
  /** Says something to screen readers only. */
  say: (text: string) => void;
  /** Drawn in the player, on night: its menus are too. */
  night?: boolean;
}) {
  const { t } = useTranslation(["queue", "collections"]);
  const [picking, setPicking] = useState(false);
  const pickFrom = useRef<HTMLButtonElement>(null);
  const { queue, id } = props;
  const client = useQueryClient();
  const touch = useMediaQuery(TOUCH);
  const root = useRef<HTMLDivElement>(null);
  const [note, setNote] = useState<Note | null>(null);
  const busy = useRef(false);
  // Where focus goes once the change is drawn.
  const focusNext = useRef<string | null>(null);
  // A row being dragged, and the order it would leave.
  const { drag, setDrag, start, over } = useDragOrder();
  // Let go over the list: its move is on its way, and the row stays where it was let go.
  const dropped = useRef(false);
  const readOnly = queue.held_by === "app";
  const draggable = !readOnly && !onTv();

  useEffect(() => {
    const selector = focusNext.current;
    if (!selector) return;
    focusNext.current = null;
    root.current?.querySelector<HTMLElement>(selector)?.focus({ preventScroll: false });
  });

  /** Keeps the answer, unless a newer one came meanwhile. */
  const keep = (answer: Queue) => {
    client.setQueryData<Queue>(queueKey(answer.session), (was) => (was && was.version > answer.version ? was : answer));
  };
  /** Sends a change; `then` says it and moves focus once it's answered. */
  const run = async (action: () => Promise<Queue>, then?: (answer: Queue) => void) => {
    if (busy.current) return;
    busy.current = true;
    try {
      const answer = await action();
      keep(answer);
      then?.(answer);
    } catch (error) {
      // Changed elsewhere meanwhile (an entry gone): shown as it is now.
      if (error instanceof PartlyUndone)
        setNote({
          text: changed(error.why) ? t("changedElsewhere") : error.message,
          undo: error.rest,
        });
      else if (changed(error)) setNote({ text: t("changedElsewhere") });
      else setNote({ text: error instanceof Error ? error.message : String(error) });
      void client.invalidateQueries({ queryKey: queueKey(queue.session) });
    } finally {
      busy.current = false;
    }
  };

  const session = queue.session;
  const entries = queue.next;
  const shown = inDragOrder(entries, drag, (entry) => entry.id);

  const remove = (entry: Entry, index: number) => {
    const { version } = queue;
    const place = { after: entries[index - 1]?.id ?? null, before: entries[index + 1]?.id ?? null };
    // Back where it was, in one step: all of it, or none. Refused for now, Undo stays.
    const undo = async (): Promise<Queue> => {
      try {
        return await change.putBack(session, [entry], version, place);
      } catch (error) {
        throw refusedForNow(error) ? new PartlyUndone(error, undo) : error;
      }
    };
    void run(
      () => change.remove(session, entry.id),
      (answer) => {
        const next = answer.next[index] ?? answer.next[index - 1];
        focusNext.current = next ? `[data-entry="${next.id}"] .q-main` : `#${id}-next`;
        setNote({
          text: t("removed", { title: entry.kind === "episode" ? episodeLine(entry) : entry.title }),
          undo,
        });
      },
    );
  };
  const move = (entry: Entry, index: number, by: -1 | 1) => {
    const order = entries.map((e) => e.id);
    if (index + by < 0 || index + by >= order.length) return;
    const after = by < 0 ? (order[index - 2] ?? null) : order[index + 1]!;
    void run(
      () => change.move(session, entry.id, after),
      () => {
        // Focus stays on the button pressed, now in its new row; the move is said only.
        focusNext.current = `[data-entry="${entry.id}"] [data-q="${by < 0 ? "up" : "down"}"]`;
        props.say(by < 0 ? t("movedUp") : t("movedDown"));
      },
    );
  };
  /**
   * Adds `taken`, taken out at `version`, back last, at most ADD_AT_ONCE a request; stopped partway, Undo stays for
   * the rest. Refused as another list took their list's place, only what was added by hand goes on.
   */
  const addBack = async (taken: Entry[], version: number): Promise<Queue> => {
    let answer: Queue | null = null;
    let tooLate: unknown = null;
    let sent = 0;
    let left = taken;
    const add = forNow(change.putBack);
    const step = async () => {
      if (!left.length) return;
      if (sent > 0 && sent % CHANGES_AT_ONCE === 0) await wait(PACE_MS);
      const after = left.slice(ADD_AT_ONCE);
      try {
        answer = await add(session, left.slice(0, ADD_AT_ONCE), version);
        left = after;
      } catch (error) {
        if (!changed(error)) throw error;
        tooLate = error;
        left = after.filter((entry) => !entry.from_list);
      }
      sent += 1;
    };
    try {
      await inTurn(Array.from({ length: Math.ceil(taken.length / ADD_AT_ONCE) }, () => step));
    } catch (error) {
      if (answer) keep(answer);
      const rest = left;
      throw new PartlyUndone(error, () => addBack(rest, version));
    }
    if (!answer && tooLate) throw tooLate;
    return answer ?? client.getQueryData<Queue>(queueKey(session)) ?? queue;
  };
  const clear = () => {
    const { next: was, version } = queue;
    void run(
      () => change.clear(session),
      () => {
        focusNext.current = `#${id}-next`;
        setNote({
          text: t("cleared"),
          // Added back as they were, at most ADD_AT_ONCE a request, as the server takes them.
          undo: () => addBack(was, version),
        });
      },
    );
  };
  const shuffle = () => {
    const was = entries.map((e) => e.id);
    void run(
      () => change.shuffle(session),
      () => {
        focusNext.current = `#${id}-shuffle`;
        setNote({
          text: t("shuffled"),
          // The order before, for the entries still here, each put after the
          // one before it; those added since stay after them.
          undo: async () => {
            let current = client.getQueryData<Queue>(queueKey(session)) ?? queue;
            let after: string | null = null;
            let sent = 0;
            const move = forNow(change.move);
            const here = was.filter((key) => current.next.some((e) => e.id === key));
            await inTurn(
              here.map((key) => async () => {
                // Gone since, played or removed elsewhere.
                if (!current.next.some((e) => e.id === key)) return;
                if (sent > 0 && sent % CHANGES_AT_ONCE === 0) await wait(PACE_MS);
                current = await move(session, key, after);
                sent += 1;
                after = key;
              }),
            );
            return current;
          },
        });
      },
    );
  };
  const undo = () => {
    const taken = note?.undo;
    if (!taken) return;
    void run(taken, () => {
      setNote(null);
      focusNext.current = `#${id}-next`;
      props.say(t("undone"));
    });
  };

  // Dragging a row, for a pointer (ui/dragOrder.ts); the buttons stay for keys and the remote.
  const drop = (event: DragEvent) => {
    if (!drag) return;
    event.preventDefault();
    const { key, order } = drag;
    dropped.current = true;
    const at = order.indexOf(key);
    const after = order[at - 1] ?? null;
    const was = entries.findIndex((e) => e.id === key);
    if ((entries[was - 1]?.id ?? null) === after) {
      setDrag(null);
      return;
    }
    void run(
      () => change.move(session, key, after),
      () => {
        focusNext.current = `[data-entry="${key}"] .q-main`;
        props.say(t("moved"));
      },
    ).finally(() => setDrag(null));
  };
  // Let go outside the list, or ended with Escape: the row goes back.
  const dragEnd = () => setDrag((was) => (was && !dropped.current ? null : was));
  const dragStart = (event: DragEvent, entry: Entry) => {
    dropped.current = false;
    start(
      event,
      entry.id,
      entries.map((e) => e.id),
    );
  };

  /** Save as a playlist: Up next as it is, named by the server ("Up next, Friday"); the queue stays. */
  const saveAsPlaylist = async () => {
    if (busy.current) return;
    busy.current = true;
    try {
      const made = await lists.saveQueue(session);
      void refreshPlaylists(client);
      setNote({ text: t("collections:queue.savedAs", { name: made.title }) });
    } catch (error) {
      setNote({ text: error instanceof Error ? error.message : String(error) });
    } finally {
      busy.current = false;
    }
  };

  const now = queue.now;
  const source = queue.source;
  const sourceNext = source?.next ?? [];
  const nothing = !entries.length && !sourceNext.length;
  return (
    <div ref={root} className="q-view">
      <UndoNote
        className="q-note"
        note={note && { text: note.text, undo: note.undo && undo }}
        undoClassName="q-link q-undo"
      />
      <div className="q-body">
        {now && (
          <section className="q-section" aria-labelledby={`${id}-now`}>
            <h3 id={`${id}-now`}>{t("nowPlaying")}</h3>
            <div className="q-row is-now">
              <Art entry={now} />
              <Words
                entry={now}
                line={
                  now.kind === "episode"
                    ? [rowLine(now), props.nowLine].filter(Boolean).join(" · ")
                    : (props.nowLine ?? rowLine(now))
                }
              />
              <button
                ref={pickFrom}
                type="button"
                className="q-btn q-add-pl"
                aria-label={t("collections:picker.for", { title: rowTitle(now) })}
                title={t("collections:queue.addToPlaylist")}
                aria-expanded={picking}
                onClick={() => setPicking(!picking)}
              >
                <QIcon name="playlistAdd" />
              </button>
              {picking && (
                <PlaylistPicker
                  work={now.work}
                  title={rowTitle(now)}
                  open
                  onClose={() => setPicking(false)}
                  trigger={pickFrom}
                  onNight={props.night}
                />
              )}
            </div>
          </section>
        )}
        <section className="q-section" aria-labelledby={`${id}-next`}>
          <div className="q-head">
            <h3 id={`${id}-next`} tabIndex={-1}>
              {t("upNext")}
              {entries.length > 0 && <span className="q-count">{entries.length}</span>}
            </h3>
            {!readOnly && entries.length > 1 && (
              <button type="button" id={`${id}-shuffle`} className="q-link" onClick={shuffle}>
                <QIcon name="shuffle" className="" />
                {t("shuffle")}
              </button>
            )}
            {entries.length > 1 && (
              <button type="button" className="q-link" onClick={() => void saveAsPlaylist()}>
                {t("collections:queue.saveAsPlaylist")}
              </button>
            )}
            {!readOnly && entries.length > 0 && (
              <button type="button" className="q-link" onClick={clear}>
                {t("clear")}
              </button>
            )}
          </div>
          {entries.length > 0 ? (
            <ol
              className="q-list"
              aria-labelledby={`${id}-next`}
              onDragOver={(event) => drag && event.preventDefault()}
              onDrop={drop}
            >
              {shown.map((entry, index) => {
                const label = entryLabel(entry);
                const at = entries.indexOf(entry);
                return (
                  <li
                    key={entry.id}
                    className={drag?.key === entry.id ? "q-row is-dragging" : "q-row"}
                    data-entry={entry.id}
                    draggable={draggable}
                    onDragStart={draggable ? (event) => dragStart(event, entry) : undefined}
                    onDragOver={draggable ? (event) => over(event, entry.id) : undefined}
                    onDragEnd={draggable ? dragEnd : undefined}
                  >
                    {!readOnly && (
                      <span className="q-grip" aria-hidden="true" title={t("drag")}>
                        <QIcon name="grip" />
                      </span>
                    )}
                    {props.onPlay && !readOnly ? (
                      <button
                        type="button"
                        className="q-main"
                        aria-label={t("playNow", { title: label })}
                        onClick={() => props.onPlay?.(entry)}
                      >
                        <Art entry={entry} />
                        <Words entry={entry} ownDevice={props.ownDevice} />
                      </button>
                    ) : (
                      <span className="q-main">
                        <Art entry={entry} />
                        <Words entry={entry} ownDevice={props.ownDevice} />
                      </span>
                    )}
                    {!readOnly && (
                      <span className="q-actions">
                        <button
                          type="button"
                          className="q-btn"
                          data-q="up"
                          aria-label={t("moveUp", { title: label })}
                          title={t("moveUpShort")}
                          aria-disabled={index === 0 || undefined}
                          onClick={() => index > 0 && move(entry, at, -1)}
                        >
                          <QIcon name="up" />
                        </button>
                        <button
                          type="button"
                          className="q-btn"
                          data-q="down"
                          aria-label={t("moveDown", { title: label })}
                          title={t("moveDownShort")}
                          aria-disabled={index === shown.length - 1 || undefined}
                          onClick={() => index < shown.length - 1 && move(entry, at, 1)}
                        >
                          <QIcon name="down" />
                        </button>
                        <button
                          type="button"
                          className="q-btn"
                          data-q="remove"
                          aria-label={t("remove", { title: label })}
                          title={t("removeShort")}
                          onClick={() => remove(entry, at)}
                        >
                          <QIcon name="remove" />
                        </button>
                      </span>
                    )}
                  </li>
                );
              })}
            </ol>
          ) : (
            <div className="q-empty">
              <span className="q-chip">
                <QIcon name="queue" />
              </span>
              <div>
                <p className="q-empty-title">{nothing ? t("nothingNext") : t("nothingAdded")}</p>
                <p>
                  {nothing && now ? `${t("whenEnds", { title: entryLabel(now) })} ` : ""}
                  {readOnly ? t("appHolds") : t("howToAdd")}
                </p>
              </div>
            </div>
          )}
        </section>
        {source && sourceNext.length > 0 && (
          <section className="q-section" aria-labelledby={`${id}-source`}>
            <h3 id={`${id}-source`}>{t("nextIn", { name: source.title })}</h3>
            <ol className="q-list is-source">
              {sourceNext.map((entry) => (
                <li key={entry.id} className="q-row is-source">
                  <Art entry={entry} />
                  <span className="q-text">
                    {entry.kind === "episode" ? (
                      <strong>
                        {touch ? (
                          <NamesIn
                            text={episodeLine(entry)}
                            names={directionOf(entry.title) === "rtl" ? [entry.title] : []}
                          />
                        ) : (
                          <NamesLine text={episodeLine(entry)} names={[entry.title]} />
                        )}
                      </strong>
                    ) : (
                      <strong dir="auto">{entry.title}</strong>
                    )}
                    {entry.duration_ms ? <small>{duration(entry.duration_ms)}</small> : null}
                  </span>
                </li>
              ))}
            </ol>
            {!props.alone && <p className="q-hint">{entries.length ? t("inOrderAfter") : t("inOrder")}</p>}
          </section>
        )}
        {props.alone && !nothing && <p className="q-hint">{t("afterExtra")}</p>}
      </div>
    </div>
  );
}
