// A library (specs/web.md#libraries): its works as a grid of posters, by
// title, a page at a time as the person scrolls; administrators can scan
// it. Sorts, filters, the alphabet bar, Recommended and Collections come
// with the server's browse description.
//
// While the library is scanned, what it finds arrives as it goes: its
// first page is asked again every few seconds, and only that, however far
// the grid has gone. The scan's end refreshes every page loaded, once
// (shell/events.tsx).
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useParams } from "react-router";
import { BoxSetsTab } from "./boxSets/BoxSets";
import { CollectionsTab, LibrarySections, RecommendedTab } from "./collections/LibraryTabs";
import { api, call, Failure, type Me } from "./api";
import { count } from "./format";
import { isAdmin, librariesQuery, useScanning, useScans } from "./shell";
import { fillEvery, GridSkeleton, PosterGrid } from "./browse";
import { scanQuery, waitingEvery } from "./scanStatus";
import { NothingHere } from "./nothingHere";
import { filtering, LibraryFilters, useFilters, type Filters } from "./libraryFilters";
import { Button, EmptyState, Icon, kindIcon, Problem, Stale } from "./ui";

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

function worksPage(id: string, after: string, filters: Filters = {}) {
  return call(
    api.GET("/api/v1/libraries/{id}/works", {
      params: { path: { id }, query: { limit: PAGE, ...(after ? { after } : {}), ...filters } },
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
    <div className="library">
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
  const client = useQueryClient();
  // A scan asked for here is queued until the server, asked after the ask
  // succeeded, says none of the library's folders' scans is queued or
  // running: a library with several folders has a scan for each. Asked
  // again at each scan's end and after `reset` (shell/events.tsx), so an
  // end missed doesn't leave it; and every few seconds while it says
  // queued with none running, as a scan's end comes a moment before its
  // job's, less often as the wait goes on (it may be behind other work).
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
  // When the library's last scan ended: the wait's backoff counts from it,
  // or from the ask.
  const { ended } = useScans(id);
  const endedAt = useRef(0);
  useEffect(() => {
    endedAt.current = Date.now();
  }, [ended]);
  const status = useQuery({
    ...scanQuery(id),
    enabled: asked,
    refetchInterval: (query) =>
      query.state.data?.queued && !query.state.data.scanning
        ? waitingEvery(Math.max(askedAt.current, endedAt.current))
        : false,
  });
  const settled = asked && status.data !== undefined && !status.data.queued && status.dataUpdatedAt >= askedAt.current;
  useEffect(() => {
    if (settled) forgetScan();
  }, [settled, forgetScan]);
  // Filters chosen ask for their own pages; with none, the library's,
  // which a scan fills as it goes.
  const [filters, setFilters] = useFilters();
  const filtered = filtering(filters);
  const works = useInfiniteQuery({
    queryKey: filtered ? ["works", id, "filtered", filters] : ["works", id],
    queryFn: ({ pageParam }) => worksPage(id, pageParam, filters),
    initialPageParam: "",
    getNextPageParam: (page) => page.next ?? undefined,
  });
  // While it's scanned, its first page alone, put in place of the one
  // shown; the pages after it wait for the scan's end. Only while it's
  // scanned, and only one newer than what's shown: an answer that comes
  // after the end's refresh is older than it.
  const head = useQuery({
    queryKey: ["works", id, "head", round.n],
    queryFn: () => worksPage(id, ""),
    enabled: scanning && !filtered && works.data !== undefined,
    refetchInterval: scanning ? fillEvery : false,
  });
  const headNewer = scanning && !filtered && head.data !== undefined && head.dataUpdatedAt > works.dataUpdatedAt;
  useEffect(() => {
    if (!headNewer || !head.data) return;
    const first = head.data;
    client.setQueryData<InfiniteData<Page, string>>(["works", id], (was) =>
      was && was.pages[0] !== first ? { ...was, pages: [withFirst(first, was.pages), ...was.pages.slice(1)] } : was,
    );
  }, [client, id, head.data, headNewer]);
  // The next page loads as the end of the grid comes near. After one
  // failed, only Show more asks again: kept here, as the first page put in
  // place while it's scanned clears the query's own error.
  const end = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = works;
  const [nextFailed, setNextFailed] = useState<Error | null>(null);
  // Another filter is another list: what failed under the last one is gone.
  const listed = JSON.stringify(filters);
  const [failedFor, setFailedFor] = useState(listed);
  if (failedFor !== listed) {
    setFailedFor(listed);
    setNextFailed(null);
  }
  useEffect(() => {
    if (isFetchNextPageError && works.error) setNextFailed(works.error);
  }, [isFetchNextPageError, works.error]);
  const showMore = () => {
    setNextFailed(null);
    void fetchNextPage();
  };
  useEffect(() => {
    const marker = end.current;
    if (!marker || !hasNextPage || nextFailed || typeof IntersectionObserver === "undefined") return;
    const seen = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting) && !isFetchingNextPage) void fetchNextPage();
      },
      { rootMargin: "800px 0px" },
    );
    seen.observe(marker);
    return () => seen.disconnect();
  }, [hasNextPage, isFetchingNextPage, nextFailed, fetchNextPage]);

  // One the profile doesn't see answers as one that doesn't exist.
  if ((libraries.data && !library) || (works.error instanceof Failure && works.error.status === 404))
    return <NothingHere />;
  // A work moved from one page to the next while they're refreshed
  // separately shows once.
  const seen = new Set<string>();
  const items = (works.data?.pages.flatMap((page) => page.items) ?? []).filter(
    (work) => !seen.has(work.id) && seen.add(work.id),
  );
  const total = works.data?.pages[0]?.total;
  // Movies and shows have Filters; the other kinds' come with them.
  const filterable = library?.kind === "movies" || library?.kind === "shows";
  const noun = (n: number) =>
    library?.kind === "shows" ? t("shows", { count: n, shown: count(n) }) : t("titles", { count: n, shown: count(n) });
  return (
    <div className="library">
      <LibraryHead library={library}>
        {/* Only films are read for now. */}
        {isAdmin(me) && library?.kind === "movies" && (
          <Button icon="refresh" onClick={() => scan.mutate()} busy={scan.isPending && t("askingForScan")}>
            {t("scanNow")}
          </Button>
        )}
      </LibraryHead>
      <Stale
        className="mb-4"
        error={works.isRefetchError ? works.error : scanning && head.isError ? head.error : null}
        retry={() => void (works.isRefetchError ? works.refetch() : head.refetch())}
      />
      {filterable ? (
        <LibraryFilters
          library={id}
          filters={filters}
          onChange={setFilters}
          count={`${scanning ? `${t("scanning")} ` : scan.isSuccess ? `${t("scanQueued")} ` : ""}${total !== undefined ? noun(total) : ""}`}
        />
      ) : (
        <p className="tools" role="status">
          {scanning ? `${t("scanning")} ` : scan.isSuccess && `${t("scanQueued")} `}
          {total !== undefined && t("titles", { count: total, shown: count(total) })}
        </p>
      )}
      {scan.error && <Problem error={scan.error} />}
      {nextFailed && <Problem error={nextFailed} />}
      {/* A failure after they're shown leaves them shown, and says so above. */}
      {works.error && !works.isFetchNextPageError && !works.data && (
        <Problem error={works.error} retry={() => void works.refetch()} />
      )}
      {!works.data && !works.error && <GridSkeleton />}
      {works.data &&
        (items.length === 0 && filtered ? (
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
        ) : items.length === 0 ? (
          <EmptyState icon={kindIcon(library?.kind ?? "")} title={t("empty.title")}>
            {isAdmin(me) ? t("empty.admin") : t("empty.member")}
          </EmptyState>
        ) : (
          <PosterGrid works={items} place={`library:${id}:${listed}`} />
        ))}
      <div ref={end} />
      {hasNextPage && (
        <p className="load-more">
          <Button busy={isFetchingNextPage && t("loadingMore")} onClick={showMore}>
            {t("showMore")}
          </Button>
        </p>
      )}
    </div>
  );
}
