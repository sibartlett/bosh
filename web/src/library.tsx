// A library (specs/web.md#libraries): its works as a grid of posters, by
// title, a page at a time as the person scrolls; administrators can scan
// it. Sorts, filters, the alphabet bar, Recommended and Collections come
// with the server's browse description.
import { useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useParams } from "react-router";
import { api, call, type Me } from "./api";
import { isAdmin, librariesQuery } from "./shell";
import { GridSkeleton, PosterGrid, useFilling } from "./browse";
import { Button, EmptyState, Icon, kindIcon, Problem } from "./ui";

/** How many works a page asks for. */
const PAGE = 100;

export function LibraryPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  // Another library starts at its top.
  return <Library key={id} id={id} me={me} />;
}

function Library({ id, me }: { id: string; me: Me }) {
  const libraries = useQuery(librariesQuery);
  const library = libraries.data?.items.find((l) => l.id === id);
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id } } })),
  });
  const filling = useFilling(scan.submittedAt);
  const works = useInfiniteQuery({
    queryKey: ["works", id],
    queryFn: ({ pageParam }) =>
      call(
        api.GET("/api/v1/libraries/{id}/works", {
          params: { path: { id }, query: { limit: PAGE, ...(pageParam ? { after: pageParam } : {}) } },
        }),
      ),
    initialPageParam: "",
    getNextPageParam: (page) => page.next ?? undefined,
    // While a scan asked for here runs, or nothing's here yet, what it
    // finds arrives as it goes, for a while.
    refetchInterval: (query) => {
      const first = query.state.data?.pages[0];
      return filling(scan.isSuccess || first?.items.length === 0, first?.total);
    },
  });
  // The next page loads as the end of the grid comes near.
  const end = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = works;
  useEffect(() => {
    const marker = end.current;
    // After a page failed, only Show more asks again.
    if (!marker || !hasNextPage || isFetchNextPageError || typeof IntersectionObserver === "undefined") return;
    const seen = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting) && !isFetchingNextPage) void fetchNextPage();
      },
      { rootMargin: "800px 0px" },
    );
    seen.observe(marker);
    return () => seen.disconnect();
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);

  if (libraries.data && !library) {
    return <EmptyState icon="libraries" title="There's no such library" level={1} />;
  }
  const items = works.data?.pages.flatMap((page) => page.items) ?? [];
  const total = works.data?.pages[0]?.total;
  return (
    <div className="library">
      <div className="library-head">
        <div className="library-name">
          <Icon name={kindIcon(library?.kind ?? "")} />
          <h1>{library?.name ?? " "}</h1>
        </div>
        {/* Only films are read for now. */}
        {isAdmin(me) && library?.kind === "movies" && (
          <Button icon="refresh" onClick={() => scan.mutate()} busy={scan.isPending && "Asking for a scan…"}>
            Scan now
          </Button>
        )}
      </div>
      <p className="tools" role="status">
        {scan.isSuccess && "A scan is queued; works arrive here as it finds them. "}
        {total !== undefined && (total === 1 ? "1 title" : `${total} titles`)}
      </p>
      {scan.error && <Problem error={scan.error} />}
      {works.isFetchNextPageError && works.error && <Problem error={works.error} />}
      {/* A failure after they're shown leaves them shown. */}
      {works.error && !works.isFetchNextPageError && !works.data && <Problem error={works.error} retry={() => void works.refetch()} />}
      {!works.data && !works.error && <GridSkeleton />}
      {works.data &&
        (items.length === 0 ? (
          <EmptyState icon={kindIcon(library?.kind ?? "")} title="Nothing here yet">
            {isAdmin(me)
              ? "Its works arrive as its folders are read. Scan now if you've just added files."
              : "Its works arrive as its folders are read."}
          </EmptyState>
        ) : (
          <PosterGrid works={items} />
        ))}
      <div ref={end} />
      {hasNextPage && (
        <p className="load-more">
          <Button busy={isFetchingNextPage && "Loading more…"} onClick={() => void fetchNextPage()}>
            Show more
          </Button>
        </p>
      )}
    </div>
  );
}
