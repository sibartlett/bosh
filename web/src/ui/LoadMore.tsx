// A list a page at a time (specs/api.md#listings, specs/web.md#lists): the
// next page loads as the list's end comes near; one that fails is said
// above Show more, and only Show more asks again. At the end, nothing.
// Show more keeps focus while it loads (a remote held Down reaches it),
// and gives it to the first of what came.
import type { InfiniteData } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Problem } from "./Notice";
import { Spinner } from "./Spinner";

/** What a list's infinite query says, as Load more reads it. */
export interface Paged {
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  isFetchNextPageError: boolean;
  error: Error | null;
  fetchNextPage: () => Promise<unknown>;
}

/** How near the end of a list the next page starts loading. */
const ahead = "800px 0px";

const focusable =
  'a[href], button:not([disabled]), input:not([type=hidden]):not([disabled]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';

/** What can take focus before `end` on its page, in order: the list's entries last. */
function before(end: Element): HTMLElement[] {
  const page = end.closest("main") ?? document;
  return [...page.querySelectorAll<HTMLElement>(focusable)].filter(
    (el) => !!(el.compareDocumentPosition(end) & Node.DOCUMENT_POSITION_FOLLOWING),
  );
}

/** The end of a list: the next page loads as it comes near; Show more (or `label`) asks for it too. */
export function LoadMore({ list, className, label }: { list: Paged; className?: string; label?: string }) {
  const { t } = useTranslation("ui");
  const end = useRef<HTMLDivElement>(null);
  const more = useRef<HTMLButtonElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list;
  // While a page loads: the entry that was last, and whether Show more
  // had focus (it's gone once the last page has come).
  const loading = useRef<{ last: HTMLElement | undefined; held: boolean } | null>(null);
  useLayoutEffect(() => {
    if (isFetchingNextPage) {
      if (!loading.current && end.current)
        loading.current = { last: before(end.current).pop(), held: document.activeElement === more.current };
      return;
    }
    const was = loading.current;
    loading.current = null;
    const marker = end.current;
    if (!was || !marker || isFetchNextPageError) return;
    const lost = () => !document.activeElement || document.activeElement === document.body;
    const onMore = () => !!more.current && document.activeElement === more.current;
    if (!onMore() && !(was.held && lost())) return;
    // Focus to the first that came: what follows the entry that was last.
    const handOn = () => {
      const now = before(marker);
      const at = was.last ? now.indexOf(was.last) : -1;
      const next = was.last && at < 0 ? undefined : now[at + 1];
      if (!next) return false;
      next.focus({ preventScroll: true });
      next.scrollIntoView?.({ block: "nearest" });
      return true;
    };
    if (handOn()) return;
    // Drawn a moment later (a long list draws what's near the window).
    const frame = requestAnimationFrame(() => {
      if (onMore() || lost()) handOn();
    });
    return () => cancelAnimationFrame(frame);
  }, [isFetchingNextPage, isFetchNextPageError]);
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
      {isFetchNextPageError && list.error && <Problem error={list.error} />}
      <div ref={end} />
      {hasNextPage && (
        <p className={className ?? "load-more"}>
          {/* Busy, it's aria-disabled, not disabled, which would let focus go. */}
          <Button
            ref={more}
            aria-disabled={isFetchingNextPage || undefined}
            aria-busy={isFetchingNextPage || undefined}
            onFocus={() => {
              if (loading.current) loading.current.held = true;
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
