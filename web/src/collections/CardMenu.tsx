// A card's menu (DESIGN.md#adding-to-a-playlist): every poster in a shelf
// or grid has a ⋯ on its caption line, off the art (whose top corners are
// the badges'), shown on hover and focus, and always, larger, on a touch
// screen. It isn't a tab stop of its own, or a grid would have twice as
// many: the context-menu key or Shift+F10 on the card opens it, as a
// long-press does, and a screen reader reaches it as a button. It holds
// what the work's page's More does: Play next and Add to queue while
// something plays, Play or Resume, My List, Add to a playlist, and Mark
// as watched (left to the page on a limited profile's cards). A TV has
// none: OK opens the page, where More is.
import { useQueryClient } from "@tanstack/react-query";
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import type { Me, WorkSummary } from "../api";
import { listable, refreshList, setListed } from "../myList/myList";
import { usePlayWhere } from "../play";
import { QueueMenuItems, useQueueTarget } from "../queue/QueueMenuItems";
import { showQuery } from "../shows/progress";
import { Icon, Menu } from "../ui";
import { markWatched, refreshWatchState } from "../watchState";
import { mayBeLimited } from "./data";
import { PlaylistPicker } from "./PlaylistPicker";
import "./collections.css";

/** How long a finger holds a card before its menu opens. */
const LONG_PRESS_MS = 500;

/** Whether this is a TV's browser (shell/tv.ts), where cards have no menu. */
function onTv(): boolean {
  return typeof document !== "undefined" && document.documentElement.classList.contains("tv");
}

/**
 * Where a menu opened from a card sits: by the ⋯, kept inside the window.
 * Drawn over the page (a portal), as a shelf scrolls sideways and would
 * clip it.
 */
function useSpot(open: boolean, anchor: RefObject<HTMLElement | null>, width = 300): CSSProperties | undefined {
  const [spot, setSpot] = useState<CSSProperties>();
  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const box = anchor.current?.getBoundingClientRect();
      if (!box) return;
      const left = Math.max(12, Math.min(box.right - width, window.innerWidth - width - 12));
      const below = window.innerHeight - box.bottom;
      setSpot(
        below > 320 || below > box.top
          ? { position: "fixed", left, top: box.bottom + 4, zIndex: 40 }
          : { position: "fixed", left, bottom: window.innerHeight - box.top + 4, zIndex: 40 },
      );
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open, anchor, width]);
  return spot;
}

/** Over the page, by the ⋯. */
function Floating({ style, children }: { style: CSSProperties | undefined; children: ReactNode }) {
  return createPortal(
    <div className="card-float" style={style ?? { position: "fixed", visibility: "hidden" }}>
      {children}
    </div>,
    document.body,
  );
}

/**
 * The card and its ⋯: the link (`card`), a long-press or the context-menu
 * key on it opening the menu, and the ⋯ beside its caption.
 */
export function CardWithMenu({
  work,
  children,
  label,
}: {
  work: WorkSummary;
  label: string;
  children: (handlers: CardHandlers) => ReactNode;
}) {
  const { t } = useTranslation("collections");
  const [open, setOpen] = useState<"menu" | "picker" | null>(null);
  const link = useRef<HTMLAnchorElement>(null);
  const more = useRef<HTMLButtonElement>(null);
  const held = useRef<{ timer: number; opened: boolean } | null>(null);
  const viaKey = useRef(false);
  const tv = onTv();
  useEffect(() => () => window.clearTimeout(held.current?.timer), []);
  if (tv) return <>{children({})}</>;
  const handlers: CardHandlers = {
    ref: link,
    onKeyDown: (event) => {
      if (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey)) {
        event.preventDefault();
        viaKey.current = true;
        setOpen("menu");
      }
    },
    onContextMenu: (event) => {
      // The context-menu key, or a long-press: this card's menu. A mouse's
      // right button keeps the browser's own (open in a new tab).
      if (
        viaKey.current ||
        held.current?.opened ||
        (event.nativeEvent as globalThis.PointerEvent).pointerType === "touch"
      ) {
        event.preventDefault();
        viaKey.current = false;
        setOpen("menu");
      }
    },
    onPointerDown: (event) => {
      if (event.pointerType !== "touch") return;
      window.clearTimeout(held.current?.timer);
      const timer = window.setTimeout(() => {
        if (held.current) held.current.opened = true;
        setOpen("menu");
      }, LONG_PRESS_MS);
      held.current = { timer, opened: false };
    },
    onPointerUp: () => window.clearTimeout(held.current?.timer),
    onPointerCancel: () => window.clearTimeout(held.current?.timer),
    onPointerMove: (event) => {
      if (event.pointerType === "touch" && (Math.abs(event.movementX) > 4 || Math.abs(event.movementY) > 4))
        window.clearTimeout(held.current?.timer);
    },
    onClick: (event) => {
      // The press that opened the menu doesn't open the page too.
      if (held.current?.opened) {
        event.preventDefault();
        held.current = null;
      }
    },
  };
  return (
    <div className="card">
      {children(handlers)}
      <button
        ref={more}
        type="button"
        className="card-more"
        tabIndex={-1}
        aria-label={t("card.more", { title: label })}
        aria-haspopup="dialog"
        aria-expanded={open !== null}
        title={t("card.moreShort")}
        onClick={() => setOpen(open ? null : "menu")}
      >
        <Icon name="more" />
      </button>
      {open === "menu" && (
        <CardMenuPanel
          work={work}
          anchor={more}
          back={link}
          onClose={() => setOpen(null)}
          onPicker={() => setOpen("picker")}
        />
      )}
      {open === "picker" && <CardPicker work={work} anchor={more} back={link} onClose={() => setOpen(null)} />}
    </div>
  );
}

/** What the card's link takes, for its menu. */
export interface CardHandlers {
  ref?: RefObject<HTMLAnchorElement | null>;
  onKeyDown?: (event: KeyboardEvent<HTMLAnchorElement>) => void;
  onContextMenu?: (event: MouseEvent<HTMLAnchorElement>) => void;
  onPointerDown?: (event: PointerEvent<HTMLAnchorElement>) => void;
  onPointerUp?: () => void;
  onPointerCancel?: () => void;
  onPointerMove?: (event: PointerEvent<HTMLAnchorElement>) => void;
  onClick?: (event: MouseEvent<HTMLAnchorElement>) => void;
}

function CardPicker({
  work,
  anchor,
  back,
  onClose,
}: {
  work: WorkSummary;
  anchor: RefObject<HTMLElement | null>;
  back: RefObject<HTMLElement | null>;
  onClose: () => void;
}) {
  const spot = useSpot(true, anchor, 360);
  return (
    <Floating style={spot}>
      <PlaylistPicker work={work.id} title={work.title} open onClose={onClose} trigger={back} className="card-menu" />
    </Floating>
  );
}

function CardMenuPanel(props: {
  work: WorkSummary;
  anchor: RefObject<HTMLElement | null>;
  /** Where focus goes back to: the card. */
  back: RefObject<HTMLElement | null>;
  onClose: () => void;
  onPicker: () => void;
}) {
  const { work } = props;
  const { t } = useTranslation(["collections", "work", "myList", "player"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const me = client.getQueryData<Me>(["me"]);
  const spot = useSpot(true, props.anchor);
  const target = useQueueTarget();
  const playable = work.kind === "movie" || work.kind === "episode";
  const queueable = target && playable && work.available;
  const { start, status } = usePlayWhere({ work: work.id, title: work.title, available: work.available, sayWhy: true });
  const [note, setNote] = useState<{ text: string; undo?: () => void } | null>(null);
  const listed = work.in_my_list === true;
  const close = () => {
    props.onClose();
    props.back.current?.focus();
  };
  const done = (text: string, undo?: () => void) => setNote({ text, ...(undo ? { undo } : {}) });
  const play = async () => {
    if (playable) {
      start(work.resume ? undefined : 0);
      return;
    }
    // A show plays on from the profile's next episode.
    try {
      const show = await client.fetchQuery(showQuery(work.id));
      const next = show.next;
      if (!next) return done(t("collections:card.nothingNext"));
      close();
      void navigate(`/play/${next.id}`, { state: { title: work.title, resume: true } });
    } catch (error) {
      done((error as Error).message);
    }
  };
  const toggleList = async () => {
    try {
      const state = await setListed(work.id, !listed);
      void refreshList(client, work.id);
      done(
        state.listed
          ? t("collections:card.listed", { title: work.title })
          : t("collections:card.unlisted", { title: work.title }),
      );
    } catch (error) {
      done((error as Error).message);
    }
  };
  const mark = async () => {
    try {
      const state = await markWatched(work.id, { watched: !work.watched });
      void refreshWatchState(client, work.id);
      done(state.watched ? t("work:mark.watched") : t("work:mark.unwatched"), () => {
        void markWatched(work.id, { watched: state.was_watched, restore: state.undo }).then(
          () => {
            void refreshWatchState(client, work.id);
            done(t("work:mark.undone"));
          },
          (error: Error) => done(error.message),
        );
      });
    } catch (error) {
      done((error as Error).message);
    }
  };
  return (
    <Floating style={spot}>
      <Menu
        label={t("collections:card.menuFor", { title: work.title })}
        title={work.title}
        open
        onClose={props.onClose}
        trigger={props.back}
        className="more-menu card-menu"
      >
        {queueable && (
          <QueueMenuItems
            target={target}
            work={work.id}
            title={work.title}
            onPick={() => undefined}
            onAdded={(added) =>
              done(
                added.message,
                () =>
                  void added.undo().then(
                    (said) => done(said),
                    (error: Error) => done(error.message),
                  ),
              )
            }
            onProblem={(message) => done(message)}
          />
        )}
        <button type="button" onClick={() => void play()}>
          <Icon name="play" />
          <span>{work.resume ? t("player:play.resume") : t("player:play.play")}</span>
        </button>
        {listable(work.kind) && (
          <button type="button" aria-pressed={listed} onClick={() => void toggleList()}>
            <Icon name={listed ? "check" : "myList"} />
            <span>{listed ? t("myList:inList") : t("myList:addToList")}</span>
          </button>
        )}
        <button type="button" onClick={props.onPicker}>
          <Icon name="playlist" />
          <span>{t("collections:picker.title")}</span>
        </button>
        {!mayBeLimited(me) && (
          <button type="button" onClick={() => void mark()}>
            <Icon name={work.watched ? "minus" : "check"} />
            <span>{work.watched ? t("work:more.markUnwatched") : t("work:more.markWatched")}</span>
          </button>
        )}
        <p className="card-note" role="status">
          {note?.text}
          {note?.undo && (
            <button type="button" className="link-button" onClick={note.undo}>
              {t("work:undo")}
            </button>
          )}
        </p>
        {status}
      </Menu>
    </Floating>
  );
}
