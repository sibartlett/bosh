// Search everywhere (specs/web.md#search, DESIGN.md#requests):
// below a search's results, or leading in place of "No matches", a way
// to look beyond the libraries; once asked, TMDB's titles that aren't
// here, as cards to open or request. Only then is the query sent beyond
// the server, once each time it's asked.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { GridSkeleton } from "../browse";
import { buttonClass, Icon, Problem } from "../ui";
import { everywhereQuery, useRequestOptions } from "./data";
import { NotHereCardView } from "./NotHere";

/** Whether the profile may look beyond the libraries: it's shown titles that aren't here, and TMDB is connected. */
export function useBeyond(): boolean {
  return useRequestOptions()?.not_here === "on";
}

/** The address of a search that looks everywhere too. */
export function everywherePath(query: string): string {
  return `/search?q=${encodeURIComponent(query)}&everywhere=1`;
}

/** Search everywhere, as a link: the button on its own, or, below results, with its line. */
export function SearchEverywhereLink({ query, alone = false }: { query: string; alone?: boolean }) {
  const { t } = useTranslation("requests");
  const link = (
    <Link className={buttonClass("secondary")} to={everywherePath(query)} replace>
      <Icon name="search" />
      {t("everywhere.button")}
    </Link>
  );
  if (alone) return link;
  return (
    <div className="rq-everywhere">
      {link}
      <p>{t("everywhere.line")}</p>
    </div>
  );
}

/** What TMDB finds for `query` that isn't here. */
export function Elsewhere({ query, searchFrom }: { query: string; searchFrom: string }) {
  const { t } = useTranslation("requests");
  const found = useQuery({ ...everywhereQuery(query), retry: false });
  if (found.error && !found.data) return <Problem error={found.error} retry={() => void found.refetch()} />;
  if (!found.data)
    return (
      <section className="rq-elsewhere" aria-busy="true" aria-label={t("everywhere.looking")}>
        <GridSkeleton count={6} />
      </section>
    );
  const items = found.data.items;
  if (items.length === 0)
    return (
      <p className="rq-none" role="status">
        {t("everywhere.none", { query })}
      </p>
    );
  return (
    <section className="search-kind rq-elsewhere" aria-labelledby="rq-else-h">
      <h2 id="rq-else-h">
        {t("everywhere.heading")}
        <span className="rq-count">{t("everywhere.count", { count: items.length })}</span>
      </h2>
      <ul className="poster-grid" role="list">
        {items.map((card) => (
          <li key={`${card.kind}:${card.tmdb}`}>
            <NotHereCardView card={card} searchFrom={searchFrom} />
          </li>
        ))}
      </ul>
    </section>
  );
}

/** How many TMDB found, once it has: for the line under the heading when nothing here matched. */
export function useElsewhereCount(query: string, on: boolean): number | undefined {
  const found = useQuery({ ...everywhereQuery(query), retry: false, enabled: on && query !== "" });
  return found.data?.items.length;
}
