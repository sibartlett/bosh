// Home (specs/web.md#home, DESIGN.md#shelf-and-grid): the rows the server
// composes, in its order; a row kind the client doesn't know is skipped.
// The most recent thing in progress leads as the hero, the rest of
// Continue Watching follows, each removable with an Undo line under its
// heading, then My List's newest, then each library's Recently Added. While a library is scanned,
// what it finds arrives as it goes; its end brings the rest
// (shell/events.tsx).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, type HomeRow, type Me, type WorkInfo } from "./api";
import { AddLibrary } from "./addLibrary";
import { duration } from "./format";
import { PlayButton } from "./play";
import { isAdmin, librariesQuery, useScanning } from "./shell";
import { fillEvery, Picture, PosterCard, Shelf, ShelfSkeleton } from "./browse";
import { HomeMovingIn } from "./movingIn/HomeLine";
import { HomeScanStatus, useArrivals } from "./scanStatus";
import { EmptyState, Icon, Problem, Skeleton, Stale } from "./ui";
import { hideFromContinue, refreshWatchState } from "./watchState";
import { EpisodeCard, episodeLine, episodeOf, MovieResumeCard } from "./shows/cards";
import { episodePath } from "./shows/episodes";

export const homeQuery = { queryKey: ["home"], queryFn: () => call(api.GET("/api/v1/home")) };

/** How often Home asks again while a move from Plex is on its way. */
const movingEvery = 30_000;

/** The row kinds this client draws. */
const known = new Set<string>(["continue_watching", "my_list", "recently_added", "collection"]);

export function HomePage({ me }: { me: Me }) {
  const { t } = useTranslation(["home", "collections"]);
  const libraries = useQuery(librariesQuery);
  const scanning = useScanning();
  // While a move from Plex is on its way, asked again now and then: a profile whose history is coming hears no events of it.
  const home = useQuery({ ...homeQuery, refetchInterval: (query) => (scanning.size > 0 ? fillEvery : query.state.data?.moving_in ? movingEvery : false) });
  const arrived = useArrivals(
    home.data?.rows.flatMap((row) => row.items.map((work) => work.id)),
    scanning.size > 0,
  );
  // A failure after they're shown leaves them shown, and says so above.
  if (home.error && !home.data) return <Problem error={home.error} retry={() => void home.refetch()} />;
  if (libraries.error && !libraries.data) return <Problem error={libraries.error} retry={() => void libraries.refetch()} />;
  if (!home.data || !libraries.data) {
    return (
      <div className="home" aria-busy="true">
        <h1 className="sr-only">{t("title")}</h1>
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
        <h1 className="sr-only">{t("title")}</h1>
        {stale}
        <HomeMovingIn line={home.data.moving_in} />
        <EmptyState icon="libraries" title={t("noLibraries.title")} action={isAdmin(me) && <AddLibrary kind="primary" />}>
          {isAdmin(me) ? t("noLibraries.admin") : me.server?.owner ? t("noLibraries.memberNamed", { owner: me.server.owner }) : t("noLibraries.member")}
        </EmptyState>
      </div>
    );
  }
  if (rows.length === 0) {
    return (
      <div className="home">
        <h1 className="sr-only">{t("title")}</h1>
        {stale}
        <HomeMovingIn line={home.data.moving_in} />
        <HomeScanStatus me={me} />
        <EmptyState icon="movie" title={t("empty.title")} action={isAdmin(me) && <AddLibrary />}>
          {t("empty.body")}
        </EmptyState>
      </div>
    );
  }
  const first = rows[0];
  const hero = first?.kind === "continue_watching" ? first.items[0] : undefined;
  return (
    <div className="home">
      <h1 className="sr-only">{t("title")}</h1>
      {stale}
      <HomeMovingIn line={home.data.moving_in} />
      <HomeScanStatus me={me} />
      {hero && <Hero work={hero} />}
      {rows.map((row) => {
        const items = row === first && hero ? row.items.slice(1) : row.items;
        // Kept while it's empty, for the Undo of the last one taken off.
        if (row.kind === "continue_watching") return <ContinueRow key={row.kind} row={row} items={items} arrived={arrived} />;
        if (items.length === 0) return null;
        return <Row key={`${row.kind}-${row.library ?? ""}-${row.collection ?? ""}`} row={row} items={items} arrived={arrived} />;
      })}
      {isAdmin(me) && (
        <div className="add-library">
          <AddLibrary />
          <Link className="cl-arrange-link" to="/rows/home">
            <Icon name="sliders" />
            {t("collections:rows.arrangeHome")}
          </Link>
        </div>
      )}
    </div>
  );
}

function Row({ row, items, arrived }: { row: HomeRow; items: WorkInfo[]; arrived: (id: string) => boolean }) {
  const { t } = useTranslation(["home", "myList", "collections"]);
  const libraries = useQuery(librariesQuery);
  const kind = libraries.data?.items.find((library) => library.id === row.library)?.kind;
  // A library row's link to the whole library: "All movies", for a movie library.
  const label = kind === "movies" ? t("allMovies") : kind === "shows" ? t("allShows") : t("seeAll");
  // My List's link to the whole list: "All of My List".
  const more = row.kind === "my_list"
    ? { to: "/my-list", label: t("myList:all") }
    : row.collection
      ? { to: `/collections/${row.collection}`, label: t("collections:viewCollection") }
      : row.library ? { to: `/libraries/${row.library}`, label } : undefined;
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
  const { t } = useTranslation("home");
  const [removed, setRemoved] = useState<Removed | null>(null);
  // Where focus goes once the row has drawn: a work, "" for Undo, or the note.
  const [focusNext, setFocusNext] = useState<string | null>(null);
  const shelf = useRef<HTMLDivElement>(null);
  const undoButton = useRef<HTMLButtonElement>(null);
  const noteRef = useRef<HTMLParagraphElement>(null);
  // Each work's last request, so Undo goes after the × it undoes.
  const pending = useRef(new Map<string, Promise<unknown>>());
  const send = (work: string, hidden: boolean) => {
    const after = (pending.current.get(work) ?? Promise.resolve()).catch(() => undefined);
    const request = after.then(() => hideFromContinue(work, hidden));
    pending.current.set(work, request);
    return request;
  };
  const failed = (error: unknown) => {
    // Home as the server has it, whatever else was taken off meanwhile.
    void client.invalidateQueries({ queryKey: homeQuery.queryKey });
    setRemoved({ problem: error instanceof Error ? error.message : String(error) });
    setFocusNext(null);
  };
  const takeOff = (work: WorkInfo, next: string) => {
    // Off at once; the server's Home follows.
    void client.cancelQueries({ queryKey: homeQuery.queryKey });
    client.setQueryData<{ rows: HomeRow[] }>(
      homeQuery.queryKey,
      (before) => before && { ...before, rows: before.rows.map((r) => (r.kind === "continue_watching" ? { ...r, items: r.items.filter((w) => w.id !== work.id) } : r)) },
    );
    setRemoved({ work: work.id, title: work.title });
    setFocusNext(next);
    send(work.id, true).then(() => refreshWatchState(client, work.id), failed);
  };
  const putBack = (work: string) => {
    send(work, false)
      .then(() => refreshWatchState(client, work))
      .then(() => {
        setRemoved({ undone: true });
        // On the work once Home has it again; else the note.
        setFocusNext(work);
      }, failed);
  };
  useEffect(() => {
    if (focusNext === null) return;
    setFocusNext(null);
    const find = () => (focusNext ? shelf.current?.querySelector<HTMLElement>(`[data-work="${focusNext}"] :is(a, .resume-card)`) : null);
    const next = find();
    if (next) return next.focus();
    if (focusNext === "") return undoButton.current?.focus();
    // Home drawn again may be a moment behind the answer. Not undone by
    // `focusNext` going back to null, which is this effect's own doing.
    setTimeout(() => {
      if (shelf.current) (find() ?? noteRef.current)?.focus();
    }, 0);
  }, [focusNext]);
  if (items.length === 0 && removed === null) return null;
  const note = (
    <p ref={noteRef} className="row-note" role="status" tabIndex={-1}>
      {removed && "work" in removed && (
        <>
          <Trans t={t} i18nKey="continue.removed" components={{ title: <bdi>{removed.title}</bdi> }} />{" "}
          <button ref={undoButton} type="button" className="link-button" onClick={() => putBack(removed.work)}>
            {t("continue.undo")}
          </button>
        </>
      )}
      {removed && "undone" in removed && t("continue.putBack")}
      {removed && "problem" in removed && removed.problem}
    </p>
  );
  return (
    <div ref={shelf}>
      <Shelf title={row.title} note={note} rowClassName="resume-row">
        {items.map((work, i) => (
          <div key={work.id} className="resume-item" data-work={work.id}>
            {episodeOf(work) ? <EpisodeCard work={work} show={episodeOf(work)!} /> : <MovieResumeCard work={work} arriving={arrived(work.id)} />}
            <button
              type="button"
              className="resume-hide"
              aria-label={t("continue.removeTitle", { title: work.title })}
              title={t("continue.remove")}
              onClick={() => {
                const next = items[i + 1] ?? items[i - 1];
                takeOff(work, next?.id ?? "");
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
  const { t } = useTranslation("home");
  // An episode leads with its show, and its row is its details.
  const show = episodeOf(work);
  // The show's next episode, not begun, plays from the start.
  const resume = show?.next ? null : work.resume;
  const length = show ? (show.duration_ms ?? work.resume?.duration_ms) : work.resume?.duration_ms;
  const runtime = length ? duration(length) : null;
  const title = show?.show_title ?? work.title;
  const details = show ? episodePath(show.show, show.season ?? 1, show.number) : `/works/${work.id}`;
  return (
    <section className="hero" aria-label={t("hero.continue", { title })}>
      {work.backdrop && <Picture className="backdrop" src={work.backdrop.address} eager />}
      <div className="hero-copy">
        <h2 className="hero-title">
          <Link to={details}>
            <bdi>{title}</bdi>
          </Link>
        </h2>
        <p className="film-meta">{(show ? [episodeLine(work, show), runtime] : [work.year, runtime]).filter((part) => part != null).join(" · ")}</p>
        {work.summary && (
          <p className="summary" dir="auto">
            {work.summary}
          </p>
        )}
        <div className="hero-actions">
          <PlayButton work={work.id} title={show ? `${title} · ${episodeLine(work, show)}` : work.title} resume={resume} available={work.available} onArt />
          <Link className="detail-link" to={details}>
            {t("hero.details")}
          </Link>
        </div>
      </div>
    </section>
  );
}
