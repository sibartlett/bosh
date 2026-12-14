// A library's sections (specs/web.md#libraries): Recommended, its rows
// the server composes (Continue Watching for it, then its collections in
// the administrators' order, each with View collection); Library, the
// grid; Collections (DESIGN.md#collections-and-playlists), one grid of
// the library's collections, A to Z unless another order is chosen, with a
// search once there are more than fit on a screen; and, in a movie
// library, Box sets (DESIGN.md#box-sets). Administrators have New
// collection beside the order, and arrange the rows in place, from a quiet
// link at Recommended's foot.
import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, NavLink, useLocation, useSearchParams } from "react-router";
import { isAdmin, type Library, type Me } from "../api";
import { GridSkeleton, PosterCard, POSTER_ROW, Shelf, ShelfSkeleton, ResumeSkeleton, useResumeLayout } from "../browse";
import { count } from "../format";
import { EpisodeCard, episodeOf, MovieResumeCard } from "../shows/cards";
import { buttonClass, EmptyState, Icon, LoadMore, pagesItems, Problem, Stale, VirtualList } from "../ui";
import { LIBRARY_SORTS, libraryCollectionsPages, libraryHomeQuery } from "./data";
import { CollectionCard } from "./covers";

/** The section links under a library's name. */
export function LibrarySections({ library }: { library: Pick<Library, "id" | "name" | "kind"> }) {
  const { t } = useTranslation("collections");
  const tabs = useRef<HTMLElement>(null);
  const { pathname } = useLocation();
  // On narrow screens and after a font change, reveal the selected link
  // without scrolling the page itself.
  useLayoutEffect(() => {
    const strip = tabs.current;
    const active = strip?.querySelector("[aria-current]");
    if (!strip || !active) return;
    const reveal = () => {
      if (strip.scrollWidth <= strip.clientWidth) return;
      const box = strip.getBoundingClientRect();
      const link = active.getBoundingClientRect();
      strip.scrollLeft += (link.left + link.right - box.left - box.right) / 2;
    };
    reveal();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(reveal);
    observer.observe(strip);
    observer.observe(active);
    return () => observer.disconnect();
  }, [pathname]);
  const sections = [
    { to: `/libraries/${library.id}/recommended`, label: t("sections.recommended") },
    { to: `/libraries/${library.id}`, label: t("sections.library"), end: true },
    { to: `/libraries/${library.id}/collections`, label: t("sections.collections") },
    ...(library.kind === "movies" ? [{ to: `/libraries/${library.id}/box-sets`, label: t("sections.boxSets") }] : []),
  ];
  return (
    <nav ref={tabs} className="section-links library-sections" aria-label={t("sections.label", { name: library.name })}>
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
  const resumeLayout = useResumeLayout(me.profile.id + ":" + library.id, home.data?.rows);
  if (home.error && !home.data) return <Problem error={home.error} retry={() => void home.refetch()} />;
  if (!home.data) return resumeLayout ? <ResumeSkeleton /> : <ShelfSkeleton />;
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
                  <div key={work.id} data-work={work.id} className="resume-item">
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

/** How many collections fit on a screen: past it, the tab offers a search. */
export const FIND_PAST = 24;

/** Collections: one grid of the library's collections, A to Z unless another order is chosen, with a search once there are many. */
export function CollectionsTab({ library, me }: { library: Library; me: Me }) {
  const { t } = useTranslation("collections");
  const admin = isAdmin(me);
  const [params, setParams] = useSearchParams();
  const sort = LIBRARY_SORTS.find((s) => s === params.get("sort")) ?? "title";
  const find = params.get("q") ?? "";
  const words = find.trim();
  // Asked a moment after the typing stops; at once when it's cleared.
  const [asked, setAsked] = useState(words);
  useEffect(() => {
    if (!words) return setAsked("");
    const timer = setTimeout(() => setAsked(words), 250);
    return () => clearTimeout(timer);
  }, [words]);
  // The field stays while it's used, even in a library too small to offer it.
  const field = useRef<HTMLInputElement>(null);
  const [typing, setTyping] = useState(false);
  const [refocus, setRefocus] = useState(false);
  useEffect(() => {
    if (!refocus) return;
    field.current?.focus();
    setRefocus(false);
  }, [refocus]);
  // A page at a time as the grid scrolls; a new order or search is a new list, from its first page.
  const all = useInfiniteQuery({ ...libraryCollectionsPages(library.id, sort), placeholderData: keepPreviousData });
  const found = useInfiniteQuery({
    ...libraryCollectionsPages(library.id, sort, asked),
    enabled: asked !== "",
    placeholderData: keepPreviousData,
  });
  const list = asked ? found : all;
  const set = (key: "sort" | "q", value: string) =>
    setParams(
      (was) => {
        const next = new URLSearchParams(was);
        if (value && !(key === "sort" && value === "title")) next.set(key, value);
        else next.delete(key);
        return next;
      },
      { replace: true },
    );
  const sortPick = (
    <label>
      {t("tab.sort")}
      <select value={sort} onChange={(event) => set("sort", event.target.value)}>
        {LIBRARY_SORTS.map((s) => (
          <option key={s} value={s}>
            {t(`tab.sorts.${s}`)}
          </option>
        ))}
      </select>
    </label>
  );
  if (all.error && !all.data)
    return (
      <>
        {/* An order that failed keeps Sort, so one that worked can be chosen again. */}
        <div className="tools cl-tabtools">{sortPick}</div>
        <Problem error={all.error} retry={() => void all.refetch()} />
      </>
    );
  if (!all.data)
    return (
      <>
        <GridSkeleton count={6} />
        <p className="sr-only" role="status">
          {t("tab.loading")}
        </p>
      </>
    );
  const everyOne = pagesItems(all.data, (c) => c.id);
  const newLink = (tone: "primary" | "secondary") => (
    <Link className={buttonClass(tone)} to={`/libraries/${library.id}/collections/new`}>
      <Icon name="plus" />
      {t("newCollection")}
    </Link>
  );
  if (everyOne.length === 0 && !find)
    return admin ? (
      <EmptyState icon="libraries" title={t("tab.noneAdmin", { name: library.name })} action={newLink("primary")}>
        {t("tab.whatOneIs")}
      </EmptyState>
    ) : (
      <EmptyState icon="libraries" title={t("tab.none")}>
        {me.server?.owner ? t("tab.noneMemberNamed", { owner: me.server.owner }) : t("tab.noneMember")}
      </EmptyState>
    );
  // A search that failed (the server down, or a search too long from the address) says so, with Retry.
  // A search that answered once keeps its answer when asking again fails, under Stale.
  const searchFailed = asked !== "" && asked === words && found.isError && !found.data;
  const items = searchFailed ? [] : pagesItems(list.data, (c) => c.id);
  const searchable = everyOne.length > FIND_PAST || all.hasNextPage || find !== "" || typing;
  const waiting =
    !searchFailed &&
    (asked !== words || (asked !== "" ? found.isPlaceholderData || !found.data : all.isPlaceholderData));
  const nothing = !!words && !waiting && !searchFailed && items.length === 0;
  // The server doesn't count them: the count is said once the whole list is in.
  const counted = !waiting && !searchFailed && !list.hasNextPage;
  return (
    <>
      <Stale
        className="mb-4"
        error={list.isRefetchError && !searchFailed ? list.error : null}
        retry={() => void list.refetch()}
      />
      <h2 className="sr-only">{t("tab.heading", { name: library.name })}</h2>
      <div className="tools cl-tabtools">
        {sortPick}
        {searchable && (
          <span className="cl-find">
            <Icon name="search" />
            <input
              ref={field}
              type="search"
              autoComplete="off"
              aria-label={t("tab.findLabel", { name: library.name })}
              placeholder={t("tab.find")}
              maxLength={200}
              value={find}
              onFocus={() => setTyping(true)}
              onBlur={() => setTyping(false)}
              onChange={(event) => set("q", event.target.value)}
            />
          </span>
        )}
        <span
          className={nothing || searchFailed ? "cl-tabcount sr-only" : "cl-tabcount"}
          role="status"
          aria-busy={waiting || undefined}
        >
          {counted &&
            (words
              ? t("tab.found", { count: items.length, shown: count(items.length) })
              : t("tab.count", { count: items.length, shown: count(items.length) }))}
        </span>
        {admin && <span className="cl-tabnew">{newLink("secondary")}</span>}
      </div>
      {searchFailed && found.error ? (
        <Problem
          error={found.error}
          retry={() => {
            const from = document.activeElement;
            void found.refetch().then((answer) => {
              // The notice and its button go: the cursor, unless it moved on, goes back to the search.
              const at = document.activeElement;
              if (answer.isSuccess && (at === from || at === document.body || at === null)) {
                setTyping(true);
                setRefocus(true);
              }
            });
          }}
        />
      ) : nothing ? (
        <div className="cl-nothing-found">
          <p>{t("tab.noMatch", { find: words })}</p>
          <button
            type="button"
            className="link-button"
            onClick={() => {
              set("q", "");
              setTyping(true);
              setRefocus(true);
            }}
          >
            {t("tab.clearFind")}
          </button>
        </div>
      ) : (
        <VirtualList
          className="poster-grid cl-grid"
          role="list"
          aria-busy={waiting || undefined}
          items={items}
          itemKey={(collection) => collection.id}
          estimate={POSTER_ROW}
          place={`collections:${library.id}:${sort}:${asked}`}
        >
          {(collection) => (
            <li>
              <CollectionCard collection={collection} libraryKind={library.kind} />
            </li>
          )}
        </VirtualList>
      )}
      {!searchFailed && !nothing && !waiting && <LoadMore list={list} />}
    </>
  );
}
