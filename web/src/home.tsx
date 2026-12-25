// Home (specs/web.md#home, DESIGN.md#shelf-and-grid): the rows the server
// composes, in its order; a row kind the client doesn't know is skipped.
// Continue Watching leads when present, then recent arrivals, each
// removable with an Undo line under its
// heading, then Because you watched and Coming soon, each the person's own,
// then My List's newest, then the rows administrators place. While a library is scanned,
// what it finds arrives as it goes; its end brings the rest
// (shell/events.tsx).
import { type QueryClient, skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  type Dispatch,
  type RefObject,
  type SetStateAction,
  useCallback,
  useEffect,
  useLayoutEffect,
  type ReactNode,
  useRef,
  useState,
} from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, type HomeRow, isAdmin, type Me, retry, type WorkInfo } from "./api";
import { forNow } from "./askedAs";
import { AddLibrary } from "./addLibrary";
import { nearby } from "./focusNearby";
import { librariesQuery, useScanning } from "./shell";
import {
  collectionLink,
  fillEvery,
  Picture,
  PosterCard,
  Shelf,
  PendingShelf,
  ShelfSkeleton,
  ResumeSkeleton,
  useResumeLayout,
} from "./browse";
import { cancelPreload, preload, wideWidths } from "./pictures";
import { NotHereCardView } from "./requests/NotHere";
import { scanKinds } from "./scanKinds";
import { focusHomeHeading, HomeStatus } from "./homeStatus";
import { useArrivals } from "./scanStatus";
import { buttonClass, EmptyState, Icon, matches, PHONE, Problem, Skeleton, Stale, usePageTitle } from "./ui";
import { hideFromContinue, refreshWatchState } from "./watchState";
import { ComingCard, EpisodeCard, episodeOf, MovieResumeCard } from "./shows/cards";
import type { components } from "./schema";
import { across, bindDirection, outward } from "./navigation/direction";
import { showInShelf } from "./navigation/shelf";
import { onTv } from "./shell/tv";
import { focusable, inSight } from "./ui/focusable";
import { drawnLogo, TitleBox } from "./titleLogo";

export const homeQuery = { queryKey: ["home"], queryFn: () => call(api.GET("/api/v1/home")) };

/**
 * The works taken off Continue Watching that Home may still list: it's read
 * again as each is saved, and an answer can be from before the next one was.
 * Kept with the answers, so they stay off a Home left and come back to.
 */
const offKey = ["home-off"];
const none: ReadonlySet<string> = new Set();

/** How often Home asks again while a move from Plex is on its way. */
const movingEvery = 30_000;

type Libraries = components["schemas"]["LibraryInfo"][];

/**
 * Whether the profile has watched every title in the libraries its Home
 * shows, or every one that plays now and at least one, as Home is `empty`
 * then with its rows taken off: undefined until that's known, and false
 * where it can't be told.
 */
function useAllWatched(empty: boolean, libraries: Libraries = []): boolean | undefined {
  const shown = libraries.filter((library) => !library.hidden);
  const filled = shown.filter((library) => library.works !== 0);
  const ask = empty && filled.length > 0 && filled.every((library) => library.works != null);
  const { data, isError } = useQuery({
    queryKey: [...homeQuery.queryKey, "all watched", filled.map(({ id, works }) => [id, works])],
    queryFn: async ({ signal }) => {
      const all = await Promise.all(
        filled.map(async ({ id, works }) => {
          const count = async (query: { watch?: "watched"; available?: true }) => {
            const params = { path: { id }, query: { ...query, limit: 1 } };
            return (await call(api.GET("/api/v1/libraries/{id}/works", { params, signal }))).total;
          };
          const watched = await count({ watch: "watched" });
          if (watched === works) return { every: true, some: true };
          // The rest may be titles that can't play. More that play than were watched settles it.
          const playing = await count({ available: true });
          if (playing > watched) return { every: false, some: true };
          const seen = await count({ available: true, watch: "watched" });
          return { every: playing === seen, some: seen > 0 };
        }),
      );
      return all.every(({ every }) => every) && all.some(({ some }) => some);
    },
    enabled: ask,
    // An empty Home doesn't wait long for one that can't be told.
    retry: (failures, error) => failures < 1 && retry(failures, error),
  });
  return ask ? (data ?? (isError ? false : undefined)) : false;
}

/** Its children; `says` holds what they say (`it`) while they're on the page. */
function WhileDrawn<T>({ says, it, children }: { says: RefObject<T | undefined>; it: T; children: ReactNode }) {
  useLayoutEffect(() => {
    says.current = it;
    return () => {
      says.current = undefined;
    };
  }, [says, it]);
  return children;
}

/** The row kinds this client draws. */
const known = new Set<string>([
  "continue_watching",
  "because_you_watched",
  "coming_soon",
  "my_list",
  "recently_added",
  "collection",
]);

export function HomePage({ me }: { me: Me }) {
  const { t } = useTranslation(["home", "collections", "shell"]);
  usePageTitle(t("title"));
  const libraries = useQuery(librariesQuery);
  const scanning = useScanning();
  // While a move from Plex is on its way, asked again now and then: a profile whose history is coming hears no events of it.
  const home = useQuery({
    ...homeQuery,
    refetchInterval: (query) => (scanning.size > 0 ? fillEvery : query.state.data?.moving_in ? movingEvery : false),
  });
  // What Continue Watching says, kept here: Home isn't empty while it shows.
  const [said, setSaid] = useState<Said>(nothingSaid);
  const { data: off = none } = useQuery<ReadonlySet<string>>({
    queryKey: offKey,
    queryFn: skipToken,
    gcTime: Infinity,
  });
  // A library being added on an empty Home: its form stays as a first scan starts.
  const [adding, setAdding] = useState(false);
  /** Whether the empty state on the page says all is watched; undefined with none on it (a scan's line is there, say). */
  const saysAllWatched = useRef<boolean>(undefined);
  const listed = home.data && without(home.data.rows, off);
  const arrived = useArrivals(
    listed?.flatMap((row) => row.items.map((work) => work.id)),
    scanning.size > 0,
  );
  const rows = (listed ?? []).filter(
    (row) =>
      known.has(row.kind) &&
      (row.items.length > 0 || (row.not_here?.length ?? 0) > 0 || (row.episodes?.length ?? 0) > 0),
  );
  const features = home.data?.featured ?? [];
  const empty = !!home.data && rows.length === 0 && features.length === 0 && !noting(said, home.dataUpdatedAt);
  // A scan may be bringing more: then it's as an empty Home says.
  const allWatched = useAllWatched(empty && scanning.size === 0, libraries.data?.items);
  const resumeLayout = useResumeLayout(me.profile.id, listed, libraries.data?.resume_layout);
  const page = useRef<HTMLDivElement>(null);
  const focusGone = useFocusGone(page);
  // A failure after they're shown leaves them shown, and says so above.
  const homeError = !home.data && home.error;
  const libraryError = !libraries.data && libraries.error;
  if (homeError) return <Problem error={homeError} retry={() => void home.refetch()} />;
  if (libraryError) return <Problem error={libraryError} retry={() => void libraries.refetch()} />;
  if (!home.data || !listed || !libraries.data) {
    return (
      <div className="home relative">
        <p role="status" className="absolute top-0 left-0 z-10 rounded-sm bg-paper text-base text-ink-soft">
          {home.failureCount || libraries.failureCount ? t("retrying") : null}
        </p>
        <div aria-busy="true">
          <h1 className="sr-only">{t("title")}</h1>
          {resumeLayout === undefined || libraries.data?.items.length === 0 ? (
            <PendingShelf />
          ) : (
            <>
              {resumeLayout && (
                <div className="home-continue">
                  <ResumeSkeleton />
                </div>
              )}
              <div className={resumeLayout ? "home-feature compact" : "home-feature"}>
                <Skeleton className="hero feature-hero" />
              </div>
              <ShelfSkeleton />
            </>
          )}
        </div>
      </div>
    );
  }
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
      <div className="home" ref={page}>
        <h1 className="sr-only">{t("title")}</h1>
        {stale}
        <HomeStatus key={me.profile.id} me={me} line={home.data.moving_in} />
        <EmptyState
          icon="libraries"
          title={t("noLibraries.title")}
          action={isAdmin(me) && <AddLibrary kind="primary" />}
        >
          {isAdmin(me)
            ? t("noLibraries.admin")
            : me.server?.owner
              ? t("noLibraries.memberNamed", { owner: me.server.owner })
              : t("noLibraries.member")}
        </EmptyState>
      </div>
    );
  }
  const continuing = rows.find((row) => row.kind === "continue_watching");
  // The carousel leaves out what's watched, so with its rows taken off, Home
  // can be empty though its libraries aren't: the way to put rows back stays.
  const arrangeable = !empty || libraries.data.items.some((library) => !library.hidden && library.works);
  // While that's asked, what's on the page stays, with focus in it perhaps (a scan has just ended).
  const watchedAll = allWatched ?? saysAllWatched.current;
  const nothing = (title: string, body?: string) => (
    <WhileDrawn says={saysAllWatched} it={!!watchedAll}>
      <EmptyState icon="movie" title={title} action={isAdmin(me) && <AddLibrary onForm={setAdding} />}>
        {body}
      </EmptyState>
    </WhileDrawn>
  );
  const scans = libraries.data.items.some((library) => scanKinds(libraries.data).includes(library.kind));
  // A library being added keeps its form as the first titles come.
  let emptyState: ReactNode;
  if (!empty) emptyState = adding && nothing(t("shell:addLibrary.title"));
  else if (watchedAll) emptyState = nothing(t("empty.allWatched"));
  else if (watchedAll === undefined) emptyState = <span hidden data-start-wait />;
  else emptyState = nothing(t("empty.title"), scans ? t("empty.body") : t("empty.unsupported"));
  return (
    <div className="home" ref={page}>
      <h1 className="sr-only">{t("title")}</h1>
      {stale}
      {home.data.moving_in && <HomeStatus key={me.profile.id} me={me} line={home.data.moving_in} />}
      <ContinueRow
        title={continuing?.title ?? t("continue.title")}
        items={continuing?.items ?? []}
        arrived={arrived}
        said={said}
        setSaid={setSaid}
        readAt={home.dataUpdatedAt}
        onFocusGone={focusGone}
      />
      {features.length > 0 && (
        <HomeCarousel
          compact={!!continuing}
          items={features}
          libraries={libraries.data.items}
          onFocusGone={focusGone}
        />
      )}
      {home.data.moving_in ? (
        emptyState
      ) : (
        <HomeStatus key={me.profile.id} me={me} line={null} emptyState={emptyState} adding={adding} />
      )}
      {rows
        .filter((row) => row.kind !== "continue_watching")
        .map((row) => (
          <Row
            key={`${row.kind}-${row.library ?? ""}-${row.collection ?? ""}`}
            row={row}
            items={row.items}
            arrived={arrived}
          />
        ))}
      {arrangeable && isAdmin(me) && !onTv() && (
        <footer className="cl-arrange">
          <Link className={buttonClass("quiet", "home-arrange-link")} to="/rows/home">
            <Icon name="pencil" />
            {t("collections:rows.arrangeHome")}
          </Link>
        </footer>
      )}
    </div>
  );
}

function Row({ row, items, arrived }: { row: HomeRow; items: WorkInfo[]; arrived: (id: string) => boolean }) {
  const { t } = useTranslation(["home", "myList", "collections"]);
  const libraries = useQuery(librariesQuery);
  // Coming soon: episodes in Continue Watching's shape. Neither it nor
  // Because you watched has a whole list to open.
  if (row.kind === "coming_soon")
    return (
      <Shelf title={row.title} rowClassName="resume-row">
        {row.episodes?.map((episode) => (
          <ComingCard key={episode.id} episode={episode} />
        ))}
      </Shelf>
    );
  // A library row's link to the whole library: "All movies", for a movie library.
  const library = libraries.data?.items.find(({ id }) => id === row.library);
  const all = library?.kind === "movies" ? "allMovies" : library?.kind === "shows" ? "allShows" : "seeAll";
  // My List's link to the whole list: "All of My List".
  const more =
    row.kind === "my_list"
      ? { to: "/my-list", label: t("myList:all") }
      : row.collection
        ? collectionLink(row.collection, row.title)
        : row.library
          ? {
              to: `/libraries/${row.library}`,
              label: t(all),
              name: library && t(`${all}In`, { library: library.name }),
            }
          : undefined;
  return (
    <Shelf title={row.title} more={more}>
      {items.map((work) => (
        <PosterCard key={work.id} work={work} arriving={arrived(work.id)} />
      ))}
      {row.not_here?.map((card) => (
        <NotHereCardView key={`${card.kind}:${card.tmdb}`} card={card} />
      ))}
    </Shelf>
  );
}

/**
 * What taking a work off Continue Watching did, said under its heading.
 * `unread`: the Home shown is from before the Undo, read at this time.
 */
type Done = { work: string; title: string } | { undone: true; unread?: number };
/** A × or Undo that was refused, and why. `listed`: whether that leaves the work on Continue Watching. */
type Refused = { work: string; why: string; listed: boolean };
/** Both can be true at once, of two works: each has a line of its own. */
type Said = { done: Done | null; refused: Refused | null };
const nothingSaid: Said = { done: null, refused: null };

/** Whether that line is about taking `work` off. */
const isOf = (done: Done | null, work: string) => done !== null && "work" in done && done.work === work;

/** Focus for what Continue Watching says, rather than a work's id. */
const NOTE = "note";

/**
 * Whether Continue Watching stays to say something, with no works left: Undo,
 * a refusal, or "Put back" while Home, read at `readAt`, is from before that.
 */
const noting = ({ done, refused }: Said, readAt: number) =>
  refused !== null || (done !== null && (!("undone" in done) || done.unread === readAt));

/**
 * What shows `work`'s place read again, Home among it. A refresh that two
 * more overtake is said to be done before the last is in (the event stream
 * has one of its own for each change), so this waits until none is left.
 */
async function reread(client: QueryClient, work: string) {
  await refreshWatchState(client, work);
  const home = { queryKey: homeQuery.queryKey, exact: true };
  while (client.isFetching(home) > 0) await client.refetchQueries(home, { cancelRefetch: false });
}

/**
 * Home as it's kept, with `work` off Continue Watching. It isn't the
 * server's, so whether it's to be read again, or couldn't be, stays as it was.
 */
function dropFromHome(client: QueryClient, work: string) {
  const query = client.getQueryCache().find<{ rows: HomeRow[] }>({ queryKey: homeQuery.queryKey });
  const home = query?.state.data;
  if (home) query.setState({ data: { ...home, rows: without(home.rows, new Set([work])) } });
}

/** `rows` with the works in `off` taken off Continue Watching. */
const without = (rows: HomeRow[], off: ReadonlySet<string>) =>
  off.size === 0
    ? rows
    : rows.map((row) =>
        row.kind === "continue_watching" ? { ...row, items: row.items.filter((work) => !off.has(work.id)) } : row,
      );

/**
 * Continue Watching (DESIGN.md#shelf-and-grid): each work with a × that
 * takes it off without marking it watched, until it's played again, and
 * Undo under the heading. Focus goes on to the next work, or to Undo.
 */
function ContinueRow({
  title,
  items,
  arrived,
  said,
  setSaid,
  readAt,
  onFocusGone,
}: {
  title: string;
  items: WorkInfo[];
  arrived: (id: string) => boolean;
  said: Said;
  setSaid: Dispatch<SetStateAction<Said>>;
  /** When Home was read. */
  readAt: number;
  onFocusGone: (seen: boolean) => void;
}) {
  const client = useQueryClient();
  const { t } = useTranslation("home");
  // Where focus goes once the row has drawn: a work, "" for Undo, or NOTE for what's said, as for a work that isn't there.
  const [focusNext, setFocusNext] = useState<string | null>(null);
  const shelf = useRef<HTMLDivElement>(null);
  const row = useCallback(
    (el: HTMLDivElement) => {
      shelf.current = el;
      return () => {
        shelf.current = null;
        if (el.contains(document.activeElement)) onFocusGone(inSight(el));
      };
    },
    [onFocusGone],
  );
  // The card that left with focus in it, as another device finished it, say, and whether it was in sight.
  const left = useRef<{ work: string; seen: boolean } | null>(null);
  const card = useCallback(
    (el: HTMLDivElement) => () => {
      if (el.contains(document.activeElement)) left.current = { work: el.dataset.work!, seen: inSight(el) };
    },
    [],
  );
  const undoButton = useRef<HTMLButtonElement>(null);
  const doneRef = useRef<HTMLParagraphElement>(null);
  const refusedRef = useRef<HTMLParagraphElement>(null);
  // Each work's last request, so Undo goes after the × it undoes.
  const pending = useRef(new Map<string, Promise<unknown>>());
  // What's said now, for answers that come later.
  const now = useRef(said);
  now.current = said;
  // Where the page was as the last × or Undo was pressed.
  const pressedAt = useRef(0);
  /**
   * Takes `work` off Continue Watching, or puts it back. Once Home has been
   * read again, unless another request for it followed, `done`.
   */
  const send = (work: string, hidden: boolean, done?: () => void) => {
    pressedAt.current = window.scrollY;
    const after = (pending.current.get(work) ?? Promise.resolve()).catch(() => undefined);
    const request = after.then(forNow(() => hideFromContinue(work, hidden)));
    pending.current.set(work, request);
    const last = () => pending.current.get(work) === request;
    // Home says whether it's there from here on.
    const settle = () => {
      if (last())
        client.setQueryData<ReadonlySet<string>>(offKey, (was) => was && new Set([...was].filter((id) => id !== work)));
    };
    void request
      .then(() => {
        // An answer still to come is from before this, and nothing else stops it once Home is left.
        void client.cancelQueries({ queryKey: homeQuery.queryKey });
        // Off the Home that's kept too: reading it again may fail, or give way to another ×.
        if (hidden) dropFromHome(client, work);
        return reread(client, work);
      })
      .then(() => {
        if (!last()) return;
        settle();
        done?.();
      })
      .catch((error: unknown) => {
        settle();
        // Asked for otherwise since: that answer is the one to say.
        if (last()) failed(work, hidden, error);
      });
  };
  const failed = (work: string, hidden: boolean, error: unknown) => {
    const why = error instanceof Error ? error.message : String(error);
    setSaid(({ done }) => ({ done: isOf(done, work) ? null : done, refused: { work, why, listed: hidden } }));
    if (isOf(now.current.done, work) && document.activeElement === undoButton.current) setFocusNext(NOTE);
    // Home as the server has it, whatever else was taken off meanwhile.
    void client.invalidateQueries({ queryKey: homeQuery.queryKey });
  };
  const takeOff = (work: WorkInfo, next: string) => {
    // Off at once; the server's Home follows.
    void client.cancelQueries({ queryKey: homeQuery.queryKey });
    client.setQueryData<ReadonlySet<string>>(offKey, (was) => new Set(was).add(work.id));
    setSaid(({ refused }) => ({
      done: { work: work.id, title: work.title },
      refused: refused?.work === work.id ? null : refused,
    }));
    setFocusNext(next);
    send(work.id, true);
  };
  const putBack = (work: string) => {
    send(work, false, () => {
      // Another work was taken off meanwhile: the line and focus are about that one.
      if (!isOf(now.current.done, work)) return;
      const at = document.activeElement;
      const home = client.getQueryState(homeQuery.queryKey);
      const undone: Done = { undone: true, unread: home?.isInvalidated ? home.dataUpdatedAt : undefined };
      setSaid((was) => ({ ...was, done: undone }));
      // On the work once Home has it again, else the note; where it is, if the viewer moved it on.
      if (!at || at === document.body || at === undoButton.current) setFocusNext(work);
    });
  };
  const { done, refused } = said;
  // A refusal goes once it's no longer so: its work left Continue Watching since, or came back to it.
  const listed = !!refused && items.some(({ id }) => id === refused.work);
  const settled = !!refused && listed !== refused.listed;
  // Where its focus goes then.
  const onward = (listed ? refused?.work : items[0]?.id) ?? (done && "work" in done ? "" : NOTE);
  // Focus goes on from a card that left by itself as it does from one taken off: to the next still here, else the one before.
  const before = useRef<string[]>([]);
  useLayoutEffect(() => {
    const was = before.current;
    before.current = items.map(({ id }) => id);
    const gone = left.current;
    left.current = null;
    if (!gone || !shelf.current || focusNext !== null) return;
    const at = was.indexOf(gone.work);
    const next = nearby(was, at).find((id) => before.current.includes(id));
    // Out of sight, the page isn't brought back to it.
    pressedAt.current = gone.seen ? window.scrollY : NaN;
    setFocusNext(next ?? onward);
  });
  useEffect(() => {
    if (focusNext === null) return;
    setFocusNext(null);
    // Someone who has scrolled on since isn't brought back.
    const preventScroll = window.scrollY !== pressedAt.current;
    const find = () => shelf.current?.querySelector<HTMLElement>(`[data-work="${focusNext}"] :is(a, .resume-card)`);
    const goTo = (next: HTMLElement) => {
      next.focus({ preventScroll });
      const item = next.closest<HTMLElement>(".resume-item");
      // On a phone a card fills the row, which snaps to none while focus is
      // in it: left where the last swipe ended, a sliver of the card before
      // would show beside this one (#491).
      const toStart = matches(PHONE);
      if (!item) return;
      if (preventScroll) showInShelf(item, toStart);
      else if (toStart) item.scrollIntoView({ block: "nearest", inline: "start", behavior: "instant" });
    };
    const next = find();
    if (next) return goTo(next);
    if (focusNext === "") return undoButton.current?.focus();
    // The first of the lines that says something.
    const toNote = (...lines: RefObject<HTMLElement | null>[]) =>
      lines.find((line) => line.current?.textContent)?.current?.focus({ preventScroll });
    if (focusNext === NOTE) return settled ? setFocusNext(onward) : toNote(refusedRef, doneRef);
    // Home drawn again may be a moment behind the answer. Not undone by
    // `focusNext` going back to null, which is this effect's own doing.
    setTimeout(() => {
      if (!shelf.current) return;
      const late = find();
      if (late) goTo(late);
      else toNote(doneRef, refusedRef);
    }, 0);
  }, [focusNext]);
  useEffect(() => {
    if (!settled) return;
    if (refusedRef.current && refusedRef.current === document.activeElement) setFocusNext(onward);
    setSaid((was) => ({ ...was, refused: null }));
  }, [settled, onward, setSaid]);
  if (items.length === 0 && !noting(said, readAt)) return null;
  const note = (
    <>
      <p ref={doneRef} className="row-note" role="status" tabIndex={-1}>
        {done && "work" in done && (
          <>
            <Trans t={t} i18nKey="continue.removed" components={{ title: <bdi>{done.title}</bdi> }} />{" "}
            <button ref={undoButton} type="button" className="link-button" onClick={() => putBack(done.work)}>
              {t("continue.undo")}
            </button>
          </>
        )}
        {done && "undone" in done && t("continue.putBack")}
      </p>
      <p ref={refusedRef} className="row-note" role="status" tabIndex={-1}>
        {!settled && refused?.why}
      </p>
    </>
  );
  return (
    <div className="home-continue" ref={row}>
      <Shelf title={title} note={note} rowClassName="resume-row">
        {items.map((work, i) => (
          <div key={work.id} ref={card} className="resume-item" data-work={work.id}>
            {episodeOf(work) ? (
              <EpisodeCard work={work} show={episodeOf(work)!} />
            ) : (
              <MovieResumeCard work={work} arriving={arrived(work.id)} />
            )}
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
 * For what leaves Home with focus in it and nothing in its place: tell it so
 * as it goes, and whether it could be `seen`. Focus goes to the first card
 * of the rows below, else to Continue Watching's, else to what the page has.
 */
function useFocusGone(page: RefObject<HTMLDivElement | null>) {
  const gone = useRef<{ seen: boolean } | null>(null);
  useLayoutEffect(() => {
    const was = gone.current;
    gone.current = null;
    if (!was || !page.current || document.activeElement !== document.body) return;
    const cards = [...page.current.querySelectorAll<HTMLElement>(".poster-row :is(a, .resume-card)")];
    const card = cards.find((card) => !card.closest(".home-continue")) ?? cards[0];
    // The carousel's arrows aren't it: a TV hides them, and the first is off at its start.
    const others = [...page.current.querySelectorAll<HTMLElement>(focusable)].filter(
      (el) => !el.closest("[data-nav-skip]"),
    );
    const took = (to: HTMLElement) => {
      // Someone who has scrolled on from it isn't brought back.
      to.focus({ preventScroll: !was.seen });
      return document.activeElement === to;
    };
    if (!(card ? [card, ...others] : others).some(took)) focusHomeHeading();
  });
  return useCallback((seen: boolean) => {
    gone.current = { seen };
  }, []);
}

type HomeFeature = components["schemas"]["HomeFeature"];

// A slide's backdrop is laid out across the page; it and the ones fetched
// ahead are asked for at this size, so they're the same in the cache.
const backdropSizes = "100vw";

// A slide's logo's laid-out width (DESIGN.md#title-logos), full and compact.
const logoSizes = "(max-width: 680px) min(80vw, 300px), 500px";
const compactLogoSizes = "(max-width: 680px) min(80vw, 300px), 440px";

// How long a backdrop, shown or fetched ahead, may keep the next waiting.
const fetchAheadWait = 10_000;

function HomeCarousel({
  items,
  libraries,
  compact,
  onFocusGone,
}: {
  compact: boolean;
  onFocusGone: (seen: boolean) => void;
  items: HomeFeature[];
  libraries: { id: string; name: string }[];
}) {
  const { t } = useTranslation("home");
  // The work shown stays shown as arrivals come in during a scan. Once it's
  // off the carousel (watched, say), the one in its place is, if the person
  // moved to it, else the first.
  const [selected, setSelected] = useState(() => ({ work: items[0]?.work.id, index: 0, moved: false }));
  // Said only when the person moves, not when a scan brings a new one.
  const [said, setSaid] = useState<{ work: string; at: number; total: number; text: string } | null>(null);
  const touch = useRef<{ x: number; y: number } | null>(null);
  const found = items.findIndex(({ work }) => work.id === selected.work);
  const index = found >= 0 ? found : selected.moved ? Math.min(selected.index, items.length - 1) : 0;
  const { work, library } = items[index]!;
  if (work.id !== selected.work || index !== selected.index) setSelected({ ...selected, work: work.id, index });
  // Every slide's backdrop is fetched once the one shown has come (or
  // failed, or there's none, or kept it waiting too long), one at a time
  // from the shown one on, so moving doesn't wait for it, nor does what's
  // on screen.
  const shown = work.backdrop?.address;
  const [came, setCame] = useState<string | null>(null);
  const settled = !shown || came === shown;
  useEffect(() => {
    if (settled || !shown) return;
    const timer = window.setTimeout(() => setCame(shown), fetchAheadWait);
    return () => window.clearTimeout(timer);
  }, [settled, shown]);
  // The addresses fetched, tried or under way, and the one under way.
  const fetched = useRef(new Set<string>());
  const fetching = useRef<{ address: string; image: HTMLImageElement; timer: number } | null>(null);
  const [fetchedCount, setFetchedCount] = useState(0);
  useEffect(() => {
    const under = fetching.current;
    // One whose slide has gone is let go, to be fetched again if it's back.
    if (under && !items.some(({ work }) => work.backdrop?.address === under.address)) {
      cancelPreload(under.image);
      window.clearTimeout(under.timer);
      fetched.current.delete(under.address);
      fetching.current = null;
    }
    if (!settled) return;
    if (shown) fetched.current.add(shown);
    if (fetching.current) return;
    const next = [...items.slice(index), ...items.slice(0, index)]
      .map(({ work }) => work.backdrop)
      .find((backdrop) => backdrop && !fetched.current.has(backdrop.address));
    if (!next) return;
    fetched.current.add(next.address);
    const image = preload(next.address, next.width, wideWidths, backdropSizes);
    // The next once this one has come or failed. One that keeps it waiting
    // too long is let go: its slide fetches it when it's shown.
    const done = () => {
      if (fetching.current?.image !== image) return;
      window.clearTimeout(fetching.current.timer);
      fetching.current = null;
      setFetchedCount((count) => count + 1);
    };
    const timer = window.setTimeout(() => {
      cancelPreload(image);
      done();
    }, fetchAheadWait);
    fetching.current = { address: next.address, image, timer };
    image.addEventListener("load", done);
    image.addEventListener("error", done);
  }, [settled, shown, items, index, fetchedCount]);
  useEffect(
    () => () => {
      if (fetching.current) {
        cancelPreload(fetching.current.image);
        window.clearTimeout(fetching.current.timer);
      }
      fetching.current = null;
      fetched.current.clear();
    },
    [],
  );
  // Each slide has its own link. Transfer focus before the next paint
  // only when the slide it leaves had it: the person changed slides from
  // Details, or its title went.
  const detailsLink = useRef<HTMLAnchorElement>(null);
  const keepFocus = useRef(false);
  const shownSlide = useCallback(
    (slide: HTMLDivElement) => () => {
      keepFocus.current = slide.contains(document.activeElement);
    },
    [],
  );
  useLayoutEffect(() => {
    if (keepFocus.current) detailsLink.current?.focus({ preventScroll: true });
    keepFocus.current = false;
  }, [work.id]);
  const section = useCallback(
    (carousel: HTMLElement) => () => {
      if (carousel.contains(document.activeElement)) onFocusGone(inSight(carousel));
    },
    [onFocusGone],
  );
  const name = libraries.find((entry) => entry.id === library)?.name;
  const move = (step: number) => {
    const next = items[index + step];
    if (!next) return;
    setSelected({ work: next.work.id, index: index + step, moved: true });
    const at = index + step + 1;
    setSaid({
      work: next.work.id,
      at,
      total: items.length,
      text: t("hero.slide", { title: next.work.title, at, total: items.length }),
    });
  };
  useLayoutEffect(() => {
    const link = detailsLink.current;
    if (!link) return;
    return bindDirection(link, ({ key, rail }) => {
      if (!across(key)) return;
      const back = outward(key);
      if (back && index === 0) return rail() ?? "handled";
      move(back ? -1 : 1);
      return "handled";
    });
  });
  return (
    <section
      ref={section}
      data-nav-vertical=""
      className={compact ? "home-feature compact" : "home-feature"}
      aria-label={t("hero.recentlyAdded")}
    >
      <div
        className="hero feature-hero"
        onTouchStart={(event) => {
          const point = event.touches.length === 1 ? event.touches[0] : null;
          touch.current = point ? { x: point.clientX, y: point.clientY } : null;
        }}
        onTouchCancel={() => {
          touch.current = null;
        }}
        onTouchEnd={(event) => {
          const start = touch.current;
          touch.current = null;
          const end = event.changedTouches[0];
          if (!start || !end) return;
          const dx = end.clientX - start.x;
          if (Math.abs(dx) > 48 && Math.abs(dx) > Math.abs(end.clientY - start.y)) move(dx < 0 ? 1 : -1);
        }}
      >
        {work.backdrop && (
          <Picture
            key={work.backdrop.address}
            className="backdrop"
            src={work.backdrop.address}
            srcWidth={work.backdrop.width}
            widths={wideWidths}
            sizes={backdropSizes}
            eager
            first
            onLoad={() => setCame(shown ?? null)}
            onError={() => setCame(shown ?? null)}
          />
        )}
        <div className="feature-top">
          <p className="feature-library">{name ? t("hero.newIn", { library: name }) : t("hero.recentlyAdded")}</p>
          {items.length > 1 && (
            <div className="feature-controls" data-nav-skip="">
              <button
                type="button"
                aria-label={t("hero.previous")}
                aria-disabled={index === 0}
                onClick={() => move(-1)}
              >
                <Icon name="left" className="size-4" />
              </button>
              <span>{t("hero.position", { at: index + 1, total: items.length })}</span>
              <button
                type="button"
                aria-label={t("hero.next")}
                aria-disabled={index === items.length - 1}
                onClick={() => move(1)}
              >
                <Icon name="right" className="size-4" />
              </button>
            </div>
          )}
        </div>
        {items.map(({ work, season }, i) => {
          const details = `/works/${work.id}`;
          const facts =
            season === 0 ? t("hero.specialsAdded") : season != null ? t("hero.seasonAdded", { season }) : work.year;
          return (
            <div
              key={work.id}
              ref={i === index ? shownSlide : undefined}
              className="hero-copy"
              inert={i !== index}
              aria-hidden={i !== index || undefined}
            >
              <TitleBox
                as="h2"
                className="hero-title"
                title={work.title}
                logo={drawnLogo(work)}
                sizes={compact ? compactLogoSizes : logoSizes}
              />
              {facts != null && <p className="film-meta">{facts}</p>}
              {!compact && work.summary && (
                <p className="summary" dir="auto">
                  {work.summary}
                </p>
              )}
              <div className="hero-actions">
                <Link
                  ref={i === index ? detailsLink : undefined}
                  className="detail-link"
                  data-page-start="arrivals"
                  to={details}
                  aria-label={t("hero.detailsFor", { title: work.title })}
                >
                  {t("hero.details")}
                </Link>
              </div>
            </div>
          );
        })}
      </div>
      <p className="sr-only" aria-live="polite">
        {said && said.work === work.id && said.at === index + 1 && said.total === items.length ? said.text : ""}
      </p>
    </section>
  );
}
