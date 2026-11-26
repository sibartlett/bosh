// Search (specs/web.md#search, DESIGN.md#the-shell): what the words in the
// top bar find as they're typed, best first, the posters leading; with
// nothing typed, the recent searches and the libraries to browse. Titles,
// then people credited in them; channels and collections join them, each
// under its own heading.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Link, useLocation, useSearchParams } from "react-router";
import { api, call, type Me } from "./api";
import { librariesQuery, searchFieldId } from "./shell";
import { GridSkeleton, PosterCard } from "./browse";
import { knownAs, Portrait } from "./person";
import { Button, EmptyState, Icon, kindIcon, Problem, Stale } from "./ui";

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
      save([words, ...now.filter((r) => r.toLowerCase() !== words.toLowerCase())].slice(0, RECENT_AT_MOST));
    },
    remove: (q: string) => save(read().filter((r) => r !== q)),
    clear: () => save([]),
  };
}

export function SearchPage({ me }: { me: Me }) {
  const [params] = useSearchParams();
  const location = useLocation();
  const typed = (params.get("q") ?? "").trim();
  const asked = params.get("kind");
  // Sent once typing pauses, the first letters too.
  const [query, setQuery] = useState("");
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
  const found = useQuery({
    queryKey: ["search", query],
    queryFn: () => call(api.GET("/api/v1/search", { params: { query: { q: query } } })),
    enabled: query !== "",
  });

  if (typed === "") return <Start recent={recent} />;
  if (found.error && !found.data) return <Problem error={found.error} retry={() => void found.refetch()} />;
  if (!found.data || query !== typed) {
    return (
      <div className="search" aria-busy="true">
        <h1 className="sr-only">Searching for “{typed}”</h1>
        <GridSkeleton count={6} />
      </div>
    );
  }
  const { titles, people } = found.data;
  const total = titles.length + people.length;
  // A failure after they're shown leaves them shown, and says so above.
  const stale = <Stale className="mb-4" error={found.isRefetchError ? found.error : null} retry={() => void found.refetch()} />;
  if (total === 0) {
    return (
      <>
        {stale}
        <EmptyState
          icon="search"
          title={`No matches for “${query}”`}
          level={1}
          action={
            <span className="flex flex-wrap items-center gap-4">
              <Button kind="secondary" onClick={editSearch}>
                Edit search
              </Button>
              <Link to="/">Go to Home</Link>
            </span>
          }
        >
          Try a few words from a film's name, its year, or someone in it.
        </EmptyState>
      </>
    );
  }
  // The kinds found, as a segmented choice with their counts, when there's
  // more than one to choose between.
  const titlesLabel = titles.every((t) => t.kind === "movie") ? "Movies" : "Titles";
  const kinds = (
    [
      ["titles", titlesLabel, titles.length],
      ["people", "People", people.length],
    ] as const
  ).filter(([, , n]) => n > 0);
  const kind = kinds.length > 1 && kinds.some(([key]) => key === asked) ? asked : "all";
  const shows = (key: string) => kind === "all" || kind === key;
  const shown = kind === "all" ? total : (kinds.find(([key]) => key === kind)?.[2] ?? total);
  const base = `/search?q=${encodeURIComponent(query)}`;
  const matches = (n: number) => (n === 1 ? "1 match" : `${n} matches`);
  return (
    <div className="search">
      {stale}
      <div className="search-head">
        <div className="search-line">
          <h1>
            Results for “<bdi>{query}</bdi>”
          </h1>
          <p className="result-count" role="status">
            {kind === "all" ? matches(total) : `${shown} of ${matches(total)}`}
          </p>
        </div>
        {kinds.length > 1 && (
          <nav className="section-links search-kinds" aria-label="Show">
            {[["all", "All", total] as const, ...kinds].map(([key, label, n]) => (
              <Link key={key} to={key === "all" ? base : `${base}&kind=${key}`} replace aria-current={key === kind ? "page" : undefined}>
                {label} <small>{n}</small>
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
                <PosterCard work={work} />
              </li>
            ))}
          </ul>
        </section>
      )}
      {shows("people") && people.length > 0 && (
        <section className="search-kind" aria-label="People">
          <h2>People</h2>
          <ul className="people-grid" role="list">
            {people.map((person) => {
              const label = `${knownAs(person.role)} · ${person.works === 1 ? "1 title" : `${person.works} titles`}`;
              return (
                <li key={person.id} onClickCapture={() => recent.keep(query)}>
                  <Link
                    className="person-card"
                    to={`/people/${person.id}`}
                    state={{ from: { href: kind === "all" ? base : `${base}&kind=${kind}`, label: "Search" } }}
                    aria-label={`${person.name}, ${label.replace(" · ", ", ")}`}
                  >
                    <Portrait name={person.name} photo={person.photo} className="person-card-photo" />
                    <strong>{person.name}</strong>
                    <small>{label}</small>
                  </Link>
                </li>
              );
            })}
          </ul>
        </section>
      )}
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
  const libraries = useQuery(librariesQuery);
  return (
    <div className="search">
      <h1>Search</h1>
      <p className="search-hint">Type in the search field above: a film's name, or a few words of it.</p>
      {recent.recent.length > 0 && (
        <section className="search-recent" aria-labelledby="recent-heading">
          <div className="heading">
            <h2 id="recent-heading">Recent searches</h2>
            <button type="button" className="recent-clear" onClick={recent.clear}>
              Clear all
            </button>
          </div>
          <ul className="recent-list">
            {recent.recent.map((q) => (
              <li key={q}>
                <Link to={`/search?q=${encodeURIComponent(q)}`}>
                  <Icon name="clock" />
                  <bdi>{q}</bdi>
                </Link>
                <button type="button" aria-label={`Remove “${q}” from recent searches`} title="Remove" onClick={() => recent.remove(q)}>
                  <Icon name="close" />
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {libraries.data && libraries.data.items.length > 0 && (
        <section className="search-browse" aria-labelledby="browse-heading">
          <h2 id="browse-heading">Browse</h2>
          <p className="browse-links">
            {libraries.data.items.map((library) => (
              <Link key={library.id} to={`/libraries/${library.id}`}>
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
