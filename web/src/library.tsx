// A library (specs/web.md#libraries): its works as a grid of posters, by
// the selected sort, a page at a time in either direction.
//
// While the library is scanned, what it finds arrives as it goes: its
// first page is asked again every few seconds, and only that, however far
// the grid has gone. Every page loaded is refreshed once after the scan's
// end, if it changed any title (`works_changed`, shell/events.tsx).
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate, useParams } from "react-router";
import { BoxSetsTab } from "./boxSets/BoxSets";
import { CollectionsTab, LibrarySections, RecommendedTab } from "./collections/LibraryTabs";
import { api, call, Failure, isAdmin, type Me } from "./api";
import { count } from "./format";
import { librariesQuery, useScanning } from "./shell";
import { fillEvery, GridSkeleton } from "./browse";
import { PosterGrid } from "./PosterGrid";
import { scanKinds } from "./scanKinds";
import { scanQuery } from "./scanStatus";
import { NothingHere } from "./nothingHere";
import { filtering, LibraryFilters, useFilters, useOrder, type Filters } from "./libraryFilters";
import { Button, EmptyState, Icon, kindIcon, LoadMore, Problem, Stale, usePageTitle } from "./ui";
import { Earlier, JumpBar } from "./libraryJump";
import { besideGrid } from "./navigation/library";
import { directional } from "./shell/tv";

/** How many works a page asks for. */
const PAGE = 100;

type Page = Awaited<ReturnType<typeof worksPage>>;

/**
 * The first page as it is now, put in place of `pages[0]` with the pages
 * after it kept: with none after it, as it is; else with what the first
 * page had after the last work the two share (what's been pushed out of
 * it by what's arrived), and where the first page used to end, so the
 * next page still follows on from it and nothing falls between them.
 * What went from before that work is gone at once; from after it, at the
 * scan's end.
 */
export function withFirst(first: Page, pages: Page[]): Page {
  const old = pages[0];
  if (!old || pages.length === 1) return first;
  const was = new Map(old.items.map((work, at) => [work.id, at]));
  const shared = [...first.items].reverse().find((work) => was.has(work.id));
  const from = shared ? (was.get(shared.id) ?? -1) + 1 : 0;
  const now = new Set(first.items.map((work) => work.id));
  return {
    ...first,
    items: [...first.items, ...old.items.slice(from).filter((work) => !now.has(work.id))],
    next: old.next,
  };
}

// The query replaces its pages array when any page changes. Back can reuse
// the same index without keeping old pages alive or writing it to storage.
type Grid = { items: Page["items"]; positions: ReadonlyMap<string, number> };
const grids = new WeakMap<Page[], Grid>();

function gridItems(pages: Page[]): Grid {
  const cached = grids.get(pages);
  if (cached) return cached;
  const items: Page["items"] = [];
  const positions = new Map<string, number>();
  // A title can move between pages refreshed separately. The first copy wins.
  for (const page of pages) {
    for (const work of page.items) {
      if (positions.has(work.id)) continue;
      positions.set(work.id, items.length);
      items.push(work);
    }
  }
  const grid = { items, positions };
  grids.set(pages, grid);
  return grid;
}

function gridKey(id: string, filtered?: string) {
  return filtered ? ["works", id, "filtered", filtered] : ["works", id];
}

type Cursor = { after?: string; before?: string; from?: string };
function worksPage(
  id: string,
  cursor: Cursor,
  filters: Filters & { sort?: string; descending?: boolean },
  includeStops: boolean,
) {
  return call(
    api.GET("/api/v1/libraries/{id}/works", {
      params: { path: { id }, query: { limit: PAGE, ...cursor, ...filters, include_stops: includeStops || undefined } },
    }),
  );
}

export function LibraryPage({
  me,
  section = "library",
}: {
  me: Me;
  section?: "library" | "recommended" | "collections" | "box-sets";
}) {
  const { id = "" } = useParams();
  // Another library starts at its top.
  if (section !== "library") return <LibrarySection key={id} id={id} me={me} section={section} />;
  return <Library key={id} id={id} me={me} />;
}

/** The library's head: its icon and name, then its sections. */
function LibraryHead({
  library,
  children,
}: {
  library: { id: string; name: string; kind: string } | undefined;
  children?: ReactNode;
}) {
  usePageTitle(library?.name);
  return (
    <div className="library-head">
      <div className="library-name">
        <Icon name={kindIcon(library?.kind ?? "")} />
        <h1>{library?.name ?? " "}</h1>
      </div>
      {library && (library.kind === "movies" || library.kind === "shows") && <LibrarySections library={library} />}
      {children}
    </div>
  );
}

/** Recommended, Collections, or a movie library's Box sets. */
function LibrarySection({
  id,
  me,
  section,
}: {
  id: string;
  me: Me;
  section: "recommended" | "collections" | "box-sets";
}) {
  const libraries = useQuery(librariesQuery);
  const library = libraries.data?.items.find((l) => l.id === id);
  if (libraries.data && (!library || (section === "box-sets" && library.kind !== "movies"))) return <NothingHere />;
  return (
    <div className="library" aria-busy={libraries.isPending || undefined}>
      <LibraryHead library={library} />
      {library &&
        (section === "recommended" ? (
          <RecommendedTab library={library} me={me} />
        ) : section === "box-sets" ? (
          <BoxSetsTab library={library} />
        ) : (
          <CollectionsTab library={library} me={me} />
        ))}
    </div>
  );
}

function Library({ id, me }: { id: string; me: Me }) {
  const { t } = useTranslation("library");
  const libraries = useQuery(librariesQuery);
  const library = libraries.data?.items.find((l) => l.id === id);
  // Movies and shows have Filters, sorts and the bar; the other kinds' come with them.
  const filterable = library?.kind === "movies" || library?.kind === "shows";
  const client = useQueryClient();
  // A scan asked for here is queued until the server, asked after the ask
  // succeeded, says none of the library's folders' scans is queued or
  // running: a library with several folders has a scan for each. Asked
  // again as a folder's scan joins or leaves the queue (`scan_queued`),
  // at each scan's end and after `reset` (shell/events.tsx), so an end
  // missed doesn't leave it.
  const askedAt = useRef(0);
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id } } })),
    // An answer asked for before the ask, and come after it, is old.
    onMutate: () => client.cancelQueries({ queryKey: scanQuery(id).queryKey }),
    onSuccess: () => {
      askedAt.current = Date.now();
      void client.invalidateQueries({ queryKey: scanQuery(id).queryKey });
    },
  });
  const scanning = useScanning().has(id);
  // Each scan seen here is a round of its own: what the first page said in
  // one isn't put in place in the next. Counted as it renders, so the
  // first render of a round asks for its own.
  const [round, setRound] = useState({ scanning, n: 0 });
  if (round.scanning !== scanning) setRound({ scanning, n: scanning ? round.n + 1 : round.n });
  const { reset: forgetScan, isSuccess: asked } = scan;
  const status = useQuery({ ...scanQuery(id), enabled: asked });
  const settled = asked && status.data !== undefined && !status.data.queued && status.dataUpdatedAt >= askedAt.current;
  useEffect(() => {
    if (settled) forgetScan();
  }, [settled, forgetScan]);
  const [filters, setFilters] = useFilters();
  const filtered = filtering(filters);
  const { sort, descending } = useOrder(library?.kind !== "movies");
  const location = useLocation();
  const navigate = useNavigate();
  const from: string | undefined = location.state?.libraryFrom;
  const options = { ...filters, ...(sort === "title" ? {} : { sort }), ...(descending ? { descending } : {}) };
  // A filter, sort or jump asks for its own pages; with none, the
  // library's, which a scan fills as it goes.
  const atTop = Object.keys(options).length ? JSON.stringify(options) : undefined;
  const plain = !from && !atTop;
  const listed = from ? JSON.stringify([options, location.key]) : atTop;
  // The grid can start before the library's kind arrives.
  const includeStops = !library || filterable;
  const works = useInfiniteQuery({
    // A jump's pages aren't kept for later visits (screens.ts): only its
    // first is, which can be one that came above it.
    queryKey: from ? ["works", id, "filtered", listed, "jump"] : gridKey(id, atTop),
    initialPageParam: (from ? { from } : {}) as Cursor,
    // A refresh starts forward, even if the top page came from Show earlier.
    queryFn: ({ pageParam, direction }) =>
      worksPage(id, pageParam, options, includeStops && direction === "forward" && !pageParam.after),
    getNextPageParam: (page): Cursor | undefined => (page.next ? { after: page.next } : undefined),
    getPreviousPageParam: (page): Cursor | undefined => (page.previous ? { before: page.previous } : undefined),
  });
  // A prepend moves the page with counts down until the next refresh.
  const included = works.data?.pages.find((page) => page.stops)?.stops;
  const lettersKey = ["works", id, "filtered", "letters", options];
  // The bar can still work when the page itself failed.
  const separate = filterable && !included && works.isError;
  const letters = useQuery({
    queryKey: lettersKey,
    queryFn: () => call(api.GET("/api/v1/libraries/{id}/letters", { params: { path: { id }, query: options } })),
    enabled: separate,
    // Without a page, the scan's head query below can't refresh the bar.
    refetchInterval: scanning && plain && !works.data ? fillEvery : false,
  });
  const stops = included ?? letters.data;
  // A jump replaces the starting place for this history entry. Back
  // restores its loaded pages without jumping or stealing focus again.
  const jumping = useRef<string | null>(null);
  function jump(value: string) {
    // Keep the bar mounted without marking its counts fresh if the jump fails.
    client.setQueryData(lettersKey, stops, { updatedAt: 0 });
    jumping.current = value;
    // Even a jump from deep in the desktop grid starts at its first row.
    if (window.scrollY) window.scrollTo(0, 0);
    void navigate({ search: location.search }, { replace: true, state: { libraryFrom: value } });
  }
  const grid = useRef<HTMLDivElement>(null);
  const first = works.data?.pages[0];
  // The last matching title can go away between the counts and the jump.
  useEffect(() => {
    if (from && first && !first.items.length && first.total > 0) {
      jumping.current = null;
      void client.invalidateQueries({ queryKey: gridKey(id, atTop), exact: true });
      void navigate({ search: location.search }, { replace: true });
    }
  }, [from, first, client, id, atTop, navigate, location.search]);
  useLayoutEffect(() => {
    if (!first || !from || jumping.current !== from) return;
    // Wait through the virtual grid's first measurement. Its initial
    // cells can be replaced when the column count becomes known.
    const frame = requestAnimationFrame(() => {
      const target = grid.current?.querySelector<HTMLElement>(".entry");
      if (!target) return;
      jumping.current = null;
      target.classList.add("jump-target");
      target.addEventListener("blur", () => target.classList.remove("jump-target"), { once: true });
      target.focus({ preventScroll: true });
      target.scrollIntoView?.({ block: "nearest" });
    });
    return () => cancelAnimationFrame(frame);
  }, [first, from]);
  // Keep the old first row mounted through a prepend, even when a phone
  // has only two columns. Move the window by the row's measured change on
  // the page, not in the window: the viewer may scroll while it loads.
  const anchor = useRef<{ cell: Element; top: number; id: string; page: unknown } | null>(null);
  // Whether focus is on Show earlier titles, or was as it went with the last page.
  const onEarlier = useRef(false);
  const {
    fetchPreviousPage,
    isFetching,
    isFetchingPreviousPage,
    isFetchPreviousPageError,
    isRefetchError,
    hasPreviousPage,
  } = works;
  const firstId = first?.items[0]?.id;
  const firstPage = works.data?.pageParams[0];
  const earlier = useCallback(() => {
    const cell = grid.current?.querySelector(".poster-grid li");
    if (cell && firstId)
      anchor.current = {
        cell,
        top: cell.getBoundingClientRect().top + window.scrollY,
        id: firstId,
        page: firstPage,
      };
    void fetchPreviousPage({ cancelRefetch: false });
  }, [fetchPreviousPage, firstId, firstPage]);
  useLayoutEffect(() => {
    const saved = anchor.current;
    if (!saved || isFetchingPreviousPage) return;
    // A refresh took its place before it came: ask again once that's done.
    // One that failed says so above, which asking again would clear.
    const refreshed = isFetching || !isRefetchError;
    if (saved.page === firstPage && hasPreviousPage && !isFetchPreviousPageError && refreshed) {
      if (!isFetching) earlier();
      return;
    }
    anchor.current = null;
    if (!saved.cell.isConnected || saved.id === firstId) return;
    const active = document.activeElement;
    const remote = directional();
    // A remote already above the posters, on a bar over them or Sort, stays there.
    if (
      remote &&
      active?.closest(".library") &&
      !besideGrid()?.contains(active) &&
      !grid.current?.contains(active) &&
      saved.cell.compareDocumentPosition(active) & Node.DOCUMENT_POSITION_PRECEDING
    )
      return;
    const delta = saved.cell.getBoundingClientRect().top + window.scrollY - saved.top;
    if (delta) window.scrollBy(0, delta);
    // Hand focus off the button only if the viewer is still on it, and by it.
    const box = saved.cell.getBoundingClientRect();
    const near = box.bottom >= 0 && box.top < window.innerHeight;
    if (onEarlier.current && near && (active === document.body || active?.closest(".library-earlier"))) {
      const previous = saved.cell.previousElementSibling?.querySelector<HTMLElement>(".entry");
      previous?.focus({ preventScroll: true });
      previous?.scrollIntoView?.({ block: "center" });
    } else if (remote && active?.closest(".poster-grid")) {
      // Moving the window stopped a smooth scroll to the title a remote just
      // reached, a row away at most. One left further off was scrolled away from.
      const at = active.getBoundingClientRect();
      if (at.bottom >= -at.height && at.top <= window.innerHeight + at.height)
        active.scrollIntoView?.({ block: "center" });
    }
  }, [
    firstId,
    firstPage,
    isFetching,
    isFetchingPreviousPage,
    isFetchPreviousPageError,
    isRefetchError,
    hasPreviousPage,
    earlier,
  ]);
  // While it's scanned, its first page alone, put in place of the one
  // shown; the pages after it wait for the scan's end. Only while it's
  // scanned, and only one newer than what's shown: an answer that comes
  // after the end's refresh is older than it.
  const head = useQuery({
    queryKey: ["works", id, "head", round.n],
    queryFn: () => worksPage(id, {}, {}, includeStops),
    enabled: scanning && plain && works.data !== undefined,
    refetchInterval: scanning ? fillEvery : false,
  });
  const headNewer = scanning && plain && head.data !== undefined && head.dataUpdatedAt > works.dataUpdatedAt;
  useEffect(() => {
    if (!headNewer || !head.data) return;
    const first = head.data;
    client.setQueryData<InfiniteData<Page, Cursor>>(["works", id], (was) =>
      was && was.pages[0] !== first ? { ...was, pages: [withFirst(first, was.pages), ...was.pages.slice(1)] } : was,
    );
  }, [client, id, head.data, headNewer]);
  // The next page loads as the end of the grid comes near. After one
  // failed, only Show more asks again: kept here, as the first page put in
  // place while it's scanned clears the query's own error.
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = works;
  const [nextFailed, setNextFailed] = useState<Error | null>(null);
  // While the next page is asked for, an error still there is a refresh's or an earlier page's.
  const nextError = isFetchNextPageError && !isFetchingNextPage ? works.error : null;
  // Another filter, sort or jump is another list: what failed under the last one is gone.
  const [failedFor, setFailedFor] = useState(listed);
  if (failedFor !== listed) {
    setFailedFor(listed);
    setNextFailed(null);
  }
  useEffect(() => {
    if (nextError) setNextFailed(nextError);
  }, [nextError]);
  // Not in place of a refresh or an earlier page: once that's done, this is
  // another callback, so the end of the grid (LoadMore) asks again.
  const busy = isFetching && !isFetchingNextPage;
  const showMore = useCallback(async () => {
    setNextFailed(null);
    if (!busy) await fetchNextPage({ cancelRefetch: false });
  }, [fetchNextPage, busy]);
  // Keep the failure beside Show more even if a scan refreshes the first page.
  const paged = {
    hasNextPage,
    isFetchingNextPage,
    isFetchNextPageError: !!(nextError ?? nextFailed),
    error: nextFailed,
    fetchNextPage: showMore,
  };

  // One the profile doesn't see answers as one that doesn't exist.
  if ((libraries.data && !library) || (works.error instanceof Failure && works.error.status === 404))
    return <NothingHere />;
  const listing = works.data && gridItems(works.data.pages);
  const total = first?.total;
  const noun = (n: number) =>
    library?.kind === "shows" ? t("shows", { count: n, shown: count(n) }) : t("titles", { count: n, shown: count(n) });
  // At the bar's end, so the head and its sections stay put from tab to tab.
  const canScan = library && scanKinds(libraries.data).includes(library.kind);
  const scanNow = isAdmin(me) && canScan && (
    <Button icon="refresh" onClick={() => scan.mutate()} busy={scan.isPending && t("askingForScan")}>
      {t("scanNow")}
    </Button>
  );
  return (
    <div className="library" aria-busy={libraries.isPending || undefined}>
      <LibraryHead library={library} />
      <Stale
        className="mb-4"
        error={works.isRefetchError ? works.error : scanning && head.isError ? head.error : null}
        retry={() => void (works.isRefetchError ? works.refetch() : head.refetch())}
      />
      {filterable ? (
        <LibraryFilters
          library={id}
          shows={library.kind === "shows"}
          filters={filters}
          onChange={setFilters}
          end={scanNow}
          count={`${scanning ? `${t("scanning")} ` : scan.isSuccess ? `${t("scanQueued")} ` : ""}${total !== undefined ? noun(total) : ""}`}
        />
      ) : (
        <div className="tools filter-tools" data-nav-toolbar="">
          <span role="status">
            {scanning ? `${t("scanning")} ` : scan.isSuccess && `${t("scanQueued")} `}
            {total !== undefined && t("titles", { count: total, shown: count(total) })}
          </span>
          {scanNow && <span className="tools-end">{scanNow}</span>}
        </div>
      )}
      {separate && letters.error && (
        <Stale error={letters.error} retry={() => void letters.refetch()} className="mb-4" />
      )}
      {filterable && stops && (
        <JumpBar
          key={atTop}
          stops={stops}
          alphabet={sort === "title"}
          start={first?.start ?? 0}
          chosen={from}
          jump={jump}
        />
      )}
      {scan.error && <Problem error={scan.error} />}
      {/* A failure after they're shown leaves them shown, and says so above. */}
      {works.error && !works.isFetchNextPageError && !works.data && (
        <Problem error={works.error} retry={() => void works.refetch()} />
      )}
      {!works.data && !works.error && <GridSkeleton />}
      {listing &&
        (listing.items.length === 0 && filtered ? (
          <EmptyState
            icon="sliders"
            title={library?.kind === "shows" ? t("filters.noShows") : t("filters.noTitles")}
            action={
              <Button kind="secondary" onClick={() => setFilters({})}>
                {t("filters.clearAll")}
              </Button>
            }
          >
            {t("filters.noneHint")}
          </EmptyState>
        ) : listing.items.length === 0 ? (
          <EmptyState icon={kindIcon(library?.kind ?? "")} title={t("empty.title")}>
            {canScan === false ? t("empty.unsupported") : isAdmin(me) ? t("empty.admin") : t("empty.member")}
          </EmptyState>
        ) : (
          <div ref={grid}>
            {hasPreviousPage && (
              <Earlier
                load={earlier}
                focus={onEarlier}
                loading={isFetching}
                error={isFetchPreviousPageError ? works.error : null}
              />
            )}
            <PosterGrid
              works={listing.items}
              positions={listing.positions}
              place={`library:${id}:${listed}`}
              keep={anchor.current?.id}
            />
          </div>
        ))}
      <LoadMore list={paged} />
    </div>
  );
}
