// My List (specs/web.md, DESIGN.md#the-shell): the works the profile saved
// to watch, the latest added first, as a grid of posters a page at a time
// as the person scrolls. A work its limits keep from it is never listed.
import { useInfiniteQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { count } from "../format";
import { GridSkeleton, PosterGrid } from "../browse";
import { Button, EmptyState, Icon, Problem, Stale } from "../ui";
import { myListKey, myListPage } from "./myList";

export function MyListPage() {
  const { t } = useTranslation("myList");
  const list = useInfiniteQuery({
    queryKey: myListKey,
    queryFn: ({ pageParam }) => myListPage(pageParam),
    initialPageParam: "",
    getNextPageParam: (page) => page.next ?? undefined,
  });
  const end = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list;
  // The next page loads as the end of the grid comes near; after one
  // failed, only Show more asks again.
  useEffect(() => {
    const marker = end.current;
    if (!marker || !hasNextPage || isFetchNextPageError || typeof IntersectionObserver === "undefined") return;
    const seen = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting) && !isFetchingNextPage) void fetchNextPage();
      },
      { rootMargin: "800px 0px" },
    );
    seen.observe(marker);
    return () => seen.disconnect();
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);
  // A work moved from one page to the next while they're refreshed shows once.
  const seen = new Set<string>();
  const items = (list.data?.pages.flatMap((page) => page.items) ?? []).filter(
    (work) => !seen.has(work.id) && seen.add(work.id),
  );
  const total = list.data?.pages[0]?.total;
  return (
    <div className="library">
      <div className="library-head">
        <div className="library-name">
          <Icon name="myList" />
          <h1>{t("title")}</h1>
        </div>
      </div>
      <Stale className="mb-4" error={list.isRefetchError ? list.error : null} retry={() => void list.refetch()} />
      {total !== undefined && total > 0 && (
        <p className="tools" role="status">
          {t("count", { count: total, shown: count(total) })}
        </p>
      )}
      {isFetchNextPageError && list.error && <Problem error={list.error} />}
      {list.error && !list.isFetchNextPageError && !list.data && (
        <Problem error={list.error} retry={() => void list.refetch()} />
      )}
      {!list.data && !list.error && <GridSkeleton />}
      {list.data &&
        (items.length === 0 ? (
          <EmptyState icon="myList" title={t("empty.title")}>
            {t("empty.body")}
          </EmptyState>
        ) : (
          <PosterGrid works={items} />
        ))}
      <div ref={end} />
      {hasNextPage && (
        <p className="load-more">
          <Button busy={isFetchingNextPage && t("loadingMore")} onClick={() => void fetchNextPage()}>
            {t("showMore")}
          </Button>
        </p>
      )}
    </div>
  );
}
