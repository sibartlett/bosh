// The browsing pieces (DESIGN.md#poster, #shelf-and-grid): posters and
// the rows and grids they sit in, and skeletons in their shapes.
import { Children, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useQueryClient } from "@tanstack/react-query";
import { isAdmin, type Me, type WorkSummary } from "./api";
import { t } from "./i18n";
import { useWaiting } from "./waiting";
import { useOpenRequest } from "./requests/data";
import { CardBar, RequestLine } from "./requests/Request";
import { CardWithMenu, WorkCardMenu, type CardHandlers } from "./collections/CardMenu";
import { cardSizes, cardWidths, srcSet } from "./pictures";
import { BareButton, cx, Icon, type IconName, kindIcon, Skeleton, Unseen, VirtualList } from "./ui";

/** How often a page asks again while a library it shows is scanned. */
export const fillEvery = 5000;

/** The library kind a work's kind belongs to, for its missing art's icon. */
export function libraryKindOf(kind: string): string {
  const kinds: Record<string, string> = {
    movie: "movies",
    show: "shows",
    artist: "music",
    book: "audiobooks",
    podcast: "podcasts",
    video_group: "videos",
  };
  return kinds[kind] ?? kind;
}

/**
 * Missing art (DESIGN.md#poster), one family everywhere: a poster or a
 * still a work hasn't got, and an empty collection's or playlist's cover.
 * The theme's forest taken toward night, a fine grain and a low glow; the
 * kind's icon small and faint, or none for an empty collection.
 */
export function MissingArt({ icon, className }: { icon?: IconName; className?: string }) {
  return (
    <span className={["missing-art", className].filter(Boolean).join(" ")} aria-hidden="true">
      <span className="missing-glow" />
      <span className="missing-grain" />
      {icon && <Icon name={icon} className="missing-icon" />}
    </span>
  );
}

/** How far through a work the profile is, 0 to 1; null when it isn't. */
export function share(resume?: { position_ms: number; duration_ms?: number | null } | null): number | null {
  if (!resume?.duration_ms) return null;
  return Math.min(1, Math.max(0, resume.position_ms / resume.duration_ms));
}

/**
 * A picture that fades in over its color once it's loaded, offered at a
 * card's widths (`widths`, laid out as `sizes`) when its own width is known:
 * `width`, or `srcWidth` for one whose box isn't its shape.
 */
export function Picture(props: {
  src: string;
  className?: string;
  width?: number | null;
  height?: number | null;
  srcWidth?: number | null;
  widths?: readonly number[];
  sizes?: string;
  eager?: boolean;
  /** Fetched ahead of the page's other pictures. */
  first?: boolean;
  onLoad?: () => void;
  onError?: () => void;
}) {
  const [loaded, setLoaded] = useState(false);
  // An eager picture is fetched before it's laid out: no `auto`.
  const sizes = props.sizes ?? (props.eager ? cardSizes.replace(/^auto, /, "") : cardSizes);
  const set = srcSet(props.src, props.srcWidth ?? props.width, props.widths ?? cardWidths);
  return (
    <img
      className={[props.className, loaded ? "loaded" : ""].filter(Boolean).join(" ")}
      src={props.src}
      srcSet={set}
      sizes={set ? sizes : undefined}
      alt=""
      width={props.width ?? undefined}
      height={props.height ?? undefined}
      loading={props.eager ? "eager" : "lazy"}
      fetchPriority={props.first ? "high" : undefined}
      decoding="async"
      onLoad={() => {
        setLoaded(true);
        props.onLoad?.();
      }}
      onError={props.onError}
    />
  );
}

/**
 * A work as a poster (DESIGN.md#poster): 2:3, its title and year under it,
 * the whole card one link. Without artwork, the missing art with its
 * kind's icon; badges for watched and unavailable, and, for administrators, not
 * matched; a bar for its place. One a scan has just found (`arriving`)
 * comes in gently, and, until its artwork is fetched, carries Bosh's
 * ticket mark and says it's just found. One waiting for a match says so to
 * administrators, who can match it; to others its details are on the way
 * (mockups/web/states.js, the placeholder entry).
 */
export function PosterCard({
  work,
  arriving = false,
  menu = true,
  searchFrom,
}: {
  work: WorkSummary;
  arriving?: boolean;
  menu?: boolean;
  searchFrom?: string;
}) {
  const { t } = useTranslation("browse");
  const me = useQueryClient().getQueryData<Me>(["me"]);
  const admin = isAdmin(me);
  const unidentified = work.origin === "unidentified";
  const known = useWaiting(admin)(work.id);
  const waiting = unidentified && known === true;
  // Just found says most while the scan runs; then whether it waits for a
  // match, or is titled as its files' names say until it's matched.
  const noted =
    arriving && !work.poster
      ? "justFound"
      : waiting
        ? "notMatchedYet"
        : unidentified && known === false
          ? "onTheWay"
          : null;
  const note = noted && t(`poster.notes.${noted}`);
  // A show's badge is its episodes': how many aired here are left once
  // it's begun, or watched once every one is (DESIGN.md#poster).
  const left = work.kind === "show" ? (work.left ?? 0) : 0;
  const watched = !!work.watched;
  // Requested and not here yet: its state under the title, not Unavailable.
  const asked = useOpenRequest(work.id, me);
  const unavailable = !work.available && !asked;
  const begun = left > 0 && (work.watched_episodes ?? 0) > 0;
  const states = [
    watched ? t("poster.watched") : null,
    begun ? t("poster.left", { count: left }) : null,
    unavailable ? t("poster.unavailable") : null,
    // Its line says the rest.
    arriving && !noted ? t("poster.notes.justFound") : null,
  ].filter(Boolean);
  const seasons = work.kind === "show" && work.seasons ? t("poster.seasons", { count: work.seasons }) : null;
  const place = share(work.resume);
  const look = ["entry", unavailable ? "unavailable" : null, arriving ? "arriving" : null].filter(Boolean).join(" ");
  const card = (handlers: CardHandlers = {}) => (
    <Link className={look} state={searchFrom ? { searchFrom } : null} to={`/works/${work.id}`} {...handlers}>
      <span className="cover" aria-hidden="true">
        {work.poster ? (
          <Picture src={work.poster.address} width={work.poster.width} height={work.poster.height} />
        ) : (
          <MissingArt icon={arriving ? "ticket" : kindIcon(libraryKindOf(work.kind))} />
        )}
        {waiting && (
          <span className="state-badge match">
            <Icon name="match" />
            {t("poster.notMatched")}
          </span>
        )}
        {begun && (
          <span className="count-badge" title={t("poster.left", { count: left })}>
            {t("poster.leftShort", { count: left })}
          </span>
        )}
        {(watched || unavailable) && (
          <span className="badges">
            {watched && (
              <span className="badge watched" title={t("poster.watched")}>
                <Icon name="check" />
              </span>
            )}
            {unavailable && <span className="badge state">{t("poster.unavailable")}</span>}
          </span>
        )}
        {place !== null && (
          <span className="cover-progress">
            <span style={{ width: `${place * 100}%` }} />
          </span>
        )}
        <CardBar request={asked} />
      </span>
      <strong dir="auto">{work.title}</strong>{" "}
      {(work.year != null || note || seasons) && (
        <small>{[work.year, seasons, note].filter((part) => part != null).join(" · ")}</small>
      )}
      <Unseen>{states.join(", ")}</Unseen>
      {asked && <RequestLine request={asked} />}
    </Link>
  );
  // The ⋯ beside its caption, but for a card just found, which has no page to act on yet.
  // Films, shows and episodes have a ⋯; other kinds' actions come with them.
  if (!menu || arriving || !["movie", "show", "episode"].includes(work.kind)) return card();
  return (
    <CardWithMenu label={work.title} menu={(props) => <WorkCardMenu work={work} {...props} />}>
      {card}
    </CardWithMenu>
  );
}

/** A shelf's link to the collection it shows, for `more`. */
export const collectionLink = (id: string, name: string) => ({
  to: `/collections/${id}`,
  label: t("collections:viewCollection"),
  name: t("collections:viewCollectionNamed", { name }),
});

/**
 * A shelf (DESIGN.md#shelf-and-grid): its title, an optional link to its
 * whole list, an optional line under the heading (Continue Watching's
 * Undo), and a row that scrolls sideways, with arrows on wide screens when
 * it overflows.
 */
export function Shelf(props: {
  title: string;
  /** `name` says more than the words shown, for a link whose words other shelves share. */
  more?: { to: string; label: string; name?: string };
  note?: ReactNode;
  className?: string;
  rowClassName?: string;
  children: ReactNode;
}) {
  const id = useId();
  const { t } = useTranslation("browse");
  const row = useRef<HTMLDivElement>(null);
  const [can, setCan] = useState({ back: false, on: false });
  // More works arriving may make it overflow, as a resize may.
  const count = Children.count(props.children);
  useEffect(() => {
    const element = row.current;
    if (!element) return;
    const look = () =>
      setCan({ back: element.scrollLeft > 1, on: element.scrollLeft + element.clientWidth < element.scrollWidth - 1 });
    look();
    element.addEventListener("scroll", look, { passive: true });
    // Resizing a shelf can move its focused card beyond either edge,
    // especially when a TV switches zoom. Never reset a manually scrolled row.
    let width = element.clientWidth;
    const resize = () => {
      look();
      if (width === element.clientWidth) return;
      width = element.clientWidth;
      const active = document.activeElement;
      if (active && element.contains(active) && active.matches(":focus-visible, [data-pad-focus] *")) {
        active.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
      }
    };
    const resized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(resize);
    resized?.observe(element);
    return () => {
      element.removeEventListener("scroll", look);
      resized?.disconnect();
    };
  }, [count]);
  const move = (by: number) => row.current?.scrollBy({ left: by * row.current.clientWidth * 0.8, behavior: "smooth" });
  return (
    <section className={cx("shelf", props.className)} aria-labelledby={id}>
      <div className="heading">
        <h2 id={id}>{props.title}</h2>
        {props.more && (
          <Link to={props.more.to} aria-label={props.more.name}>
            {props.more.label}
          </Link>
        )}
        {(can.back || can.on) && (
          <span className="shelf-controls" data-nav-skip="">
            <BareButton
              aria-label={t("shelf.backIn", { title: props.title })}
              title={t("shelf.back")}
              disabled={!can.back}
              onClick={() => move(-1)}
            >
              <Icon name="left" />
            </BareButton>
            <BareButton
              aria-label={t("shelf.onIn", { title: props.title })}
              title={t("shelf.on")}
              disabled={!can.on}
              onClick={() => move(1)}
            >
              <Icon name="right" />
            </BareButton>
          </span>
        )}
      </div>
      {props.note}
      <div className={props.rowClassName ? `poster-row ${props.rowClassName}` : "poster-row"} ref={row}>
        {props.children}
      </div>
    </section>
  );
}

/** A grid of posters, as a library browses (DESIGN.md#shelf-and-grid): drawn only near the window. */
export function PosterGrid(props: {
  works: WorkSummary[];
  place: string;
  keep?: string;
  positions?: ReadonlyMap<string, number>;
  /** Another order or search of it is loading: it's dimmed. */
  waiting?: boolean;
}) {
  const { works, place, keep, waiting } = props;
  return (
    <VirtualList
      className="poster-grid"
      role="list"
      aria-busy={waiting || undefined}
      items={works}
      reuseCells
      keep={keep}
      positions={props.positions}
      itemKey={(work) => work.id}
      estimate={POSTER_ROW}
      place={place}
    >
      {(work) => (
        <li>
          <PosterCard work={work} />
        </li>
      )}
    </VirtualList>
  );
}

/** A row of posters' height before it's measured: a poster and its two lines. */
export const POSTER_ROW = 320;

/** Only remember the shape, never titles or playback positions. */
export function useResumeLayout(
  key: string,
  rows?: readonly { kind: string; items: readonly unknown[] }[],
  hint?: boolean | null,
) {
  const storageKey = "bosh-resume-layout:" + key;
  const resume = rows?.some((row) => row.kind === "continue_watching" && row.items.length > 0);
  useEffect(() => {
    if (resume === undefined) return;
    try {
      localStorage.setItem(storageKey, resume ? "1" : "0");
    } catch {
      /* Storage may be unavailable. */
    }
  }, [resume, storageKey]);
  if (resume !== undefined) return resume;
  if (hint != null) return hint;
  try {
    const stored = localStorage.getItem(storageKey);
    return stored === "1" ? true : stored === "0" ? false : undefined;
  } catch {
    return undefined;
  }
}

/** A heading while neither the server nor this device knows the first row. */
export function PendingShelf() {
  return (
    <div className="shelf" aria-busy="true">
      <div className="heading">
        <Skeleton className="title-bone" />
      </div>
    </div>
  );
}

export function ResumeSkeleton() {
  return (
    <div className="shelf skeleton" aria-hidden="true">
      <div className="heading">
        <h2 className="flex h-[1lh] items-center">
          <Skeleton className="title-bone" />
        </h2>
      </div>
      <div className="poster-row resume-row">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <span key={i} className="resume-card">
            <Skeleton className="aspect-video w-full rounded-sm" />
            <strong>
              <Skeleton className="shelf-title-bone" />
            </strong>
            <span className="resume-episode">
              <Skeleton className="shelf-facts-bone" />
            </span>
            <small className="resume-time">
              <Skeleton className="shelf-facts-bone" />
            </small>
          </span>
        ))}
      </div>
    </div>
  );
}

/** Skeletons in the shape of a shelf of posters, while it loads. */
export function ShelfSkeleton({ count = 6 }: { count?: number }) {
  return (
    <div className="shelf skeleton" aria-hidden="true">
      <div className="heading">
        <Skeleton className="title-bone" />
      </div>
      <div className="poster-row">
        {Array.from({ length: count }, (_, i) => (
          <span key={i} className="entry">
            <Skeleton className="cover" />
            <strong>
              <Skeleton className="shelf-title-bone" />
            </strong>
            <small>
              <Skeleton className="shelf-facts-bone" />
            </small>
          </span>
        ))}
      </div>
    </div>
  );
}

/** Skeletons in the shape of a grid of posters. */
export function GridSkeleton({
  count = 12,
  className,
  bones,
}: {
  count?: number;
  className?: string;
  /** Each card's bones under its title's. */
  bones?: ReactNode;
}) {
  return (
    <div
      className={className ? `poster-grid skeleton ${className}` : "poster-grid skeleton"}
      data-nav-wait
      aria-hidden="true"
    >
      {Array.from({ length: count }, (_, i) => (
        <span key={i} className="entry">
          <Skeleton className="cover" />
          <Skeleton className="line-bone" />
          {bones}
        </span>
      ))}
    </div>
  );
}

/** Play's triangle, filled as the mockup draws it; `round`, a dark circle over a picture with the triangle in it; `pause`, two bars. */
export function PlayMark({ round, pause }: { round?: boolean; pause?: boolean }) {
  return <i className={cx("play-mark", round && "is-round", pause && "is-pause")} aria-hidden="true" />;
}
