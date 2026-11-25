// The browsing pieces (DESIGN.md#poster, #shelf-and-grid): posters and
// the rows and grids they sit in, and skeletons in their shapes.
import { Children, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";
import type { WorkSummary } from "./api";
import { Icon, kindIcon, Skeleton } from "./ui";

/** How often a page filling is asked again. */
export const fillEvery = 5000;
/** How long a page goes on asking with nothing new arriving: a scan that's done ends unseen. */
export const fillFor = 10 * 60_000;
/** How long a page goes on asking at most, from when it began. */
export const fillAtMost = 60 * 60_000;

/**
 * A query's refetchInterval while a page fills: every `fillEvery` while
 * it's `wanted`, until nothing new has arrived for `fillFor`, and for
 * `fillAtMost` in all. What arrived is `seen` (a count, say); `restart`
 * changing (another scan asked for, another library) starts it afresh.
 */
export function useFilling(restart?: unknown) {
  const since = useRef<{ began: number; at: number; restart: unknown; seen: unknown } | null>(null);
  return (wanted: boolean, seen?: unknown): number | false => {
    if (!wanted) {
      since.current = null;
      return false;
    }
    const now = Date.now();
    if (!since.current || since.current.restart !== restart) since.current = { began: now, at: now, restart, seen };
    else if (since.current.seen !== seen) since.current = { ...since.current, at: now, seen };
    return now - since.current.at < fillFor && now - since.current.began < fillAtMost ? fillEvery : false;
  };
}

/** The library kind a work's kind belongs to, for its placeholder's icon. */
function libraryKindOf(kind: string): string {
  const kinds: Record<string, string> = { movie: "movies", show: "shows", artist: "music", book: "audiobooks", podcast: "podcasts", video_group: "videos" };
  return kinds[kind] ?? kind;
}

/** How far through a work the profile is, 0 to 1; null when it isn't. */
export function share(resume?: { position_ms: number; duration_ms?: number | null } | null): number | null {
  if (!resume?.duration_ms) return null;
  return Math.min(1, Math.max(0, resume.position_ms / resume.duration_ms));
}

/** A picture that fades in over its color once it's loaded. */
export function Picture(props: { src: string; className?: string; width?: number | null; height?: number | null; eager?: boolean }) {
  const [loaded, setLoaded] = useState(false);
  return (
    <img
      className={[props.className, loaded ? "loaded" : ""].filter(Boolean).join(" ")}
      src={props.src}
      alt=""
      width={props.width ?? undefined}
      height={props.height ?? undefined}
      loading={props.eager ? "eager" : "lazy"}
      decoding="async"
      onLoad={() => setLoaded(true)}
    />
  );
}

/**
 * A work as a poster (DESIGN.md#poster): 2:3, its title and year under it,
 * the whole card one link. Without artwork, a drawn placeholder with its
 * title; badges for watched and unavailable; a bar for its place.
 */
export function PosterCard({ work }: { work: WorkSummary }) {
  const states = [work.watched ? "Watched" : null, work.available ? null : "Unavailable"].filter(Boolean);
  const label = [work.title, work.year, ...states].filter((part) => part != null).join(", ");
  const place = share(work.resume);
  return (
    <Link className={work.available ? "entry" : "entry unavailable"} to={`/works/${work.id}`} aria-label={label}>
      <span className="cover">
        {work.poster ? (
          <Picture src={work.poster.address} width={work.poster.width} height={work.poster.height} />
        ) : (
          <span className="placeholder">
            <Icon name={kindIcon(libraryKindOf(work.kind))} />
            <span className="placeholder-title">
              <bdi>{work.title}</bdi>
            </span>
            {work.year != null && <span className="placeholder-year">{work.year}</span>}
          </span>
        )}
        {(work.watched || !work.available) && (
          <span className="badges">
            {work.watched && (
              <span className="badge watched" title="Watched">
                <Icon name="check" />
              </span>
            )}
            {!work.available && <span className="badge state">Unavailable</span>}
          </span>
        )}
        {place !== null && (
          <span className="cover-progress" aria-hidden="true">
            <span style={{ width: `${place * 100}%` }} />
          </span>
        )}
      </span>
      <strong>
        <bdi>{work.title}</bdi>
      </strong>
      {work.year != null && <small>{work.year}</small>}
    </Link>
  );
}

/**
 * A shelf (DESIGN.md#shelf-and-grid): its title, an optional link to its
 * whole list, and a row that scrolls sideways, with arrows on wide screens
 * when it overflows.
 */
export function Shelf(props: { title: string; more?: { to: string; label: string }; children: ReactNode }) {
  const id = useId();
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
    const resized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(look);
    resized?.observe(element);
    return () => {
      element.removeEventListener("scroll", look);
      resized?.disconnect();
    };
  }, [count]);
  const move = (by: number) => row.current?.scrollBy({ left: by * row.current.clientWidth * 0.8, behavior: "smooth" });
  return (
    <section className="shelf" aria-labelledby={id}>
      <div className="heading">
        <h2 id={id}>{props.title}</h2>
        {props.more && <Link to={props.more.to}>{props.more.label}</Link>}
        {(can.back || can.on) && (
          <span className="shelf-controls">
            <button type="button" aria-label={`Back in ${props.title}`} title="Back" disabled={!can.back} onClick={() => move(-1)}>
              <Icon name="left" />
            </button>
            <button type="button" aria-label={`On in ${props.title}`} title="On" disabled={!can.on} onClick={() => move(1)}>
              <Icon name="right" />
            </button>
          </span>
        )}
      </div>
      <div className="poster-row" ref={row}>
        {props.children}
      </div>
    </section>
  );
}

/** A grid of posters, as a library browses (DESIGN.md#shelf-and-grid). */
export function PosterGrid({ works }: { works: WorkSummary[] }) {
  return (
    <ul className="poster-grid" role="list">
      {works.map((work) => (
        <li key={work.id}>
          <PosterCard work={work} />
        </li>
      ))}
    </ul>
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
            <Skeleton className="line-bone" />
          </span>
        ))}
      </div>
    </div>
  );
}

/** Skeletons in the shape of a grid of posters. */
export function GridSkeleton({ count = 12 }: { count?: number }) {
  return (
    <div className="poster-grid skeleton" aria-hidden="true">
      {Array.from({ length: count }, (_, i) => (
        <span key={i} className="entry">
          <Skeleton className="cover" />
          <Skeleton className="line-bone" />
        </span>
      ))}
    </div>
  );
}

/** Play's triangle, filled as the mockup draws it. */
export function PlayMark() {
  return <i className="play-mark" aria-hidden="true" />;
}
