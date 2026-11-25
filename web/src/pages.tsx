// The pages in the shell, thin until the browsing pages come
// (specs/web.md#home, #libraries, #search): Home lists the libraries, a
// library lists its works, and search lists the titles it finds.
import { useMutation, useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Link, useParams, useSearchParams } from "react-router";
import { AddLibrary } from "./addLibrary";
import { api, call, type Me } from "./api";
import { isAdmin, librariesQuery } from "./shell";
import { Button, EmptyState, Icon, kindIcon, Notice, Problem, Skeleton } from "./ui";
import { WorkList } from "./works";

const pageTitle = "font-display text-title";

/** Rows of bones in a list's shape, while it loads. */
function ListSkeleton() {
  return (
    <div aria-hidden="true" className="flex flex-col gap-3">
      {Array.from({ length: 4 }, (_, i) => (
        <Skeleton key={i} className="h-14 w-full" />
      ))}
    </div>
  );
}

export function HomePage({ me }: { me: Me }) {
  const libraries = useQuery(librariesQuery);
  const admin = isAdmin(me);
  return (
    <div className="flex flex-col gap-section" aria-busy={libraries.isPending || undefined}>
      <h1 className={pageTitle}>Home</h1>
      {libraries.error && <Problem error={libraries.error} retry={() => void libraries.refetch()} />}
      {libraries.isPending && <ListSkeleton />}
      {libraries.data &&
        (libraries.data.items.length === 0 ? (
          <EmptyState
            icon="libraries"
            title="No libraries yet."
            action={admin && <AddLibrary kind="primary" />}
          >
            {admin
              ? "Add a library: a folder of films on the server's computer. Bosh reads it and fills Home."
              : "The server's owner adds libraries; ask them to add one."}
          </EmptyState>
        ) : (
          <section className="flex flex-col gap-stack">
            <h2 className="font-display text-subheading">Libraries</h2>
            <ul className="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-grid">
              {libraries.data.items.map((library) => (
                <li key={library.id}>
                  <Link
                    to={`/libraries/${library.id}`}
                    className="flex min-h-16 items-center gap-3 rounded-md bg-sunken px-4 text-md text-ink no-underline hover:bg-well"
                  >
                    <span className="grid size-10 place-items-center rounded-full bg-tint-soft text-primary-soft">
                      <Icon name={kindIcon(library.kind)} className="size-5" />
                    </span>
                    {library.name}
                  </Link>
                </li>
              ))}
            </ul>
            {admin && (
              <div>
                <AddLibrary />
              </div>
            )}
          </section>
        ))}
    </div>
  );
}

/** A library's page, afresh for each library. */
export function LibraryPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  return <Library key={id} id={id} me={me} />;
}

/** A library's works, which a scan fills in as it goes. */
function Library({ id, me }: { id: string; me: Me }) {
  const libraries = useQuery(librariesQuery);
  const library = libraries.data?.items.find((l) => l.id === id);
  const works = useQuery({
    queryKey: ["works", id],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}/works", { params: { path: { id }, query: { limit: 200 } } })),
    refetchInterval: 5000,
  });
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id } } })),
  });
  // Only films are read for now.
  const scannable = isAdmin(me) && library?.kind === "movies";
  return (
    <div className="flex flex-col gap-stack" aria-busy={works.isPending || undefined}>
      <div className="flex flex-wrap items-end justify-between gap-4">
        <h1 className={pageTitle}>{library?.name ?? "Library"}</h1>
        {scannable && (
          <Button icon="refresh" onClick={() => scan.mutate()} busy={scan.isPending && "Asking…"}>
            Scan now
          </Button>
        )}
      </div>
      {scan.isSuccess && <Notice tone="good" title="Scan queued." />}
      {scan.error && <Problem error={scan.error} />}
      {works.error && <Problem error={works.error} retry={() => void works.refetch()} />}
      {works.isPending && <ListSkeleton />}
      {works.data &&
        (works.data.items.length === 0 ? (
          <EmptyState icon={kindIcon(library?.kind ?? "")} title="Nothing here yet.">
            {scannable ? "Scan now reads the library's folders." : "Titles show here as the server reads the library."}
          </EmptyState>
        ) : (
          <>
            <p className="text-muted">
              {works.data.total} {works.data.total === 1 ? "title" : "titles"}
            </p>
            <WorkList works={works.data.items} />
          </>
        ))}
    </div>
  );
}

/** Where Settings goes, until it's built. */
export function SettingsPlaceholder() {
  return (
    <EmptyState level={1} icon="settings" title="Settings">
      Settings aren't here yet.
    </EmptyState>
  );
}

/** How long typing pauses before a search is sent. */
const searchPause = 250;

/** What the top bar's field finds, as the person types (specs/web.md#search). */
export function SearchPage() {
  const [params] = useSearchParams();
  const typed = (params.get("q") ?? "").trim();
  // From nothing, so the first letter typed elsewhere, which opened this
  // page, isn't searched for by itself.
  const [query, setQuery] = useState("");
  useEffect(() => {
    const wait = setTimeout(() => setQuery(typed), searchPause);
    return () => clearTimeout(wait);
  }, [typed]);
  const found = useQuery({
    queryKey: ["search", query],
    queryFn: () => call(api.GET("/api/v1/search", { params: { query: { q: query } } })),
    enabled: query !== "",
  });
  if (typed === "" && query === "") {
    return (
      <EmptyState level={1} icon="search" title="Search">
        Type in the field above to find titles in your libraries.
      </EmptyState>
    );
  }
  return (
    <section aria-label="Titles found" aria-busy={found.isPending || undefined} className="flex flex-col gap-stack">
      {found.error && <Problem error={found.error} retry={() => void found.refetch()} />}
      {found.isPending && <ListSkeleton />}
      {found.data &&
        (found.data.titles.length === 0 ? (
          <EmptyState level={1} icon="search" title={`Nothing found for “${query}”.`}>
            Try fewer words, or another spelling.
          </EmptyState>
        ) : (
          <>
            <h1 className="text-lg">
              Results for “{query}” <span className="text-muted">{found.data.titles.length}</span>
            </h1>
            <WorkList works={found.data.titles} />
          </>
        ))}
    </section>
  );
}
