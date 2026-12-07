// A card's menu (DESIGN.md#adding-to-a-playlist › From a card): every
// film's, show's, collection's and box set's card in a shelf or grid, and
// every playlist's row, has a ⋯, for everyone. On a card it sits on the
// caption line, off the art (whose top corners are the badges'), shown on
// hover and focus, and always, larger, on a touch screen; on a playlist's
// row, at its end. It isn't a tab stop of its own, or a grid would have
// twice as many: the context-menu key or Shift+F10 on the card opens it,
// as a long-press does, and a screen reader reaches it as a button.
// Backing out returns focus to it.
//
// A card's ⋯ holds what its page's More holds, with the administrators'
// items behind Manage, but for Change the order, which needs the page.
// Rate and Manage open a second level inside the menu, with a back step
// named for the card (Escape too). Manage's dialogs open over the grid,
// and the card changes in place. A TV has none: OK opens the page, where
// More is.
import { useQuery, useQueryClient } from "@tanstack/react-query";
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
import { api, call, workQuery, type Me, type WorkSummary } from "../api";
import { refreshList, setListed, starShort, starWords } from "../myList/myList";
import { RatingStars, useRatingWriter } from "../myList/actions";
import { usePlayWhere } from "../play";
import { QueueMenuItems, useQueueTarget } from "../queue/QueueMenuItems";
import { markEpisodes, showQuery } from "../shows/progress";
import { announce, Icon, Menu, type IconName } from "../ui";
import { useWaiting } from "../waiting";
import { markWatched, refreshWatchState } from "../watchState";
import { WorkManageDialog } from "../work";
import { mayBeLimited } from "./data";
import { useWorkListItems } from "./WorkItems";
import "./collections.css";

/** How long a finger holds a card before its menu opens. */
const LONG_PRESS_MS = 500;

/** Whether this is a TV's browser (shell/tv.ts), where cards have no menu. */
function onTv(): boolean {
  return typeof document !== "undefined" && document.documentElement.classList.contains("tv");
}

/** The least room below the ⋯ that a menu opens into, scrolling within it, before it opens above instead. */
const ROOM_BELOW = 280;

/** The least height a menu has to scroll within, though the ⋯ has scrolled near the window's edge. */
const LEAST = 160;

/** The page's own column, beside the sidebar, which a menu never covers. */
function pageColumn(): { left: number; right: number } {
  const box = document.getElementById("content")?.parentElement?.getBoundingClientRect();
  return box && box.right > box.left ? { left: box.left, right: box.right } : { left: 0, right: window.innerWidth };
}

/**
 * Where a menu opened from a card sits (DESIGN.md#adding-to-a-playlist ›
 * From a card): under the ⋯ on the caption line, its end at the ⋯'s end,
 * kept inside the page's column beside the sidebar. It opens above the ⋯
 * only when there's too little room below, and then grows up from the
 * caption line rather than over the poster below it. Either way it
 * scrolls within the room it has. The side it opens on is chosen once,
 * so a second level, a different height, stays where the first was.
 * Drawn over the page (a portal), as a shelf scrolls sideways and would
 * clip it.
 */
function useSpot(
  anchor: RefObject<HTMLElement | null>,
  floating: RefObject<HTMLElement | null>,
  width: number,
): CSSProperties | undefined {
  const [spot, setSpot] = useState<CSSProperties>();
  const down = useRef<boolean | null>(null);
  const last = useRef("");
  useLayoutEffect(() => {
    const place = () => {
      const box = anchor.current?.getBoundingClientRect();
      if (!box) return;
      const panel = floating.current?.firstElementChild as HTMLElement | null | undefined;
      // Its whole height, borders too, however much it's let show.
      const height = panel ? panel.scrollHeight + panel.offsetHeight - panel.clientHeight : 0;
      const wide = floating.current?.offsetWidth || width;
      const room = window.innerHeight;
      const below = room - box.bottom - 16;
      const above = box.top - 16;
      down.current ??= below >= ROOM_BELOW || (height <= below && below >= above);
      const column = pageColumn();
      const rtl = getComputedStyle(anchor.current ?? document.body).direction === "rtl";
      const start = Math.max(12, column.left + 12);
      const end = Math.min(window.innerWidth, column.right) - wide - 12;
      const left = Math.max(Math.min(start, end), Math.min(Math.max(rtl ? box.left : box.right - wide, start), end));
      // Kept inside the window, with room to scroll, however the page has moved since.
      const tall = Math.max(down.current ? below : above, LEAST);
      const next = down.current
        ? {
            position: "fixed",
            left,
            top: Math.min(box.bottom + 4, room - 12 - tall),
            zIndex: 40,
            "--float-max": `${tall}px`,
          }
        : {
            position: "fixed",
            left,
            bottom: Math.min(room - box.top + 4, room - 12 - tall),
            zIndex: 40,
            "--float-max": `${tall}px`,
          };
      const said = JSON.stringify(next);
      if (said === last.current) return;
      last.current = said;
      setSpot(next as CSSProperties);
    };
    place();
    // The page scrolling moves the ⋯; the menu's own scrolling doesn't.
    const scrolled = (event: Event) => {
      if (!floating.current?.contains(event.target as Node)) place();
    };
    const sized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(place);
    if (floating.current) sized?.observe(floating.current);
    window.addEventListener("resize", place);
    window.addEventListener("scroll", scrolled, true);
    return () => {
      sized?.disconnect();
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", scrolled, true);
    };
  }, [anchor, floating, width]);
  return spot;
}

/** Over the page, by the ⋯. Unplaced, it's see-through rather than hidden, so focus can go into it at once. */
export function Floating({
  anchor,
  width = 300,
  children,
}: {
  anchor: RefObject<HTMLElement | null>;
  width?: number;
  children: ReactNode;
}) {
  const floating = useRef<HTMLDivElement>(null);
  const spot = useSpot(anchor, floating, width);
  return createPortal(
    <div ref={floating} className="card-float" style={spot ?? { position: "fixed", top: 0, left: 0, opacity: 0 }}>
      {children}
    </div>,
    document.body,
  );
}

/** What a card's menu is given: its ⋯, where focus goes back to, and what to call once it's all closed. */
export interface CardMenuProps {
  more: RefObject<HTMLButtonElement | null>;
  /** The menu, its picker or its dialog has closed. */
  onDone: () => void;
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

/**
 * The card and its ⋯: the link (`card`), a long-press or the context-menu
 * key on it opening the menu, and the ⋯ beside its caption. `menu` draws
 * the menu, and whatever it opens, while it's open.
 */
export function CardWithMenu({
  label,
  children,
  menu,
  className = "card",
}: {
  label: string;
  children: (handlers: CardHandlers) => ReactNode;
  menu: (props: CardMenuProps) => ReactNode;
  className?: string;
}) {
  const { t } = useTranslation("collections");
  const [open, setOpen] = useState(false);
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
        setOpen(true);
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
        setOpen(true);
      }
    },
    onPointerDown: (event) => {
      if (event.pointerType !== "touch") return;
      window.clearTimeout(held.current?.timer);
      const timer = window.setTimeout(() => {
        if (held.current) held.current.opened = true;
        setOpen(true);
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
    <div className={className}>
      {children(handlers)}
      <button
        ref={more}
        type="button"
        className="card-more"
        tabIndex={-1}
        aria-label={t("card.more", { title: label })}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={t("card.moreShort")}
        onClick={() => setOpen(!open)}
      >
        <Icon name="more" />
      </button>
      {open && menu({ more, onDone: () => setOpen(false) })}
    </div>
  );
}

type Level = "rate" | "manage";

/** An item that opens a second level: Rate or Manage, ending in a chevron. */
export function LevelItem({
  level,
  go,
  icon,
  disabled,
  children,
}: {
  level: Level;
  go: (level: Level) => void;
  icon: IconName;
  disabled?: boolean;
  children: ReactNode;
}) {
  return (
    <button type="button" data-card-level={level} disabled={disabled} onClick={() => go(level)}>
      <Icon name={icon} />
      <span>{children}</span>
      <Icon name="right" className="menu-chev" />
    </button>
  );
}

/**
 * The menu by the ⋯: `items` its first level (given what opens Rate),
 * `manage` the administrators' items behind Manage, after a rule, and
 * `rate` the stars of the Rate level (given what steps back). `foot` says
 * what the last item did.
 */
export function CardMenu(props: {
  title: string;
  more: RefObject<HTMLElement | null>;
  onClose: () => void;
  items: (go: (level: Level) => void) => ReactNode;
  manage?: ReactNode;
  rate?: (back: () => void) => ReactNode;
  foot?: ReactNode;
}) {
  const { t } = useTranslation(["collections", "myList", "ui"]);
  const [level, setLevel] = useState<Level | null>(null);
  const from = useRef<Level | null>(null);
  const inner = useRef<HTMLDivElement>(null);
  const go = (to: Level) => {
    from.current = null;
    setLevel(to);
  };
  const back = () => {
    from.current = level;
    setLevel(null);
  };
  // Into a level, its first item (the stars take it themselves); back, the item that opened it.
  useEffect(() => {
    const box = inner.current;
    if (!box) return;
    const next = level
      ? box.querySelector<HTMLElement>("[data-autofocus], .card-level a[href], .card-level button:not(:disabled)")
      : from.current
        ? box.querySelector<HTMLElement>(`[data-card-level="${from.current}"]`)
        : null;
    next?.focus();
  }, [level]);
  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    // Escape in a level steps back, as its back step does.
    if (event.key !== "Escape" || !level) return;
    event.preventDefault();
    event.stopPropagation();
    back();
  };
  const label =
    level === "rate"
      ? t("myList:rating.for", { title: props.title })
      : level === "manage"
        ? t("collections:card.manageFor", { title: props.title })
        : t("collections:card.menuFor", { title: props.title });
  return (
    <Floating anchor={props.more}>
      <Menu
        label={label}
        title={level ? undefined : props.title}
        open
        onClose={props.onClose}
        trigger={props.more}
        className="more-menu card-menu"
      >
        <div ref={inner} className="contents" onKeyDown={keys}>
          {level ? (
            <>
              <div className="menu-top">
                <button
                  type="button"
                  className="menu-back"
                  aria-label={t("collections:card.backTo", { title: props.title })}
                  onClick={back}
                >
                  <Icon name="left" />
                  <span>
                    <bdi>{props.title}</bdi>
                  </span>
                </button>
                <button
                  type="button"
                  className="menu-done min-h-11 min-w-11 cursor-pointer rounded-md px-2 text-sm font-semibold text-primary-strong wide:hidden"
                  onClick={() => {
                    props.onClose();
                    props.more.current?.focus();
                  }}
                >
                  {t("ui:menu.done")}
                </button>
              </div>
              <div className="card-level contents">
                <p className="menu-head">{level === "rate" ? t("myList:rating.name") : t("collections:card.manage")}</p>
                {level === "rate" ? props.rate?.(back) : props.manage}
              </div>
            </>
          ) : (
            <>
              {props.items(go)}
              {props.manage && (
                <>
                  <hr className="menu-rule" />
                  <LevelItem level="manage" go={go} icon="pencil">
                    {t("collections:card.manage")}
                  </LevelItem>
                </>
              )}
            </>
          )}
          {props.foot}
        </div>
      </Menu>
    </Floating>
  );
}

/** What a card's last action said, with Undo, and where to arrange the rows. */
export interface CardNote {
  text: string;
  undo?: () => void;
  arrange?: { to: string; label: string };
}

/** Under a card's menu: what its last item did. */
export function CardFoot({ note }: { note: CardNote | null }) {
  const { t } = useTranslation("work");
  const navigate = useNavigate();
  return (
    <p className="card-note" role="status">
      {note?.text}
      {note?.undo && (
        <button type="button" className="link-button" onClick={note.undo}>
          {t("undo")}
        </button>
      )}
      {note?.arrange && (
        <button type="button" className="link-button" onClick={() => void navigate(note.arrange?.to ?? "/")}>
          {note.arrange.label}
        </button>
      )}
    </p>
  );
}

/**
 * Where focus goes once a card has left its grid: the card now in its
 * place, else the one before; with none left, `fallbacks` in turn (Clear
 * the search, the empty state's action), else the page's heading.
 */
export function focusAfterLeaving(grid: Element | null, at: number, fallbacks: string[]) {
  const page = grid?.closest("main") ?? document.querySelector("main") ?? document.body;
  const cards = grid?.isConnected ? [...grid.querySelectorAll<HTMLElement>(".card > a")] : [];
  const next = cards[Math.min(at, cards.length - 1)];
  if (next) return next.focus();
  for (const selector of fallbacks) {
    const found = page.querySelector<HTMLElement>(selector);
    if (found) return found.focus();
  }
  const heading = page.querySelector<HTMLElement>("h1, h2");
  if (heading) {
    heading.tabIndex = -1;
    heading.focus();
  }
}

/* ---- A film's or a show's card ---- */

type WorkDialog = "fix" | "edit" | "art";

/**
 * A film's or a show's menu, as its page's More: Play next and Add to
 * queue while something plays, Play or Resume, My List, Rate, Add to a
 * playlist (and Add to a collection for administrators), Mark as watched
 * (Mark all as watched for a show; left to the page on a limited
 * profile's cards), then Manage: Fix the match, Edit details, Choose
 * artwork and Scan its folder. A placeholder's (titled as its files'
 * names say) has Play and My List; its Manage, Choose the match while it
 * waits, and Scan its folder.
 */
export function WorkCardMenu({ work, more, onDone }: CardMenuProps & { work: WorkSummary }) {
  const { t } = useTranslation(["collections", "work", "myList", "player", "shows"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const me = client.getQueryData<Me>(["me"]);
  const admin = !!me && me.profile.role !== "member";
  const unidentified = work.origin === "unidentified";
  const known = useWaiting(admin)(work.id);
  const waiting = unidentified && known === true;
  // Its page's details: its rating, its match and its library.
  const detail = useQuery(workQuery(work.id));
  const [view, setView] = useState<"menu" | WorkDialog>("menu");
  const [note, setNote] = useState<CardNote | null>(null);
  // The latest Manage item or Rate waiting for its details; none once the menu has gone.
  const asked = useRef(0);
  useEffect(() => () => void (asked.current = -1), []);
  const target = useQueueTarget();
  const show = work.kind === "show";
  const playable = work.kind === "movie" || work.kind === "episode";
  const queueable = !unidentified && target && playable && work.available;
  const { start, status } = usePlayWhere({ work: work.id, title: work.title, available: work.available, sayWhy: true });
  const lists = useWorkListItems({
    work: { id: work.id, title: work.title, library: detail.data?.library ?? null },
    admin,
    trigger: more,
    menuOpen: view === "menu",
    className: "card-menu",
    onPickerClosed: onDone,
  });
  const writer = useRatingWriter(work.id, (message) => setNote({ text: message }));
  const pending = writer.pending();
  const rating = (pending === undefined ? detail.data?.rating : pending) ?? 0;
  const listed = (detail.data?.in_my_list ?? work.in_my_list) === true;
  const tmdb = detail.data?.ids.find((id) => id.provider === "tmdb")?.value;
  const close = () => {
    onDone();
    // Once the dialog has gone: while it's open, the page under it can't take focus.
    setTimeout(() => more.current?.focus(), 0);
  };
  const said = (text: string, undo?: () => void) => setNote({ text, ...(undo ? { undo } : {}) });
  const play = async () => {
    if (playable) {
      start(work.resume ? undefined : 0);
      return;
    }
    // A show plays on from the profile's next episode.
    try {
      const next = (await client.fetchQuery(showQuery(work.id))).next;
      if (!next) return said(t("collections:card.nothingNext"));
      onDone();
      void navigate(`/play/${next.id}`, { state: { title: work.title, resume: true } });
    } catch (error) {
      said((error as Error).message);
    }
  };
  const toggleList = async () => {
    try {
      const state = await setListed(work.id, !listed);
      void refreshList(client, work.id, state.listed);
      said(
        state.listed
          ? t("collections:card.listed", { title: work.title })
          : t("collections:card.unlisted", { title: work.title }),
      );
    } catch (error) {
      said((error as Error).message);
    }
  };
  const mark = async () => {
    try {
      if (show) {
        const watched = !work.watched;
        const undo = await markEpisodes(client, work.id, "show", watched);
        said(watched ? t("shows:mark.allWatched") : t("shows:mark.allUnwatched"), () => {
          void undo().then(
            () => said(t("work:mark.undone")),
            (error: Error) => said(error.message),
          );
        });
        return;
      }
      const state = await markWatched(work.id, { watched: !work.watched });
      void refreshWatchState(client, work.id);
      said(state.watched ? t("work:mark.watched") : t("work:mark.unwatched"), () => {
        void markWatched(work.id, { watched: state.was_watched, restore: state.undo }).then(
          () => {
            void refreshWatchState(client, work.id);
            said(t("work:mark.undone"));
          },
          (error: Error) => said(error.message),
        );
      });
    } catch (error) {
      said((error as Error).message);
    }
  };
  const scan = async () => {
    try {
      await call(api.POST("/api/v1/works/{id}/scan", { params: { path: { id: work.id } } }));
      said(t("work:more.scanning"));
    } catch (error) {
      said((error as Error).message);
    }
  };
  if (lists.picking)
    return (
      <Floating anchor={more} width={360}>
        {lists.pickers}
      </Floating>
    );
  if (view !== "menu")
    return detail.data ? (
      <WorkManageDialog work={detail.data} which={view} onClose={close} onDone={(flash) => announce(flash.title)} />
    ) : null;
  // Its details are asked for as the menu opens; what's chosen before they're in waits for
  // them, the latest choice only, and none once the menu has gone.
  const once = (then: () => void) => {
    if (detail.data) return then();
    const mine = ++asked.current;
    said(t("collections:card.loading"));
    void client.fetchQuery(workQuery(work.id)).then(
      () => {
        if (asked.current !== mine) return;
        setNote(null);
        then();
      },
      (error: Error) => asked.current === mine && said(error.message),
    );
  };
  const dialog = (which: WorkDialog) => () => once(() => setView(which));
  const matchItem = (
    <button type="button" onClick={dialog("fix")}>
      <Icon name="match" />
      <span>
        {tmdb ? t("work:more.fixMatch") : t("work:more.chooseMatch")}
        <small>{tmdb ? t("work:more.matchedTo", { id: tmdb }) : t("work:more.notMatched")}</small>
      </span>
    </button>
  );
  const scanItem = (
    <button type="button" onClick={() => void scan()}>
      <Icon name="scan" />
      <span>
        {t("work:more.scan")}
        <small>{t("work:more.scanHint")}</small>
      </span>
    </button>
  );
  const manage = !admin ? undefined : unidentified ? (
    <>
      {waiting && matchItem}
      {scanItem}
    </>
  ) : (
    <>
      {matchItem}
      <button type="button" onClick={dialog("edit")}>
        <Icon name="pencil" />
        <span>
          {t("work:edit.title")}
          <small>{t("work:more.editHint")}</small>
        </span>
      </button>
      <button type="button" onClick={dialog("art")}>
        <Icon name="image" />
        <span>
          {t("work:art.title")}
          <small>{t("work:more.artHint")}</small>
        </span>
      </button>
      {scanItem}
    </>
  );
  return (
    <CardMenu
      title={work.title}
      more={more}
      onClose={onDone}
      manage={manage}
      rate={(back) => (
        <RatingStars rating={rating} rate={(to) => writer.write(to > 0 ? to : null)} onChosen={back} autoFocus />
      )}
      foot={
        <>
          <CardFoot note={note} />
          {status}
        </>
      }
      items={(go) => (
        <>
          {queueable && (
            <QueueMenuItems
              target={target}
              work={work.id}
              title={work.title}
              onPick={() => undefined}
              onAdded={(added) =>
                said(
                  added.message,
                  () =>
                    void added.undo().then(
                      (words) => said(words),
                      (error: Error) => said(error.message),
                    ),
                )
              }
              onProblem={(message) => said(message)}
            />
          )}
          <button type="button" onClick={() => void play()}>
            <Icon name="play" />
            <span>{work.resume ? t("player:play.resume") : t("player:play.play")}</span>
          </button>
          {work.listable && (
            <button type="button" aria-pressed={listed} onClick={() => void toggleList()}>
              <Icon name={listed ? "check" : "myList"} />
              <span>{listed ? t("myList:inList") : t("myList:addToList")}</span>
            </button>
          )}
          {!unidentified && (
            <>
              <LevelItem level="rate" go={(to) => once(() => go(to))} icon="star">
                {rating ? (
                  <>
                    {t("collections:card.rated", { value: starShort(rating) })}
                    <small>{starWords(rating)}</small>
                  </>
                ) : (
                  t("myList:rating.rate")
                )}
              </LevelItem>
              {lists.items(() => undefined)}
              {!mayBeLimited(me) && (!show || (work.seasons ?? 1) > 0) && (
                <button type="button" onClick={() => void mark()}>
                  <Icon name={work.watched ? "minus" : "check"} />
                  <span>
                    {show
                      ? work.watched
                        ? t("shows:mark.allAsUnwatched")
                        : t("shows:mark.allAsWatched")
                      : work.watched
                        ? t("work:more.markUnwatched")
                        : t("work:more.markWatched")}
                  </span>
                </button>
              )}
            </>
          )}
        </>
      )}
    />
  );
}
