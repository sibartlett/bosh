// Requests (specs/web.md#requests-and-the-calendar, DESIGN.md#requests), in
// two pages. Requests (`/requests`) leads with Your requests, the
// profile's own as a row of cards (what couldn't be got, what's on its way,
// what's ready and not yet watched), then rows of titles that aren't here
// to request. All requests (`/requests/all`, and for administrators
// Everyone's at `/requests/all/everyone`) lists every request, grouped as
// Couldn't get, On the way, Ready to watch and Following; each row opens
// its title and says what was asked, for which library, who asked and when,
// and its state, with Play, Request again or Remove. A card that couldn't
// be got, and the administrator's indicator, open All requests at the
// request's line (`/requests/all/<id>`).
import { useQuery } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate, useParams } from "react-router";
import { isAdmin, type Me } from "../api";
import { libraryKindOf, MissingArt, Picture, Shelf, ShelfSkeleton } from "../browse";
import { ago, andList, count, longDate } from "../format";
import { t as i18n } from "../i18n";
import { NothingHere } from "../nothingHere";
import { buttonClass, EmptyState, Icon, kindIcon, Problem, Skeleton, Spinner, Stale, usePageTitle } from "../ui";
import {
  byReady,
  follows,
  onYours,
  placesFor,
  requestsListed,
  requestsQuery,
  rowsQuery,
  stateWords,
  useRequestOptions,
  watchedBy,
  whatAsked,
  whoAndWhen,
  yourRow,
  type RequestOptions,
  type RequestsRow,
  type RequestView,
} from "./data";
import { NotHereCardView } from "./NotHere";
import { AgainButton, CardBar, RemoveRequest, RequestLine, StateBar } from "./Request";
import "./requests.css";

/** Requests' row kinds this client draws. */
const KNOWN_ROWS = new Set<string>(["trending", "popular", "cinemas", "like_requested"]);

/** `/requests/*`: Requests, or All requests and the line it was opened at. */
export function RequestsPage({ me }: { me: Me }) {
  const admin = isAdmin(me);
  const options = useRequestOptions();
  const [first, whose, line] = (useParams()["*"] ?? "").split("/");
  // A member's page stays while it has requests, though it may make no more.
  if (!admin && options && !requestsListed(options)) return <NothingHere />;
  if (first === "everyone") return <Navigate to="/requests/all/everyone" replace />;
  if (first === "all") {
    const everyone = whose === "everyone";
    if (everyone && !admin) return <Navigate to="/requests/all" replace />;
    return <AllRequests me={me} options={options} everyone={everyone} line={everyone ? line : whose} />;
  }
  if (first) return <Navigate to="/requests" replace />;
  return <Requests me={me} options={options} />;
}

/**
 * `/discover`, where Discover was (RQ6, gone in RQ9): Requests for a
 * profile with rows of titles to request, which is where Discover's went;
 * else Home.
 */
export function DiscoverGone() {
  const options = useRequestOptions();
  const rows = useQuery({ ...rowsQuery, enabled: mayHaveRows(options) });
  const settled = options && (!mayHaveRows(options) || rows.data || rows.error);
  if (!settled) return <Spinner />;
  const any = rows.data?.rows.some((row) => KNOWN_ROWS.has(row.kind));
  return <Navigate to={any ? "/requests" : "/"} replace />;
}

/** Whether `options` (once known) has rows of titles that aren't here to show: TMDB's lists for this profile. */
export function mayHaveRows(options: RequestOptions | undefined): boolean {
  return !!options?.may && !!options.not_here;
}

function Requests({ me, options }: { me: Me; options: RequestOptions | undefined }) {
  const { t } = useTranslation("requests");
  usePageTitle(t("pageTitle"));
  const admin = isAdmin(me);
  const list = useQuery({ ...requestsQuery(admin), enabled: admin || requestsListed(options) });
  const rows = useQuery({ ...rowsQuery, enabled: mayHaveRows(options) });
  const all = list.data?.requests ?? [];
  const own = me.profile.id;
  const yours = yourRow(all, own);
  const anyToList = all.some((r) => onYours(r, own)) || (admin && all.length > 0);
  const shown = rows.data?.rows.filter((row) => KNOWN_ROWS.has(row.kind)) ?? [];
  const toRequest = useAnchoredRows(yours.map((r) => r.id).join(" "));
  if (list.error && !list.data) return <Problem error={list.error} retry={() => void list.refetch()} />;
  const allLink = (
    <Link className={buttonClass("secondary", "rq-all-link min-h-9 px-3")} to="/requests/all">
      <Icon name="requests" />
      {t("all.link")}
    </Link>
  );
  const head = (withLink: boolean) => (
    <div className="library-head">
      <div className="library-name">
        <Icon name="requests" />
        <h1>{t("pageTitle")}</h1>
      </div>
      {withLink && allLink}
    </div>
  );
  const loading = !options || (list.isPending && list.fetchStatus !== "idle");
  const rowsLoading = rows.isPending && rows.fetchStatus !== "idle";
  if (loading || (yours.length === 0 && rowsLoading)) {
    return (
      <div className="library rq-requests">
        {head(false)}
        <div aria-busy="true">
          <ShelfSkeleton />
          <ShelfSkeleton />
        </div>
      </div>
    );
  }
  const stale = (
    <Stale
      className="mb-4"
      error={list.isRefetchError ? list.error : rows.isRefetchError ? rows.error : null}
      retry={() => {
        if (list.isRefetchError) void list.refetch();
        if (rows.isRefetchError) void rows.refetch();
      }}
    />
  );
  if (yours.length === 0 && shown.length === 0) {
    if (anyToList) {
      // Requests followed, watched or another's, and nothing to request: only the way to them.
      return (
        <div className="library rq-requests">
          {head(false)}
          {stale}
          <EmptyState icon="requests" title={t("empty.nothingOnWay")} action={allLink} />
        </div>
      );
    }
    const tmdb = rows.data?.tmdb ?? true;
    const [line, action] =
      options.not_here && tmdb
        ? [
            t("empty.line"),
            <Link key="search" className="empty-link" to="/search">
              {t("empty.search")}
            </Link>,
          ]
        : options.not_here && admin
          ? [
              t("empty.noTmdb"),
              <Link key="connections" className="empty-link" to="/settings/connections">
                {t("empty.connections")}
              </Link>,
            ]
          : [placesFor(options, "show").length > 0 ? t("empty.lineSeasons") : null, null];
    return (
      <div className="library rq-requests">
        {head(false)}
        {stale}
        <EmptyState icon="requests" title={t("empty.title")} action={action}>
          {line}
        </EmptyState>
      </div>
    );
  }
  return (
    <div className="library rq-requests">
      {head(yours.length === 0 && anyToList)}
      {stale}
      {yours.length > 0 && (
        <Shelf className="rq-yours" title={t("yourRequests")} more={{ to: "/requests/all", label: t("all.link") }}>
          {yours.map((r) => (
            <RequestCard key={r.id} request={r} me={me} options={options} />
          ))}
        </Shelf>
      )}
      {shown.length > 0 && (
        <div className="rq-find" role="region" aria-label={t("toRequest")} {...toRequest}>
          {shown.map((row) => (
            <TitlesRow key={row.kind} row={row} />
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * Keeps a card pressed on the rows under the pointer as Your requests
 * above it changes (a request made from the rows joins it, the row
 * appearing if it wasn't there): the page scrolls by as much. Safari
 * doesn't anchor scrolling, and the page opts out where browsers do, so
 * it moves once, by this.
 */
function useAnchoredRows(yours: string) {
  const region = useRef<HTMLDivElement | null>(null);
  // Where the rows began on the page, and Your requests, at the last drawing.
  const last = useRef<{ top: number; yours: string } | null>(null);
  // A press on the rows since, which may make a request.
  const pressed = useRef(false);
  useLayoutEffect(() => {
    const element = region.current;
    if (!element) {
      last.current = null;
      return;
    }
    const top = element.getBoundingClientRect().top + window.scrollY;
    const before = last.current;
    if (pressed.current && before && before.yours !== yours && top !== before.top) {
      pressed.current = false;
      window.scrollBy(0, top - before.top);
    }
    last.current = { top, yours };
  });
  return {
    ref: region,
    onClickCapture: () => {
      pressed.current = true;
    },
  };
}

function TitlesRow({ row }: { row: RequestsRow }) {
  const { t } = useTranslation("requests");
  return (
    <Shelf title={row.title} className="rq-shelf">
      {row.titles.map((title) => (
        <NotHereCardView
          key={`${title.kind}:${title.tmdb}`}
          card={title}
          plain
          part={title.out ? t("state.out", { date: longDate(title.out) }) : undefined}
        />
      ))}
    </Shelf>
  );
}

/** The poster of a request's title, or the missing art of its kind. */
function RequestPoster({ request: r, sizes }: { request: RequestView; sizes?: string }) {
  return r.poster ? (
    <Picture src={r.poster.address} width={r.poster.width} height={r.poster.height} sizes={sizes} />
  ) : (
    <MissingArt icon={kindIcon(libraryKindOf(r.kind))} />
  );
}

/**
 * A request as a card on Your requests: its state at its foot, a bar on
 * the poster while it's on its way, Play once ready, and "Couldn't get it",
 * which opens All requests at its line.
 */
function RequestCard({
  request: r,
  me,
  options,
}: {
  request: RequestView;
  me: Me;
  options: RequestOptions | undefined;
}) {
  const { t } = useTranslation("requests");
  const library = options?.libraries.find((p) => p.library === r.library)?.name;
  const words = stateWords(r, { admin: isAdmin(me), library });
  const to = `/works/${r.work}`;
  const what = whatAsked(r);
  const label = [r.title, r.year, what, words.head].filter((x) => x != null && x !== "").join(", ");
  return (
    <div className="rq-card" data-request={r.id}>
      <Link className="entry" to={to} aria-label={label}>
        <span className="cover">
          <RequestPoster request={r} />
          <CardBar request={r} />
        </span>
        <strong>
          <bdi>{r.title}</bdi>
        </strong>
        <small>{[r.year, what].filter((x) => x != null && x !== "").join(" · ")}</small>
      </Link>
      {r.state === "available" ? (
        <Link className="rq-small" to={to} aria-label={t("card.play", { title: r.title })}>
          <Icon name="play" />
          {t("row.play")}
        </Link>
      ) : r.state === "failed" ? (
        <Link
          className="rq-line is-bad rq-why"
          to={`/requests/all/${r.id}`}
          aria-label={t("card.why", { title: r.title })}
        >
          <Icon name="alert" />
          <span>{words.head}</span>
        </Link>
      ) : (
        <RequestLine request={r} library={library} />
      )}
    </div>
  );
}

/** All requests' groups, in order. */
const GROUPS = ["failed", "going", "ready", "following"] as const;
type Group = (typeof GROUPS)[number];

/** The group a request is listed in. */
function groupOf(r: RequestView): Group {
  if (r.state === "failed") return "failed";
  if (follows(r)) return "following";
  return r.state === "available" ? "ready" : "going";
}

function AllRequests({
  me,
  options,
  everyone,
  line,
}: {
  me: Me;
  options: RequestOptions | undefined;
  everyone: boolean;
  /** The request whose line to open at, from a card or the indicator. */
  line: string | undefined;
}) {
  const { t } = useTranslation("requests");
  usePageTitle(t("all.title"));
  const admin = isAdmin(me);
  const list = useQuery({ ...requestsQuery(admin), enabled: admin || requestsListed(options) });
  useArrivedAt(line, !!list.data, everyone);
  if (list.error && !list.data) return <Problem error={list.error} retry={() => void list.refetch()} />;
  const all = list.data?.requests ?? [];
  const own = all.filter((r) => onYours(r, me.profile.id));
  const shown = everyone ? all : own;
  // Newest first: Ready to watch by when each arrived, the rest by when asked.
  const groups = GROUPS.map((key) => {
    const rows = shown.filter((r) => groupOf(r) === key);
    return [key, rows.sort(key === "ready" ? byReady : (a, b) => b.made - a.made)] as const;
  }).filter(([, rows]) => rows.length > 0);
  return (
    <div className="library rq-requests rq-all-page">
      <Link className="back" to="/requests">
        <Icon name="left" />
        {t("pageTitle")}
      </Link>
      <div className="library-head">
        <div className="library-name">
          <h1>{t("all.title")}</h1>
        </div>
        {admin && (
          <nav className="section-links search-kinds rq-whose" aria-label={t("whose")}>
            <Link to="/requests/all" replace aria-current={everyone ? undefined : "page"}>
              {t("yours")}
              <small>{count(own.length)}</small>
            </Link>
            <Link to="/requests/all/everyone" replace aria-current={everyone ? "page" : undefined}>
              {t("everyone")}
              <small>{count(all.length)}</small>
            </Link>
          </nav>
        )}
      </div>
      <Stale className="mb-4" error={list.isRefetchError ? list.error : null} retry={() => void list.refetch()} />
      {!list.data ? (
        <div aria-busy="true">
          <Skeleton className="h-24" />
        </div>
      ) : groups.length === 0 ? (
        <EmptyState
          icon="requests"
          title={everyone ? t("empty.everyone") : t("empty.title")}
          action={
            <Link className="empty-link" to="/requests">
              {t("empty.requests")}
            </Link>
          }
        />
      ) : (
        groups.map(([key, rows]) => (
          <section key={key} className="rq-group" aria-labelledby={`rq-group-${key}`}>
            <h2 id={`rq-group-${key}`}>
              {t(`groups.${key}`)}
              <small>{count(rows.length)}</small>
            </h2>
            <ul className="rq-rows" role="list">
              {rows.map((r) => (
                <Row key={r.id} request={r} me={me} options={options} everyone={everyone} />
              ))}
            </ul>
          </section>
        ))
      )}
    </div>
  );
}

/**
 * Arriving at a request's line: once the list is drawn, its line in view,
 * its title focused and the line tinted a moment; the address then drops
 * the request, so going back or drawing again doesn't jump.
 */
function useArrivedAt(line: string | undefined, drawn: boolean, everyone: boolean) {
  const navigate = useNavigate();
  useEffect(() => {
    if (!line || !drawn) return;
    navigate(everyone ? "/requests/all/everyone" : "/requests/all", { replace: true });
    // After the shell has taken in the new address, which focuses the page.
    window.setTimeout(() => {
      const row = document.querySelector<HTMLElement>(`.rq-row[data-request="${CSS.escape(line)}"]`);
      if (!row) return;
      row.classList.add("rq-arrived");
      row.scrollIntoView?.({ block: "center" });
      row.querySelector<HTMLElement>(".rq-row-title")?.focus({ preventScroll: true });
      window.setTimeout(() => row.classList.remove("rq-arrived"), 1600);
    }, 0);
  }, [line, drawn, everyone, navigate]);
}

function Row({
  request: r,
  me,
  options,
  everyone,
}: {
  request: RequestView;
  me: Me;
  options: RequestOptions | undefined;
  everyone: boolean;
}) {
  const { t } = useTranslation("requests");
  const admin = isAdmin(me);
  const library = options?.libraries.find((p) => p.library === r.library)?.name;
  const words = stateWords(r, { admin, library });
  const to = `/works/${r.work}`;
  const what = [whatAsked(r), library ? t("row.where", { library }) : null].filter(Boolean).join(" · ");
  const who = everyone || r.by.length > 1 ? whoAndWhen(r, me) : t("row.requestedWhen", { when: ago(r.made) });
  // Ready to watch says it in its heading: its line says since when.
  const ready = r.state === "available" && !follows(r);
  const since = ready && r.ready_at != null ? t("row.since", { when: ago(r.ready_at) }) : null;
  // On Everyone's, who has watched it: it stays there until it goes, as the household's record.
  const saw = everyone ? r.by.filter((p) => watchedBy(r, p)) : [];
  const sawWords =
    saw.length === 0
      ? null
      : r.by.length === 1
        ? t("row.watched")
        : t("row.watchedBy", { names: whoWatched(r, saw, me) });
  // "Since yesterday · Watched" under Ready to watch; elsewhere the state, then its line and who watched.
  const head = since ? [since, sawWords].filter(Boolean).join(" · ") : words.head;
  const sub = since ? "" : [words.sub, sawWords].filter(Boolean).join(" · ");
  return (
    <li className="rq-row" data-request={r.id}>
      <Link className="rq-row-art" to={to} tabIndex={-1} aria-hidden="true">
        <span className="rq-thumb">
          <RequestPoster request={r} sizes="56px" />
        </span>
      </Link>
      <div className="rq-row-main">
        <Link className="rq-row-title" to={to}>
          <bdi>{r.title}</bdi>
          {r.year != null && <span className="rq-year">{r.year}</span>}
        </Link>
        {what && <span className="rq-row-what">{what}</span>}
        <span className="rq-by">{who}</span>
      </div>
      <div className="rq-row-state">
        <p className={`rq-line is-${words.tone}`}>
          <Icon name={words.icon} />
          <span>{head}</span>
        </p>
        {r.state === "downloading" && <StateBar request={r} label={t("row.barLabel", { title: r.title })} />}
        {sub && <p className="rq-sub">{sub}</p>}
      </div>
      <div className="rq-row-actions">
        {r.state === "available" && (
          <Link className={buttonClass("secondary", "min-h-9 px-3")} to={to}>
            <Icon name="play" />
            {t("row.play")}
          </Link>
        )}
        {r.state === "failed" && options?.may && (
          <AgainButton
            request={r}
            title={r.title}
            className={buttonClass("secondary", "min-h-9 px-3")}
            label={t("row.again")}
          />
        )}
        {/* A ready one too where no more can be made, so the page can be emptied. */}
        {(r.state !== "available" || (options && !options.may)) && (
          <RemoveRequest
            request={r}
            title={r.title}
            me={me}
            className={buttonClass("quiet", "min-h-9 px-3")}
            label={t("row.remove")}
          />
        )}
      </div>
    </li>
  );
}

/** "Alex and you": those of `r`'s askers in `saw`, by name. */
function whoWatched(r: RequestView, saw: string[], me: Me): string {
  const names = saw.map((p) => (p === me.profile.id ? i18n("requests:you") : r.names[r.by.indexOf(p)] || ""));
  return andList(names.filter(Boolean));
}
