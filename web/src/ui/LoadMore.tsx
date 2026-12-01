// A list a page at a time (specs/api.md#listings, specs/web.md#lists): the
// next page loads as the list's end comes near; one that fails is said
// above Show more, and only Show more asks again. At the end, nothing.
import type { InfiniteData } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Problem } from "./Notice";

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

/** The end of a list: the next page loads as it comes near; Show more (or `label`) asks for it too. */
export function LoadMore({ list, className, label }: { list: Paged; className?: string; label?: string }) {
  const { t } = useTranslation("ui");
  const end = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list;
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
          <Button busy={isFetchingNextPage && t("list.loadingMore")} onClick={() => void fetchNextPage()}>
            {label ?? t("list.showMore")}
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
