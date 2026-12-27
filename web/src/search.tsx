// Search (specs/web.md#search, DESIGN.md#the-shell): what the words in the
// top bar find as they're typed, best first, the posters leading; with
// nothing typed, the recent searches and the libraries to browse. Titles,
// then people credited in them, then box sets; collections and playlists
// join them, each under its own heading.
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useLocation, useSearchParams } from "react-router";
import { api, call, failureFrom, type Me, usesServerTransport } from "./api";
import { forNow } from "./askedAs";
import type { components } from "./schema";
import { useActiveTab } from "./ui/useActiveTab";
import { caseless, foundBy } from "./caseless";
import { count } from "./format";
import { librariesQuery, searchFieldId } from "./shell";
import { GridSkeleton, Picture, PosterCard } from "./browse";
import { PlaylistRows } from "./collections/Playlists";
import { CollectionCard } from "./collections/covers";
import { libraryCollectionsPage, playlistsQuery } from "./collections/data";
import { BoxSetCard } from "./boxSets/BoxSets";
import { episodeCode, episodePath, titlesTogether } from "./shows/episodes";
import { Portrait } from "./aboutWork";
import { knownAs } from "./person";
import { Elsewhere, SearchEverywhereLink, useBeyond, useElsewhereCount } from "./requests/Everywhere";
import { Button, directionOf, EmptyState, Icon, kindIcon, NamesIn, Problem, Stale, usePageTitle } from "./ui";
import { libraryHome } from "./libraryHome";

/** How long typing pauses before a search is sent. */
const SEARCH_PAUSE_MS = 250;
/** How many recent searches are kept. */
const RECENT_AT_MOST = 8;

/**
 * Recent searches, newest first, kept per profile in this browser until
 * the server keeps them.
 */
function useRecent(profile: string) {
  const key = `bosh-recent-searches:${profile}`;
  const read = (): string[] => {
    try {
      const kept: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
      return Array.isArray(kept) ? kept.filter((q): q is string => typeof q === "string").slice(0, RECENT_AT_MOST) : [];
    } catch {
      return [];
    }
  };
  const [recent, setRecent] = useState<string[]>(read);
  const save = (next: string[]) => {
    setRecent(next);
    try {
      localStorage.setItem(key, JSON.stringify(next));
    } catch {
      // Kept for this page only.
    }
  };
  return {
    recent,
    keep: (q: string) => {
      const words = q.trim();
      if (!words) return;
      const now = read();
      save([words, ...now.filter((r) => caseless(r) !== caseless(words))].slice(0, RECENT_AT_MOST));
    },
    remove: (q: string) => save(read().filter((r) => r !== q)),
    clear: () => save([]),
    restore: save,
  };
}

/**
 * Share a request among the libraries asked for together. Each still has
 * its own cache entry, so a retry or a refresh can ask for just one and
 * keep the other results. The demo serves the individual listings.
 */
function collectionSearch(q: string) {
  let pending: ReturnType<typeof batch> | undefined;
  function batch() {
    const ids: string[] = [];
    const controller = new AbortController();
    const answer = Promise.resolve().then(
      forNow(async (): Promise<components["schemas"]["CollectionAnswer"][]> => {
        if (pending?.ids === ids) pending = undefined;
        const signal = controller.signal;
        if (ids.length === 1) return [await libraryCollectionsPage(ids[0]!, "title", q, "", undefined, signal)];
        return call(
          api.GET("/api/v1/search/collections", {
            params: { query: { q, libraries: ids.join(",") } },
            signal,
          }),
        );
      }),
    );
    return { ids, controller, answer, waiting: 0 };
  }
  return async (id: string, signal: AbortSignal) => {
    if (!usesServerTransport()) return libraryCollectionsPage(id, "title", q, "", undefined, signal);
    const group = (pending ??= batch());
    const slot = group.ids.push(id) - 1;
    if (group.ids.length === 8) pending = undefined;
    group.waiting++;
    const cancel = () => {
      if (--group.waiting === 0) {
        if (pending === group) pending = undefined;
        group.controller.abort();
      }
    };
    signal.addEventListener("abort", cancel);
    try {
      const page = (await group.answer)[slot]!;
      if ("status" in page) throw failureFrom(page.status, page);
      return page;
    } finally {
      signal.removeEventListener("abort", cancel);
    }
  };
}

export function SearchPage({ me }: { me: Me }) {
  const { t } = useTranslation("search");
  const { t: tr } = useTranslation("requests");
  const [params] = useSearchParams();
  const location = useLocation();
  const typed = (params.get("q") ?? "").trim();
  const asked = params.get("kind");
  const beyond = useBeyond();
  const everywhere = beyond && params.get("everywhere") === "1";
  const tabs = useActiveTab();
  usePageTitle(typed === "" ? t("title") : t("window", { query: typed }));
  // Sent once typing pauses, the first letters too.
  const client = useQueryClient();
  // A cached search can restore its selected result immediately on Back.
  const [query, setQuery] = useState(() => (client.getQueryData(["search", typed]) ? typed : ""));
  const recent = useRecent(me.profile.id);
  useEffect(() => {
    const wait = setTimeout(() => setQuery(typed), SEARCH_PAUSE_MS);
    return () => clearTimeout(wait);
  }, [typed]);
  // A search sent with Enter is kept.
  const sent = (location.state as { sent?: boolean } | null)?.sent === true;
  useEffect(() => {
    if (sent && typed) recent.keep(typed);
    // Once per search sent.
  }, [sent, typed, location.key]);
  // Stop observing the old query as soon as typing resumes, before the next pause.
  const enabled = query !== "" && typed === query;
  const found = useQuery({
    queryKey: ["search", enabled ? query : ""],
    queryFn: ({ signal }) => call(api.GET("/api/v1/search", { params: { query: { q: query } }, signal })),
    enabled,
  });

  // Share the library filters and the current profile's playlist cache.
  const libraries = useQuery({ ...librariesQuery, enabled });
  const lists = useQuery({ ...playlistsQuery, enabled, retry: false });
  const searchCollections = collectionSearch(query);
  const pages = useQueries({
    queries: enabled
      ? (libraries.data?.items ?? []).map((library) => ({
          queryKey: ["collections", "library", library.id, "search", query],
          queryFn: ({ signal }: { signal: AbortSignal }) => searchCollections(library.id, signal),
          retry: false,
        }))
      : [],
  });
  const elsewhere = useElsewhereCount(query, everywhere && query === typed);
  if (typed === "") return <Start recent={recent} />;
  if (found.error && !found.data) return <Problem error={found.error} retry={() => void found.refetch()} />;
  if (!found.data || query !== typed) {
    return (
      <div className="search" aria-busy="true">
        <h1 className="sr-only">{t("searching", { query: typed })}</h1>
        <GridSkeleton count={6} />
      </div>
    );
  }
  // Episodes are listed apart, each in its show, opening its row there.
  const titles = found.data.titles.filter((work) => work.kind !== "episode");
  const episodes = found.data.titles.filter((work) => work.kind === "episode" && work.show);
  const { people } = found.data;
  const boxSets = found.data.box_sets ?? [];
  const collections = pages.flatMap((page) => page.data?.items ?? []);
  const playlists = (lists.data?.items ?? []).filter((item) => foundBy(item.title, query));
  const total =
    titles.length + episodes.length + people.length + boxSets.length + collections.length + playlists.length;
  const extras = [lists, libraries, ...pages];
  // Never replace a deep-linked filter with unrelated results while its own request is pending.
  const selected = asked === "playlists" ? [lists] : asked === "collections" ? [libraries, ...pages] : [];
  const failed = selected.find((result) => result.error && !result.data);
  if (failed?.error) {
    // A rejected request gives every library in it the same error. A
    // failure inside a successful answer belongs to just one library.
    const retry = () => selected.forEach((result) => result.error === failed.error && void result.refetch());
    return <Problem error={failed.error} retry={retry} />;
  }
  if (selected.some((result) => result.isPending) || (!total && extras.some((result) => result.isPending)))
    return (
      <div className="search" aria-busy="true">
        <h1 className="sr-only">{t("searching", { query: typed })}</h1>
        <GridSkeleton count={6} />
      </div>
    );
  const problem = extras.find((result) => result.error);
  // One lookup's Try again asks every failed one again.
  const retryExtras = () => extras.forEach((result) => result.error && void result.refetch());
  if (!total && problem?.error) return <Problem error={problem.error} retry={retryExtras} />;
  // A failure after they're shown leaves them shown, and says so above.
  const stale = (
    <Stale className="mb-4" error={found.isRefetchError ? found.error : null} retry={() => void found.refetch()} />
  );
  const searchFrom = location.pathname + location.search;
  if (total === 0 && everywhere) {
    // Nothing in the libraries: what's elsewhere is the page.
    return (
      <div className="search">
        {stale}
        <div className="search-head">
          <div className="search-line">
            <h1>
              <Trans t={t} i18nKey="results" components={{ query: <bdi>{query}</bdi> }} />
            </h1>
            {elsewhere !== undefined && (
              <p className="result-count" role="status">
                {tr("everywhere.noneHere", { elsewhere: tr("everywhere.elsewhere", { count: elsewhere }) })}
              </p>
            )}
          </div>
        </div>
        <Elsewhere query={query} searchFrom={searchFrom} />
      </div>
    );
  }
  if (total === 0) {
    return (
      <>
        {stale}
        <EmptyState
          icon="search"
          title={t("noMatches.title", { query })}
          level={1}
          action={
            beyond ? (
              // Looking beyond the libraries is the way on: it leads, and Edit search follows.
              <span className="flex flex-wrap items-center gap-4">
                <SearchEverywhereLink query={query} alone />
                <button type="button" className="link-button" onClick={editSearch}>
                  {t("noMatches.edit")}
                </button>
              </span>
            ) : (
              <span className="flex flex-wrap items-center gap-4">
                <Button kind="secondary" onClick={editSearch}>
                  {t("noMatches.edit")}
                </Button>
                <Link to="/">{t("noMatches.home")}</Link>
              </span>
            )
          }
        >
          {t("noMatches.hint")}
        </EmptyState>
      </>
    );
  }
  // The kinds found, as a segmented choice with their counts, when there's
  // more than one to choose between.
  const titlesLabel = titles.every((work) => work.kind === "movie")
    ? t("kinds.movies")
    : titles.every((work) => work.kind === "show")
      ? t("kinds.shows")
      : t("kinds.titles");
  const kinds = (
    [
      ["titles", titlesLabel, titles.length],
      ["episodes", t("kinds.episodes"), episodes.length],
      ["people", t("kinds.people"), people.length],
      ["box-sets", t("kinds.boxSets"), boxSets.length],
      ["collections", t("kinds.collections"), collections.length],
      ["playlists", t("kinds.playlists"), playlists.length],
    ] as const
  ).filter(([, , n]) => n > 0);
  const kind = kinds.length > 1 && kinds.some(([key]) => key === asked) ? asked : "all";
  const shows = (key: string) => kind === "all" || kind === key;
  const shown = kind === "all" ? total : (kinds.find(([key]) => key === kind)?.[2] ?? total);
  const base = `/search?q=${encodeURIComponent(query)}${everywhere ? "&everywhere=1" : ""}`;
  const matches = (n: number) => t("matches", { count: n, shown: count(n) });
  return (
    <div className="search">
      {stale}
      <div className="search-head">
        <div className="search-line">
          <h1>
            <Trans t={t} i18nKey="results" components={{ query: <bdi>{query}</bdi> }} />
          </h1>
          <p className="result-count" role="status">
            {kind === "all" ? matches(total) : t("someOf", { shown: count(shown), matches: matches(total) })}
          </p>
        </div>
        {kinds.length > 1 && (
          <nav ref={tabs} className="section-links search-kinds" aria-label={t("show")}>
            {[["all", t("kinds.all"), total] as const, ...kinds].map(([key, label, n]) => (
              <Link
                key={key}
                to={key === "all" ? base : `${base}&kind=${key}`}
                replace
                aria-current={key === kind ? "page" : undefined}
              >
                {label} <small>{count(n)}</small>
              </Link>
            ))}
          </nav>
        )}
      </div>
      {shows("titles") && titles.length > 0 && (
        <section className="search-kind" aria-label={titlesLabel}>
          <h2>{titlesLabel}</h2>
          <ul className="poster-grid" role="list">
            {titles.map((work) => (
              // Opening a result keeps the search.
              <li key={work.id} onClickCapture={() => recent.keep(query)}>
                <PosterCard work={work} searchFrom={searchFrom} />
              </li>
            ))}
          </ul>
        </section>
      )}
      {shows("episodes") && episodes.length > 0 && (
        <section className="search-kind" aria-label={t("kinds.episodes")}>
          <h2>{t("kinds.episodes")}</h2>
          <ul className="episode-hits" role="list">
            {episodes.map((work) => {
              const place = work.show!;
              const code = place.season != null ? episodeCode(place.season, place.number, place.also_numbers) : null;
              // Named as its season's row is, so what was typed is there whichever of two in one file it named.
              const titles = [work.title, ...(work.also_titles ?? [])];
              const title = titlesTogether(work.title, work.also_titles);
              const line = code ? t("episode.line", { code, title }) : title;
              return (
                <li key={work.id} onClickCapture={() => recent.keep(query)}>
                  <Link
                    className="episode-hit"
                    state={{ searchFrom }}
                    to={episodePath(place.id, place.season ?? 1, place.number)}
                    aria-label={t("episode.label", { show: place.title, line })}
                  >
                    <span className="episode-hit-still">
                      {work.poster ? (
                        <Picture src={work.poster.address} width={work.poster.width} height={work.poster.height} />
                      ) : (
                        <Icon name="tv" />
                      )}
                    </span>
                    <span className="episode-hit-text">
                      <strong>
                        <bdi>{place.title}</bdi>
                      </strong>
                      <small>
                        <NamesIn text={line} names={titles.filter((name) => directionOf(name) === "rtl")} />
                      </small>
                    </span>
                  </Link>
                </li>
              );
            })}
          </ul>
        </section>
      )}
      {shows("people") && people.length > 0 && (
        <section className="search-kind" aria-label={t("kinds.people")}>
          <h2>{t("kinds.people")}</h2>
          <ul className="people-grid" role="list">
            {people.map((person) => {
              const known = knownAs(person.role);
              const works = t("titles", { count: person.works, shown: count(person.works) });
              return (
                <li key={person.id} onClickCapture={() => recent.keep(query)}>
                  <Link
                    className="person-card"
                    to={`/people/${person.id}`}
                    state={{
                      searchFrom,
                      from: { href: kind === "all" ? base : `${base}&kind=${kind}`, label: t("title") },
                    }}
                    aria-label={t("person.label", { name: person.name, known, works })}
                  >
                    <Portrait name={person.name} photo={person.photo} className="person-card-photo" />
                    <strong>{person.name}</strong>
                    <small>{t("person.line", { known, works })}</small>
                  </Link>
                </li>
              );
            })}
          </ul>
        </section>
      )}
      {shows("box-sets") && boxSets.length > 0 && (
        <section className="search-kind" aria-label={t("kinds.boxSets")}>
          <h2>{t("kinds.boxSets")}</h2>
          <ul className="poster-grid" role="list">
            {boxSets.map((set) => (
              <li key={set.id} onClickCapture={() => recent.keep(query)}>
                <BoxSetCard set={set} searchFrom={searchFrom} />
              </li>
            ))}
          </ul>
        </section>
      )}
      {shows("collections") && collections.length > 0 && (
        <section className="search-kind" aria-label={t("kinds.collections")}>
          <h2>{t("kinds.collections")}</h2>
          <ul className="poster-grid" role="list">
            {collections.map((collection) => (
              <li key={collection.id} onClickCapture={() => recent.keep(query)}>
                <CollectionCard
                  collection={collection}
                  libraryKind={libraries.data?.items.find((l) => l.id === collection.library)?.kind}
                  searchFrom={searchFrom}
                />
              </li>
            ))}
          </ul>
        </section>
      )}
      {shows("playlists") && playlists.length > 0 && (
        <section className="search-kind" aria-label={t("kinds.playlists")}>
          <h2>{t("kinds.playlists")}</h2>
          <PlaylistRows items={playlists} searchFrom={searchFrom} onSelect={() => recent.keep(query)} />
        </section>
      )}
      {problem?.error && <Stale error={problem.error} retry={retryExtras} />}
      {beyond &&
        (everywhere ? <Elsewhere query={query} searchFrom={searchFrom} /> : <SearchEverywhereLink query={query} />)}
    </div>
  );
}

/** Back to the search field, its words chosen, to change them. */
function editSearch() {
  const field = document.getElementById(searchFieldId);
  if (field instanceof HTMLInputElement) {
    field.focus();
    field.select();
  }
}

/** With nothing typed: the recent searches, then the libraries to browse. */
function Start({ recent }: { recent: ReturnType<typeof useRecent> }) {
  const { t } = useTranslation("search");
  const libraries = useQuery(librariesQuery);
  const [cleared, setCleared] = useState<string[]>([]);
  return (
    <div className="search">
      <h1>{t("title")}</h1>
      <p className="search-hint">{t("start.hint")}</p>
      {(recent.recent.length > 0 || cleared.length > 0) && (
        <section className="search-recent" aria-labelledby="recent-heading">
          <div className="heading">
            <h2 id="recent-heading">{t("start.recent")}</h2>
            <button
              type="button"
              className="recent-clear"
              onClick={() => {
                if (cleared.length) {
                  recent.restore(cleared);
                  setCleared([]);
                } else {
                  setCleared(recent.recent);
                  recent.clear();
                }
              }}
            >
              {cleared.length ? t("start.undo") : t("start.clearAll")}
            </button>
          </div>
          <ul className="recent-list">
            {recent.recent.map((q) => (
              <li key={q}>
                <Link data-page-start="" to={`/search?q=${encodeURIComponent(q)}`}>
                  <Icon name="clock" />
                  <bdi>{q}</bdi>
                </Link>
                <button
                  type="button"
                  aria-label={t("start.removeQuery", { query: q })}
                  title={t("start.remove")}
                  onClick={() => recent.remove(q)}
                >
                  <Icon name="close" />
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {libraries.data && libraries.data.items.length > 0 && (
        <section className="search-browse" aria-labelledby="browse-heading">
          <h2 id="browse-heading">{t("start.browse")}</h2>
          <p className="browse-links">
            {libraries.data.items.map((library) => (
              <Link key={library.id} to={libraryHome(library)}>
                <Icon name={kindIcon(library.kind)} />
                {library.name}
              </Link>
            ))}
          </p>
        </section>
      )}
    </div>
  );
}
