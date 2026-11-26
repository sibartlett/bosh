// Home (specs/web.md#home, DESIGN.md#shelf-and-grid): the rows the server
// composes, in its order; a row kind the client doesn't know is skipped.
// The most recent thing in progress leads as the hero, the rest of
// Continue Watching follows, each removable with an Undo line under its
// heading, then each library's Recently Added. While a library is scanned,
// what it finds arrives as it goes; its end brings the rest
// (shell/events.tsx).
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { api, call, type HomeRow, type Me, type WorkInfo } from "./api";
import { AddLibrary } from "./addLibrary";
import { duration } from "./format";
import { PlayButton } from "./play";
import { isAdmin, librariesQuery, useScanning } from "./shell";
import { fillEvery, Picture, PosterCard, Shelf, ShelfSkeleton } from "./browse";
import { HomeScanStatus, useArrivals } from "./scanStatus";
import { EmptyState, Icon, Problem, Skeleton, Stale } from "./ui";
import { hideFromContinue, refreshWatchState } from "./watchState";

export const homeQuery = { queryKey: ["home"], queryFn: () => call(api.GET("/api/v1/home")) };

/** The row kinds this client draws. */
const known = new Set<string>(["continue_watching", "recently_added"]);

export function HomePage({ me }: { me: Me }) {
  const libraries = useQuery(librariesQuery);
  const scanning = useScanning();
  const home = useQuery({ ...homeQuery, refetchInterval: scanning.size > 0 ? fillEvery : false });
  const arrived = useArrivals(home.data?.rows.flatMap((row) => row.items.map((work) => work.id)), scanning.size > 0);
  // A failure after they're shown leaves them shown, and says so above.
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
  const stale = (
    <Stale
      className="mb-4"
      error={home.isRefetchError ? home.error : libraries.isRefetchError ? libraries.error : null}
      retry={() => {
        if (home.isRefetchError) void home.refetch();
        if (libraries.isRefetchError) void libraries.refetch();
      }}
    />
  );
  if (libraries.data.items.length === 0) {
    return (
      <div className="home">
        <h1 className="sr-only">Home</h1>
        {stale}
        <EmptyState icon="libraries" title="Nothing to watch yet" action={isAdmin(me) && <AddLibrary kind="primary" />}>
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
        {stale}
        <HomeScanStatus me={me} />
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
      {stale}
      <HomeScanStatus me={me} />
      {hero && <Hero work={hero} />}
      {rows.map((row) => {
        const items = row === first && hero ? row.items.slice(1) : row.items;
        // Kept while it's empty, for the Undo of the last one taken off.
        if (row.kind === "continue_watching") return <ContinueRow key={row.kind} row={row} items={items} arrived={arrived} />;
        if (items.length === 0) return null;
        return <Row key={`${row.kind}-${row.library ?? ""}`} row={row} items={items} arrived={arrived} />;
      })}
      {isAdmin(me) && (
        <div className="add-library">
          <AddLibrary />
        </div>
      )}
    </div>
  );
}

/** A library row's link to the whole library: "All movies", for a movie library. */
const allOf: Record<string, string> = { movies: "All movies", shows: "All shows" };

function Row({ row, items, arrived }: { row: HomeRow; items: WorkInfo[]; arrived: (id: string) => boolean }) {
  const libraries = useQuery(librariesQuery);
  const kind = libraries.data?.items.find((library) => library.id === row.library)?.kind;
  const more = row.library ? { to: `/libraries/${row.library}`, label: (kind && allOf[kind]) || "See all" } : undefined;
  return (
    <Shelf title={row.title} more={more}>
      {items.map((work) => (
        <PosterCard key={work.id} work={work} arriving={arrived(work.id)} />
      ))}
    </Shelf>
  );
}

/** What taking a work off Continue Watching did, said under its heading. */
type Removed = { work: string; title: string } | { undone: true } | { problem: string };

/**
 * Continue Watching (DESIGN.md#shelf-and-grid): each work with a × that
 * takes it off without marking it watched, until it's played again, and
 * Undo under the heading. Focus goes on to the next work, or to Undo.
 */
function ContinueRow({ row, items, arrived }: { row: HomeRow; items: WorkInfo[]; arrived: (id: string) => boolean }) {
  const client = useQueryClient();
  const [removed, setRemoved] = useState<Removed | null>(null);
  // Where focus goes once the row has drawn without the work taken off.
  const [focusNext, setFocusNext] = useState<string | null>(null);
  const shelf = useRef<HTMLDivElement>(null);
  const undoButton = useRef<HTMLButtonElement>(null);
  const hide = useMutation({
    mutationFn: ({ work, hidden }: { work: string; title: string; hidden: boolean }) => hideFromContinue(work, hidden),
    onMutate: async ({ work, hidden }) => {
      if (!hidden) return { before: undefined };
      // Off at once; the server's Home follows.
      await client.cancelQueries({ queryKey: homeQuery.queryKey });
      const before = client.getQueryData<{ rows: HomeRow[] }>(homeQuery.queryKey);
      if (before) {
        const rows = before.rows.map((r) => (r.kind === "continue_watching" ? { ...r, items: r.items.filter((w) => w.id !== work) } : r));
        client.setQueryData(homeQuery.queryKey, { ...before, rows });
      }
      return { before };
    },
    onSuccess: (_, { work, hidden }) => {
      if (!hidden) setRemoved({ undone: true });
      refreshWatchState(client, work);
    },
    onError: (error, _, context) => {
      if (context?.before) client.setQueryData(homeQuery.queryKey, context.before);
      setRemoved({ problem: error.message });
      setFocusNext(null);
    },
  });
  useEffect(() => {
    if (focusNext === null) return;
    const next = shelf.current?.querySelector<HTMLElement>(`[data-work="${focusNext}"] a`);
    if (next) {
      next.focus();
      setFocusNext(null);
    } else if (focusNext === "") {
      undoButton.current?.focus();
      setFocusNext(null);
    }
    // Else a work put back: focus goes to it once Home has it again.
  }, [focusNext, items]);
  if (items.length === 0 && removed === null) return null;
  const note = (
    <p className="row-note" role="status">
      {removed && "work" in removed && (
        <>
          Removed <bdi>{removed.title}</bdi>.{" "}
          <button
            ref={undoButton}
            type="button"
            className="link-button"
            onClick={() => {
              hide.mutate({ work: removed.work, title: removed.title, hidden: false });
              // Back on the row once it's put back; until then, the row.
              setFocusNext(removed.work);
            }}
          >
            Undo
          </button>
        </>
      )}
      {removed && "undone" in removed && "Put back."}
      {removed && "problem" in removed && removed.problem}
    </p>
  );
  return (
    <div ref={shelf}>
      <Shelf title={row.title} note={note}>
        {items.map((work, i) => (
          <div key={work.id} className="resume-item" data-work={work.id}>
            <PosterCard work={work} arriving={arrived(work.id)} />
            <button
              type="button"
              className="resume-hide"
              aria-label={`Remove ${work.title} from Continue Watching`}
              title="Remove from Continue Watching"
              onClick={() => {
                const next = items[i + 1] ?? items[i - 1];
                setRemoved({ work: work.id, title: work.title });
                setFocusNext(next?.id ?? "");
                hide.mutate({ work: work.id, title: work.title, hidden: true });
              }}
            >
              <Icon name="close" />
            </button>
          </div>
        ))}
      </Shelf>
    </div>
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
        <h2 className="hero-title">
          <Link to={`/works/${work.id}`}>
            <bdi>{work.title}</bdi>
          </Link>
        </h2>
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
