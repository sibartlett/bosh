// Discover (specs/web.md#requests-and-the-calendar, DESIGN.md#requests-and-discover):
// the rows the server composes, in its order, a row kind the client
// doesn't know skipped. No lede and no hero: it leads with its first row.
// Titles here are the library's own cards; those that aren't are marked
// "Not here", with Request. With too little to show, it says so.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { PosterCard, Shelf, ShelfSkeleton } from "../browse";
import { NotHereCardView } from "../requests/NotHere";
import { EmptyState, Icon, Problem, Stale, usePageTitle } from "../ui";
import { discoverQuery, useShownFromPage, type DiscoverCard, type DiscoverRow } from "./data";

/** The row kinds this client draws. */
const known = new Set<string>([
  "trending",
  "because_you_watched",
  "coming_soon",
  "highly_rated",
  "popular",
  "genre",
  "network",
  "studio",
]);

export function DiscoverPage() {
  const { t } = useTranslation("shell");
  usePageTitle(t("discover"));
  const page = useQuery(discoverQuery);
  useShownFromPage(page.data?.rows);
  if (page.error && !page.data) return <Problem error={page.error} retry={() => void page.refetch()} />;
  const rows = page.data?.rows.filter((row) => known.has(row.kind));
  return (
    <div className="library discover">
      <div className="library-head">
        <div className="library-name">
          <Icon name="discover" />
          <h1>{t("discover")}</h1>
        </div>
      </div>
      <Stale className="mb-4" error={page.isRefetchError ? page.error : null} retry={() => void page.refetch()} />
      {!rows ? (
        <div aria-busy="true">
          <ShelfSkeleton />
          <ShelfSkeleton />
        </div>
      ) : rows.length === 0 ? (
        <EmptyState
          icon="movie"
          title={t("discoverEmpty.title")}
          action={
            <Link className="empty-link" to="/">
              {t("discoverEmpty.home")}
            </Link>
          }
        >
          {t("discoverEmpty.line")}
        </EmptyState>
      ) : (
        rows.map((row, at) => <Row key={`${row.kind}-${row.work ?? at}`} row={row} />)
      )}
    </div>
  );
}

function Row({ row }: { row: DiscoverRow }) {
  return (
    <Shelf title={row.title}>
      {row.items.map((card) => (
        <Card key={cardKey(card)} card={card} />
      ))}
    </Shelf>
  );
}

function cardKey(card: DiscoverCard): string {
  return "work" in card ? card.work.id : `${card.not_here.kind}:${card.not_here.tmdb}`;
}

function Card({ card }: { card: DiscoverCard }) {
  return "work" in card ? <PosterCard work={card.work} /> : <NotHereCardView card={card.not_here} />;
}
