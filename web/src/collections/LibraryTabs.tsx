// A library's sections (specs/web.md#libraries): Recommended, its rows
// the server composes (Continue Watching for it, then its collections in
// the administrators' order, each with View collection); Library, the
// grid; Collections (DESIGN.md#collections-and-playlists), one shelf per
// category, Highlights first, then the rest A to Z; and, in a movie
// library, Box sets (DESIGN.md#box-sets).
// Administrators read a line above the shelves ("10 collections in Movies,
// in 6 categories") with New collection at its end, and arrange the rows
// in place, from a quiet link at Recommended's foot.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link, NavLink } from "react-router";
import type { Library, Me } from "../api";
import { PosterCard, Shelf, ShelfSkeleton } from "../browse";
import { count } from "../format";
import { isAdmin } from "../shell";
import { EpisodeCard, episodeOf, MovieResumeCard } from "../shows/cards";
import { buttonClass, EmptyState, Icon, Problem, Stale } from "../ui";
import { libraryCollectionsQuery, libraryHomeQuery, type Category, type Collection } from "./data";
import { CollectionCard } from "./covers";

/** The section links under a library's name. */
export function LibrarySections({ library }: { library: Pick<Library, "id" | "name" | "kind"> }) {
  const { t } = useTranslation("collections");
  const sections = [
    { to: `/libraries/${library.id}/recommended`, label: t("sections.recommended") },
    { to: `/libraries/${library.id}`, label: t("sections.library"), end: true },
    { to: `/libraries/${library.id}/collections`, label: t("sections.collections") },
    ...(library.kind === "movies" ? [{ to: `/libraries/${library.id}/box-sets`, label: t("sections.boxSets") }] : []),
  ];
  return (
    <nav className="section-links library-sections" aria-label={t("sections.label", { name: library.name })}>
      {sections.map((section) => (
        <NavLink key={section.to} to={section.to} end={section.end}>
          {section.label}
        </NavLink>
      ))}
    </nav>
  );
}

/** Recommended: the library's home, as the server composes it. */
export function RecommendedTab({ library, me }: { library: Library; me: Me }) {
  const { t } = useTranslation("collections");
  const home = useQuery(libraryHomeQuery(library.id));
  if (home.error && !home.data) return <Problem error={home.error} retry={() => void home.refetch()} />;
  if (!home.data) return <ShelfSkeleton />;
  const rows = home.data.rows.filter(
    (row) => ["continue_watching", "collection", "recently_added"].includes(row.kind) && row.items.length > 0,
  );
  return (
    <>
      <Stale className="mb-4" error={home.isRefetchError ? home.error : null} retry={() => void home.refetch()} />
      {rows.length === 0 ? (
        <EmptyState icon="libraries" title={t("recommended.empty")}>
          {isAdmin(me) ? t("recommended.emptyAdmin") : t("recommended.emptyMember")}
        </EmptyState>
      ) : (
        rows.map((row) => {
          const continuing = row.kind === "continue_watching";
          return (
            <Shelf
              key={`${row.kind}-${row.collection ?? ""}`}
              title={row.title}
              more={row.collection ? { to: `/collections/${row.collection}`, label: t("viewCollection") } : undefined}
              rowClassName={continuing ? "resume-row" : undefined}
            >
              {row.items.map((work) => {
                const episode = episodeOf(work);
                if (!episode && !continuing) return <PosterCard key={work.id} work={work} />;
                // One cell, with the card's "can't play" line under it.
                return (
                  <div key={work.id} className="resume-item">
                    {episode ? <EpisodeCard work={work} show={episode} /> : <MovieResumeCard work={work} />}
                  </div>
                );
              })}
            </Shelf>
          );
        })
      )}
      {isAdmin(me) && (
        <p className="cl-arrange">
          <Link to={`/libraries/${library.id}/rows`}>
            <Icon name="sliders" />
            {t("rows.arrangeLibrary")}
          </Link>
        </p>
      )}
    </>
  );
}

/** The collections of a category, or of none, in the order the server lists them (by title). */
function inCategory(items: Collection[], category: string | null): Collection[] {
  return items.filter((c) => (c.category ?? null) === category);
}

/** Collections: a shelf per category. */
export function CollectionsTab({ library, me }: { library: Library; me: Me }) {
  const { t } = useTranslation("collections");
  const list = useQuery(libraryCollectionsQuery(library.id));
  const admin = isAdmin(me);
  if (list.error && !list.data) return <Problem error={list.error} retry={() => void list.refetch()} />;
  if (!list.data)
    return (
      <div aria-busy="true">
        <ShelfSkeleton />
        <ShelfSkeleton />
      </div>
    );
  const { items, categories } = list.data;
  const newLink = (
    <Link className={buttonClass("primary")} to={`/libraries/${library.id}/collections/new`}>
      <Icon name="plus" />
      {t("newCollection")}
    </Link>
  );
  if (items.length === 0)
    return admin ? (
      <EmptyState icon="libraries" title={t("tab.noneAdmin", { name: library.name })} action={newLink}>
        {t("tab.whatOneIs")}
      </EmptyState>
    ) : (
      <EmptyState icon="libraries" title={t("tab.none")}>
        {me.server?.owner ? t("tab.noneMemberNamed", { owner: me.server.owner }) : t("tab.noneMember")}
      </EmptyState>
    );
  const shelves: { category: Category | null; items: Collection[] }[] = [
    ...categories.map((category) => ({ category, items: inCategory(items, category.id) })),
    { category: null, items: items.filter((c) => !c.category || !categories.some((k) => k.id === c.category)) },
  ].filter((shelf) => shelf.items.length > 0);
  const used = shelves.filter((shelf) => shelf.category).length;
  return (
    <>
      <Stale className="mb-4" error={list.isRefetchError ? list.error : null} retry={() => void list.refetch()} />
      {admin && (
        <div className="cl-tabbar">
          <p>
            {t("tab.summary", {
              count: items.length,
              shown: count(items.length),
              name: library.name,
              categories: t("tab.categories", { count: used, shown: count(used) }),
            })}
          </p>
          <Link className={buttonClass("secondary")} to={`/libraries/${library.id}/collections/new`}>
            <Icon name="plus" />
            {t("newCollection")}
          </Link>
        </div>
      )}
      {shelves.map((shelf) => (
        <div key={shelf.category?.id ?? "none"} className="cl-category">
          <Shelf title={shelf.category?.title ?? t("tab.uncategorized")}>
            {shelf.items.map((collection) => (
              <CollectionCard key={collection.id} collection={collection} libraryKind={library.kind} />
            ))}
          </Shelf>
        </div>
      ))}
    </>
  );
}
