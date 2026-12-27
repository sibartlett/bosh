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
import {
  Suspense,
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
import type { WorkSummary } from "../api";
import { Icon, Menu, LoadBoundary, Spinner, swallowClick, UndoNote, type IconName, type Note } from "../ui";
import { onTv } from "../shell/tv";
import { withWords } from "../i18n";
import { onDemand } from "../onDemand";
import { placeMenu, type Side } from "./placeMenu";
import "./collections.css";

/** How long a finger holds a card before its menu opens. */
const LONG_PRESS_MS = 500;

/** How long a menu's level takes to settle (its items load) before it holds its side. */
const SETTLE_MS = 400;

/** The page's own column, beside the sidebar, which a menu never covers. */
function pageColumn(): { left: number; right: number } {
  const box = document.getElementById("content")?.parentElement?.getBoundingClientRect();
  return box && box.right > box.left ? { left: box.left, right: box.right } : { left: 0, right: window.innerWidth };
}

/**
 * Where the menu sits, by placeMenu, measured again as the page scrolls or
 * the window or menu changes size. Drawn over the page (a portal), as a
 * shelf scrolls sideways and would clip it.
 */
function useSpot(
  anchor: RefObject<HTMLElement | null>,
  floating: RefObject<HTMLElement | null>,
  width: number,
  level: string,
): CSSProperties | undefined {
  const [spot, setSpot] = useState<CSSProperties>();
  const was = useRef<Side>(undefined);
  // The level showing, and when it opened: a moment after, it has settled
  // (its items loaded), and holds its side.
  const now = useRef(level);
  now.current = level;
  const opened = useRef<{ level: string; at: number }>(undefined);
  const last = useRef("");
  useLayoutEffect(() => {
    const place = () => {
      const more = anchor.current;
      if (!more) return;
      const panel = floating.current?.firstElementChild as HTMLElement | null | undefined;
      // Its whole height, borders too, however much it's let show.
      const height = panel ? panel.scrollHeight + panel.offsetHeight - panel.clientHeight : 0;
      const box = more.getBoundingClientRect();
      const card = more.parentElement?.getBoundingClientRect() ?? box;
      const row = more.parentElement?.classList.contains("pl-card") ?? false;
      if (opened.current?.level !== now.current) opened.current = { level: now.current, at: Date.now() };
      const placed = placeMenu({
        more: box,
        card,
        // A playlist's row is its own caption line; a card's is the ⋯'s.
        caption: row ? card.top : box.top,
        row,
        hold: Date.now() - opened.current.at > SETTLE_MS,
        width: floating.current?.offsetWidth || width,
        height,
        column: pageColumn(),
        view: { width: window.innerWidth, height: window.innerHeight },
        was: was.current,
        rtl: getComputedStyle(more).direction === "rtl",
      });
      was.current = placed.side;
      const next = {
        position: "fixed",
        left: placed.left,
        top: placed.top,
        bottom: placed.bottom,
        zIndex: 40,
        "--float-max": `${placed.max}px`,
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
  level = "",
  children,
}: {
  anchor: RefObject<HTMLElement | null>;
  width?: number;
  /** Which level of the menu shows: a new one may take a new side, if it doesn't fit whole. */
  level?: string;
  children: ReactNode;
}) {
  const floating = useRef<HTMLDivElement>(null);
  const spot = useSpot(anchor, floating, width, level);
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
  const held = useRef<{ timer: number; down: boolean; opened: boolean } | null>(null);
  const viaKey = useRef(false);
  const tv = onTv();
  useEffect(() => () => window.clearTimeout(held.current?.timer), []);
  if (tv) return <>{children({})}</>;
  const openHeld = () => {
    if (held.current?.opened) return;
    window.clearTimeout(held.current?.timer);
    if (held.current) held.current.opened = true;
    setOpen(true);
    // Letting go doesn't open the page too, nor press what the menu has put
    // under the finger. Some browsers ask for the menu only once it's let go.
    if (held.current?.down) swallowClick();
  };
  const letGo = () => {
    window.clearTimeout(held.current?.timer);
    if (held.current) held.current.down = false;
  };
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
      if (viaKey.current) {
        viaKey.current = false;
        setOpen(true);
      } else if (held.current?.opened || (event.nativeEvent as globalThis.PointerEvent).pointerType === "touch") {
        openHeld();
      } else return;
      event.preventDefault();
    },
    onPointerDown: (event) => {
      window.clearTimeout(held.current?.timer);
      held.current =
        event.pointerType === "touch"
          ? { timer: window.setTimeout(openHeld, LONG_PRESS_MS), down: true, opened: false }
          : null;
    },
    onPointerUp: letGo,
    onPointerCancel: letGo,
    onPointerMove: (event) => {
      if (event.pointerType === "touch" && (Math.abs(event.movementX) > 4 || Math.abs(event.movementY) > 4))
        window.clearTimeout(held.current?.timer);
    },
  };
  return (
    <div className={className}>
      {children(handlers)}
      <button
        ref={more}
        type="button"
        className="card-more"
        data-nav-skip=""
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
    <Floating anchor={props.more} level={level ?? ""}>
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
                  <span dir="auto">{props.title}</span>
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
export interface CardNote extends Note {
  arrange?: { to: string; label: string };
}

/** Under a card's menu: what its last item did. */
export function CardFoot({ note }: { note: CardNote | null }) {
  const navigate = useNavigate();
  return (
    <UndoNote className="card-note" note={note}>
      {note?.arrange && (
        <button type="button" className="link-button" onClick={() => void navigate(note.arrange?.to ?? "/")}>
          {note.arrange.label}
        </button>
      )}
    </UndoNote>
  );
}

const WorkMenu = onDemand(
  () => withWords(import("./WorkCardMenu"), ["collections", "player", "work"]),
  (m) => m.default,
);

/** Keep Escape and a press outside working while the menu loads, even if it fails. */
export function WorkCardMenu(props: CardMenuProps & { work: WorkSummary }) {
  const { t } = useTranslation("collections");
  const waiting = (content: ReactNode) => (
    <Floating anchor={props.more}>
      <Menu
        label={t("card.more", { title: props.work.title })}
        title={props.work.title}
        open
        onClose={props.onDone}
        trigger={props.more}
        className="more-menu card-menu"
      >
        {content}
      </Menu>
    </Floating>
  );
  return (
    <LoadBoundary what={t("card.moreShort")} wrapFailure={waiting}>
      <Suspense
        fallback={waiting(
          <span aria-busy="true" className="flex items-center gap-2">
            <Spinner />
            {t("card.loading")}
          </span>,
        )}
      >
        <WorkMenu {...props} />
      </Suspense>
    </LoadBoundary>
  );
}
