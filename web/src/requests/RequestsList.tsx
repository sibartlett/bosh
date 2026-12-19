// A row of Requests' See all (specs/web.md#requests-and-the-calendar,
// DESIGN.md#requests): `/requests/list/<kind>`, the row's whole list as a
// grid of titles that aren't here, each with Request, by the row's rules
// and in the list's own order. A title requested here keeps its card, its
// Request turned to its state, until the page is opened again.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link, Navigate } from "react-router";
import { Failure, isAdmin, type Me } from "../api";
import { GridSkeleton } from "../browse";
import { longDate } from "../format";
import { NothingHere } from "../nothingHere";
import { EmptyState, Icon, Problem, Skeleton, Stale, usePageTitle } from "../ui";
import { listQuery, type RequestOptions, type RequestsRowTitle } from "./data";
import { NotHereCardView } from "./NotHere";

/** Requests' row kinds this client draws, each with its See all. */
export const KNOWN_ROWS = new Set<string>(["trending", "popular", "cinemas", "like_requested"]);

/** Where a row's See all is. */
export function listPath(kind: string): string {
  return `/requests/list/${kind}`;
}

/** Under the year on Coming to cinemas: "2026 · Out December 4"; in another year, the date's own. */
export function outPart(title: RequestsRowTitle, said: (date: string) => string): string | undefined {
  if (!title.out) return undefined;
  return said(longDate(title.out, { year: !title.out.startsWith(`${title.year}-`) }));
}

export function RequestsList({ me, kind, options }: { me: Me; kind: string; options: RequestOptions | undefined }) {
  const { t } = useTranslation("requests");
  // Asked for once what the profile may request says it's shown them.
  const shown = !!options?.may && !!options.not_here && KNOWN_ROWS.has(kind);
  const list = useQuery({ ...listQuery(kind), enabled: shown });
  usePageTitle(list.data?.title ?? t("pageTitle"));
  if (!KNOWN_ROWS.has(kind)) return <Navigate to="/requests" replace />;
  if ((options && !shown) || (list.error instanceof Failure && list.error.status === 404)) return <NothingHere />;
  if (list.error && !list.data) return <Problem error={list.error} retry={() => void list.refetch()} />;
  const titles = list.data?.titles ?? [];
  let body;
  if (!list.data) {
    body = <GridSkeleton />;
  } else if (titles.length === 0 && !list.data.tmdb) {
    // Without TMDB there are no lists: an administrator is shown where to connect it.
    body = isAdmin(me) ? (
      <EmptyState
        icon="requests"
        title={t("seeAll.noTmdbTitle")}
        action={
          <Link className="empty-link" to="/settings/connections">
            {t("empty.connections")}
          </Link>
        }
      >
        {t("empty.noTmdb")}
      </EmptyState>
    ) : (
      <EmptyState icon="requests" title={t("seeAll.noTmdbTitle")}>
        {t("seeAll.noTmdbMember")}
      </EmptyState>
    );
  } else if (titles.length === 0) {
    body = (
      <EmptyState
        icon="requests"
        title={t("seeAll.emptyTitle")}
        action={
          <Link className="empty-link" to="/search">
            {t("empty.search")}
          </Link>
        }
      >
        {t("seeAll.emptyLine")}
      </EmptyState>
    );
  } else {
    body = (
      <ul className="poster-grid rq-list" role="list">
        {titles.map((title) => (
          <li key={`${title.kind}:${title.tmdb}`}>
            <NotHereCardView card={title} plain part={outPart(title, (date) => t("state.out", { date }))} />
          </li>
        ))}
      </ul>
    );
  }
  return (
    <div className="library rq-requests">
      <Link className="back" to="/requests">
        <Icon name="left" />
        {t("pageTitle")}
      </Link>
      <div className="library-head">
        <div className="library-name">
          {list.data ? <h1>{list.data.title}</h1> : <Skeleton className="title-bone" />}
        </div>
      </div>
      <Stale className="mb-4" error={list.isRefetchError ? list.error : null} retry={() => void list.refetch()} />
      {body}
    </div>
  );
}
