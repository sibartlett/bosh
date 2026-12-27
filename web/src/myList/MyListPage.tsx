// My List (specs/web.md, DESIGN.md#the-shell): the works the profile saved
// to watch, the latest added first, as a grid of posters a page at a time
// as the person scrolls. A work its limits keep from it is never listed.
import { useInfiniteQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { count } from "../format";
import { GridSkeleton } from "../browse";
import { PosterGrid } from "../PosterGrid";
import { EmptyState, Icon, LoadMore, pagesItems, Problem, Stale, usePageTitle } from "../ui";
import { myListKey, myListPage } from "./myList";
import { pagedQuery } from "../queries";
import { NotHereCardView } from "../requests/NotHere";

export function MyListPage() {
  const { t } = useTranslation("myList");
  usePageTitle(t("title"));
  const list = useInfiniteQuery(pagedQuery(myListKey, myListPage));
  const items = pagesItems(list.data, (work) => work.id);
  // Titles that aren't here come on the first page, and are shown after the works.
  const elsewhere = list.data?.pages[0]?.not_here ?? [];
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
      {list.error && !list.isFetchNextPageError && !list.data && (
        <Problem error={list.error} retry={() => void list.refetch()} />
      )}
      {!list.data && !list.error && <GridSkeleton />}
      {list.data &&
        (items.length === 0 && elsewhere.length === 0 ? (
          <EmptyState icon="myList" title={t("empty.title")}>
            {t("empty.body")}
          </EmptyState>
        ) : (
          items.length > 0 && <PosterGrid works={items} place="my-list" />
        ))}
      {elsewhere.length > 0 && !list.hasNextPage && (
        <ul className="poster-grid rq-after" role="list">
          {elsewhere.map((card) => (
            <li key={`${card.kind}:${card.tmdb}`}>
              <NotHereCardView card={card} />
            </li>
          ))}
        </ul>
      )}
      <LoadMore list={list} />
    </div>
  );
}
