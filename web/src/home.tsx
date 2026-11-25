// Home (specs/web.md#home, DESIGN.md#shelf-and-grid): the rows the server
// composes, in its order; a row kind the client doesn't know is skipped.
// The most recent thing in progress leads as the hero, the rest of
// Continue Watching follows, then each library's Recently Added.
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, call, type HomeRow, type Me, type WorkInfo } from "./api";
import { AddLibrary } from "./addLibrary";
import { duration } from "./format";
import { PlayButton } from "./play";
import { isAdmin, librariesQuery } from "./shell";
import { Picture, PosterCard, Shelf, ShelfSkeleton, useFilling } from "./browse";
import { EmptyState, Problem, Skeleton } from "./ui";

export const homeQuery = { queryKey: ["home"], queryFn: () => call(api.GET("/api/v1/home")) };

/** The row kinds this client draws. */
const known = new Set<string>(["continue_watching", "recently_added"]);

export function HomePage({ me }: { me: Me }) {
  const libraries = useQuery(librariesQuery);
  // Only films are read for now: another kind's library stays empty.
  const ids = libraries.data?.items.filter((l) => l.kind === "movies").map((l) => l.id) ?? [];
  // Another library added starts asking again.
  const filling = useFilling(ids.join());
  const home = useQuery({
    ...homeQuery,
    // A library with nothing of it here yet: what its first reading finds
    // arrives as it goes.
    refetchInterval: (query) => {
      const rows = query.state.data?.rows.filter((row) => row.kind === "recently_added" && row.items.length > 0);
      if (!rows) return false;
      const waiting = ids.some((id) => !rows.some((row) => row.library === id));
      return filling(waiting, rows.map((row) => `${row.library ?? ""}:${row.items.map((w) => w.id).join()}`).join("|"));
    },
  });
  // A failure after they're shown leaves them shown.
  if (home.error && !home.data) return <Problem error={home.error} retry={() => void home.refetch()} />;
  if (libraries.error && !libraries.data) return <Problem error={libraries.error} retry={() => void libraries.refetch()} />;
  if (!home.data || !libraries.data) {
    return (
      <div className="home" aria-busy="true">
        <h1 className="sr-only">Home</h1>
        <Skeleton className="hero" />
        <ShelfSkeleton />
      </div>
    );
  }
  const rows = home.data.rows.filter((row) => known.has(row.kind) && row.items.length > 0);
  if (libraries.data.items.length === 0) {
    return (
      <div className="home">
        <h1 className="sr-only">Home</h1>
        <EmptyState icon="libraries" title="No libraries yet" action={isAdmin(me) && <AddLibrary kind="primary" />}>
          {isAdmin(me)
            ? "Add a library from a folder of films on this server, and Bosh reads it."
            : "Libraries come from whoever runs this server. Ask them to add one."}
        </EmptyState>
      </div>
    );
  }
  if (rows.length === 0) {
    return (
      <div className="home">
        <h1 className="sr-only">Home</h1>
        <EmptyState icon="movie" title="Nothing here yet" action={isAdmin(me) && <AddLibrary />}>
          Works arrive here as their libraries are read. A first look takes a few minutes.
        </EmptyState>
      </div>
    );
  }
  const first = rows[0];
  const hero = first?.kind === "continue_watching" ? first.items[0] : undefined;
  return (
    <div className="home">
      <h1 className="sr-only">Home</h1>
      {hero && <Hero work={hero} />}
      {rows.map((row) => {
        const items = row === first && hero ? row.items.slice(1) : row.items;
        if (items.length === 0) return null;
        return <Row key={`${row.kind}-${row.library ?? ""}`} row={row} items={items} />;
      })}
      {isAdmin(me) && (
        <div className="add-library">
          <AddLibrary />
        </div>
      )}
    </div>
  );
}

function Row({ row, items }: { row: HomeRow; items: WorkInfo[] }) {
  const more = row.library ? { to: `/libraries/${row.library}`, label: "See all" } : undefined;
  return (
    <Shelf title={row.title} more={more}>
      {items.map((work) => (
        <PosterCard key={work.id} work={work} />
      ))}
    </Shelf>
  );
}

/**
 * The hero (DESIGN.md#hero-and-banner): the most recent thing in progress,
 * its backdrop on night, its title, meta and story, Resume with its place,
 * and a quiet Details.
 */
function Hero({ work }: { work: WorkInfo }) {
  const runtime = work.resume?.duration_ms ? duration(work.resume.duration_ms) : null;
  return (
    <section className="hero" aria-label={`Continue ${work.title}`}>
      {work.backdrop && <Picture className="backdrop" src={work.backdrop.address} eager />}
      <div className="hero-copy">
        <p className="hero-title">
          <bdi>{work.title}</bdi>
        </p>
        <p className="film-meta">{[work.year, runtime].filter((part) => part != null).join(" · ")}</p>
        {work.summary && (
          <p className="summary" dir="auto">
            {work.summary}
          </p>
        )}
        <div className="hero-actions">
          <PlayButton work={work.id} title={work.title} resume={work.resume} available={work.available} onArt />
          <Link className="detail-link" to={`/works/${work.id}`}>
            Details
          </Link>
        </div>
      </div>
    </section>
  );
}
