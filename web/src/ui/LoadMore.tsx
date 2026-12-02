// A list a page at a time (specs/api.md#listings, specs/web.md#lists): the
// next page loads as the list's end comes near; one that fails is said
// above Show more, and only Show more asks again. At the end, nothing.
// Show more keeps focus while it loads (a remote held Down reaches it),
// and gives it to the first of what came, or back to the entry above.
import type { InfiniteData } from "@tanstack/react-query";
import { Component, useCallback, useEffect, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Problem } from "./Notice";
import { focusable, shown } from "./focusable";
import { Spinner } from "./Spinner";

/** What a list's infinite query says, as Load more reads it. */
export interface Paged {
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  isFetchNextPageError: boolean;
  error: Error | null;
  fetchNextPage: () => Promise<unknown>;
}

/** How many frames a page that came is waited for to be drawn. */
const FRAMES = 10;

/** How near the end of a list the next page starts loading. */
const ahead = "800px 0px";

/** What can take focus before `end` on its page, in order: the list's entries last. */
function before(end: Element): HTMLElement[] {
  const page = end.closest("main") ?? document;
  return [...page.querySelectorAll<HTMLElement>(focusable)].filter(
    (el) => !!(el.compareDocumentPosition(end) & Node.DOCUMENT_POSITION_FOLLOWING),
  );
}

function inSight(el: Element): boolean {
  const r = el.getBoundingClientRect();
  return r.bottom > 0 && r.top < window.innerHeight;
}

/** Where Show more was reached from: the entry above it, and all there was then. */
interface Reached {
  last: HTMLElement | undefined;
  was: Set<HTMLElement>;
}

/**
 * Reads the page just before a page that came is drawn: a long list
 * redraws its entries as the window moves, so what was there is read as
 * late as can be.
 */
class BeforeDrawn extends Component<{ loading: boolean; failed: boolean; read: () => void }> {
  getSnapshotBeforeUpdate(was: { loading: boolean }) {
    if (was.loading && !this.props.loading && !this.props.failed) this.props.read();
    return null;
  }
  componentDidUpdate() {}
  render() {
    return null;
  }
}

/** The end of a list: the next page loads as it comes near; Show more (or `label`) asks for it too. */
export function LoadMore({ list, className, label }: { list: Paged; className?: string; label?: string }) {
  const { t } = useTranslation("ui");
  const end = useRef<HTMLDivElement>(null);
  const more = useRef<HTMLButtonElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list;
  // While Show more has focus (it's gone once the last page has come):
  // what was there, read as it takes focus and again just before what
  // came is drawn.
  const reached = useRef<Reached | null>(null);
  const noteReached = useCallback(() => {
    const marker = end.current;
    if (!marker) return;
    const all = before(marker);
    reached.current = { last: all[all.length - 1], was: new Set(all) };
  }, []);
  // Only at the list's end: scrolled away, what's drawn isn't its last entries.
  const readAgain = useCallback(() => {
    if (reached.current && more.current && inSight(more.current)) noteReached();
  }, [noteReached]);
  useLayoutEffect(() => {
    const from = reached.current;
    const marker = end.current;
    if (isFetchingNextPage || isFetchNextPageError || !from || !marker) return;
    const onMore = () => !!more.current && document.activeElement === more.current;
    const lost = () => !document.activeElement || document.activeElement === document.body;
    if (!onMore() && !lost()) return;
    // Scrolled away from it meanwhile, the page stays where it is.
    const seen = more.current ? inSight(more.current) : !!from.last?.isConnected && inSight(from.last);
    const to = (el: HTMLElement) => {
      el.focus({ preventScroll: true });
      if (seen) el.scrollIntoView?.({ block: "nearest" });
      return document.activeElement === el;
    };
    // To the first that came, right after the entry that was last; else
    // back to that entry (nothing new came there).
    const handOn = (settled: boolean) => {
      const now = before(marker).filter((el) => !from.was.has(el) || el === from.last);
      const at = from.last ? now.indexOf(from.last) : -1;
      // That entry gone (drawn no longer), what's after it can't be told.
      const next = from.last && at < 0 ? undefined : now.slice(at + 1).find(shown);
      if (next && to(next)) return true;
      // Nothing new, and Show more gone with focus: back to the entry above it.
      if (!settled || onMore()) return false;
      return !!from.last?.isConnected && shown(from.last) && to(from.last);
    };
    // Still on Show more, what's there now is where the next page starts.
    const done = () => {
      reached.current = null;
      if (onMore()) noteReached();
    };
    if (handOn(false)) return done();
    // A long list draws what came near the window a few frames later.
    let frame = 0;
    const retry = (tries: number) => {
      frame = requestAnimationFrame(() => {
        if (!onMore() && !lost()) return done();
        if (handOn(tries === 0)) return done();
        if (tries > 0) retry(tries - 1);
        else done();
      });
    };
    retry(FRAMES);
    return () => cancelAnimationFrame(frame);
  }, [isFetchingNextPage, isFetchNextPageError, noteReached]);
  useEffect(() => {
    const marker = end.current;
    if (!marker || !hasNextPage || isFetchNextPageError || typeof IntersectionObserver === "undefined") return;
    const seen = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting) && !isFetchingNextPage) void fetchNextPage();
      },
      { rootMargin: ahead },
    );
    seen.observe(marker);
    return () => seen.disconnect();
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);
  return (
    <>
      <BeforeDrawn loading={isFetchingNextPage} failed={isFetchNextPageError} read={readAgain} />
      {isFetchNextPageError && list.error && <Problem error={list.error} />}
      <div ref={end} />
      {hasNextPage && (
        <p className={className ?? "load-more"}>
          {/* Busy, it's aria-disabled, not disabled, which would let focus go. */}
          <Button
            ref={more}
            data-load-more
            aria-disabled={isFetchingNextPage || undefined}
            aria-busy={isFetchingNextPage || undefined}
            onFocus={noteReached}
            onBlur={() => {
              // Left, it forgets; not as it goes with the last page.
              queueMicrotask(() => {
                if (more.current && document.activeElement !== more.current) reached.current = null;
              });
            }}
            onClick={() => {
              if (!isFetchingNextPage) void fetchNextPage();
            }}
          >
            {isFetchingNextPage ? (
              <>
                <Spinner />
                {t("list.loadingMore")}
              </>
            ) : (
              (label ?? t("list.showMore"))
            )}
          </Button>
        </p>
      )}
    </>
  );
}

/** The items of a list's pages in order, each once: one that moved from a page to the next while they were read again shows once. */
export function pagesItems<T>(data: InfiniteData<{ items: T[] }, unknown> | undefined, key: (item: T) => string): T[] {
  const seen = new Set<string>();
  return (data?.pages.flatMap((page) => page.items) ?? []).filter((item) => {
    const id = key(item);
    return !seen.has(id) && !!seen.add(id);
  });
}

/** Every page of a list, read one after another from the first: for what needs it whole (Shuffle, finding an entry). */
export async function allPages<T>(page: (after: string) => Promise<{ items: T[]; next?: string }>): Promise<T[]> {
  const items: T[] = [];
  let after = "";
  for (;;) {
    const read = await page(after);
    items.push(...read.items);
    if (!read.next || read.next === after) return items;
    after = read.next;
  }
}
