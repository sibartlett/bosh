// Requests (specs/web.md#requests-and-the-calendar, DESIGN.md#requests), in
// two pages. Requests (`/requests`) leads with Your requests, the
// profile's own as a row of cards (what couldn't be got, what's on its way,
// what's ready and not yet watched, what has gone since), then rows of titles that aren't here
// to request. All requests (`/requests/all`, and for administrators
// Everyone's at `/requests/all/everyone`) lists every request, grouped as
// Couldn't get, On the way, Ready to watch, Not here and Following; each row
// opens its title and says what was asked, for which library, who asked and
// when, and its state, with Play, Request, Request again or Remove. A card that couldn't
// be got, and Needs attention in the bell, open All requests at the
// request's line (`/requests/all/<id>`). A row of titles to request whose
// list holds more than it shows has See all, its whole list as a grid (`/requests/list/<kind>`,
// RequestsList.tsx).
import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useLocation, useParams } from "react-router";
import { isAdmin, type Me } from "../api";
import { libraryKindOf, MissingArt, Picture, Shelf, ShelfSkeleton } from "../browse";
import { ago, count } from "../format";
import { NothingHere } from "../nothingHere";
import {
  buttonClass,
  EmptyState,
  Icon,
  kindIcon,
  NamesLine,
  Problem,
  Skeleton,
  Spinner,
  Stale,
  Unseen,
  usePageTitle,
} from "../ui";
import {
  byReady,
  follows,
  goneToAsk,
  hasCome,
  namesOf,
  onYours,
  optionsQuery,
  playsNow,
  placesFor,
  requestsListed,
  requestsQuery,
  rowsQuery,
  stateWords,
  watchedBy,
  whatAsked,
  whoAndWhen,
  yourRow,
  type RequestOptions,
  type RequestsRow,
  type RequestView,
} from "./data";
import { NotHereCardView } from "./NotHere";
import { KNOWN_ROWS, listPath, outPart, RequestsList } from "./RequestsList";
import {
  AgainButton,
  CardBar,
  RemoveRequest,
  RequestButton,
  RequestLine,
  StateBar,
  useCanRequest,
  type Subject,
} from "./Request";
import "./requests.css";

/** `/requests/*`: Requests, or All requests and the line it was opened at. */
export function RequestsPage({ me }: { me: Me }) {
  const admin = isAdmin(me);
  const asked = useQuery(optionsQuery);
  const options = asked.data;
  const [first, whose, line] = (useParams()["*"] ?? "").split("/");
  const list = useQuery({ ...requestsQuery(admin), enabled: admin || requestsListed(options) });
  if (first === "everyone") return <Navigate to="/requests/all/everyone" replace />;
  // Without what it may request, a page that waits on it says why; an
  // administrator's All requests doesn't wait, and says it above the list.
  if (asked.error && !options && !(admin && first === "all"))
    return <Problem error={asked.error} retry={() => void asked.refetch()} />;
  // A member's page stays while it has requests, though it may make no more.
  if (!admin && options && !requestsListed(options)) return <NothingHere />;
  // A row's See all, for a profile that may request titles that aren't here.
  if (first === "list") return <RequestsList me={me} kind={whose ?? ""} options={options} />;
  if (first === "all") {
    const everyone = whose === "everyone";
    if (everyone && !admin) return <Navigate to="/requests/all" replace />;
    return (
      <AllRequests
        me={me}
        options={options}
        optionsFailed={asked.error && !options ? { error: asked.error, retry: () => void asked.refetch() } : null}
        list={list}
        everyone={everyone}
        line={everyone ? line : whose}
      />
    );
  }
  if (first) return <Navigate to="/requests" replace />;
  return <Requests me={me} options={options} list={list} />;
}

/**
 * `/discover`, where Discover was (RQ6, gone in RQ9): Requests for a
 * profile with rows of titles to request, which is where Discover's went;
 * else Home.
 */
export function DiscoverGone() {
  const asked = useQuery(optionsQuery);
  const options = asked.data;
  const { rows, shown } = useShownRows(options);
  // Requests says why, if what the profile may request, or its rows, can't be had.
  if ((asked.error && !options) || (rows.error && !rows.data)) return <Navigate to="/requests" replace />;
  const settled = options && (!rows.isEnabled || rows.data);
  if (!settled) return <Spinner />;
  return <Navigate to={shown.length > 0 ? "/requests" : "/"} replace />;
}

/**
 * Requests' rows of titles that aren't here, and those of them this client
 * draws: asked for once `options` says the profile may request them.
 */
function useShownRows(options: RequestOptions | undefined) {
  const rows = useQuery({ ...rowsQuery, enabled: !!options?.may && options.not_here === "on" });
  return { rows, shown: rows.data?.rows.filter((row) => KNOWN_ROWS.has(row.kind)) ?? [] };
}

type RequestsQuery = UseQueryResult<{ requests: RequestView[] }>;

function Requests({ me, options, list }: { me: Me; options: RequestOptions | undefined; list: RequestsQuery }) {
  const { t } = useTranslation("requests");
  usePageTitle(t("pageTitle"));
  const admin = isAdmin(me);
  const { rows, shown } = useShownRows(options);
  const all = list.data?.requests ?? [];
  const own = me.profile.id;
  const yours = yourRow(all, own);
  const anyToList = all.some((r) => onYours(r, own)) || (admin && all.length > 0);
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
  const rowsStale = rows.isEnabled && rows.isRefetchError;
  const stale = (
    <Stale
      className="mb-4"
      error={list.isRefetchError ? list.error : rowsStale ? rows.error : null}
      retry={() => {
        if (list.isRefetchError) void list.refetch();
        if (rowsStale) void rows.refetch();
      }}
    />
  );
  // The rows not had, where they'd be: not "nothing", but that they couldn't be asked for.
  const rowsFailed = rows.isEnabled && rows.error && !rows.data && (
    <Problem className="mb-4" error={rows.error} retry={() => void rows.refetch()} />
  );
  if (yours.length === 0 && shown.length === 0 && rowsFailed) {
    return (
      <div className="library rq-requests">
        {head(anyToList)}
        {stale}
        {rowsFailed}
      </div>
    );
  }
  if (yours.length === 0 && shown.length === 0) {
    const noTmdb = admin && options.not_here === "no_tmdb";
    if (anyToList && !noTmdb) {
      // Requests followed, watched or another's, and nothing to request: only the way to them.
      return (
        <div className="library rq-requests">
          {head(false)}
          {stale}
          <EmptyState icon="requests" title={t("empty.nothingOnWay")} action={allLink} />
        </div>
      );
    }
    // Titles to find through Search, or (for an administrator, without TMDB) where to connect it.
    let line: string | null = placesFor(options, "show").length > 0 ? t("empty.lineSeasons") : null;
    let action = null;
    if (options.not_here === "on") {
      line = t("empty.line");
      action = (
        <Link className="empty-link" to="/search">
          {t("empty.search")}
        </Link>
      );
    } else if (noTmdb) {
      line = t("empty.noTmdb");
      action = (
        <Link className="empty-link" to="/settings/connections">
          {t("empty.connections")}
        </Link>
      );
    }
    return (
      <div className="library rq-requests">
        {head(anyToList)}
        {stale}
        <EmptyState icon="requests" title={anyToList ? t("empty.nothingOnWay") : t("empty.title")} action={action}>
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
            <RequestCard key={r.id} request={r} requests={all} me={me} options={options} />
          ))}
        </Shelf>
      )}
      {rowsFailed}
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
  // Where on the page the rows began at the last press on them, which may make a request.
  const pressedAt = useRef<number | null>(null);
  const topOf = (element: HTMLElement) => element.getBoundingClientRect().top + window.scrollY;
  useLayoutEffect(() => {
    const element = region.current;
    const before = pressedAt.current;
    if (!element || before === null) return;
    pressedAt.current = null;
    const top = topOf(element);
    if (top !== before) window.scrollBy(0, top - before);
  }, [yours]);
  return {
    ref: region,
    onClickCapture: () => {
      if (region.current) pressedAt.current = topOf(region.current);
    },
  };
}

function TitlesRow({ row }: { row: RequestsRow }) {
  const { t } = useTranslation("requests");
  const more = row.more
    ? { to: listPath(row.kind), label: t("seeAll.link"), name: t("seeAll.linkNamed", { name: row.title }) }
    : undefined;
  return (
    <Shelf title={row.title} more={more}>
      {row.titles.map((title) => (
        <NotHereCardView
          key={`${title.kind}:${title.tmdb}`}
          card={title}
          plain
          part={outPart(title, (date) => t("state.out", { date }))}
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
 * Request for what of `r` has gone, by all the `requests`, or null where
 * it isn't offered: what it asks for, into the library that went to.
 */
function useGoneRequest(r: RequestView, requests: RequestView[], me: Me) {
  const subject: Subject = { work: r.work, kind: r.kind, title: r.title, library: r.library, wentTo: r.library };
  const can = useCanRequest(subject);
  const gone = can ? goneToAsk(r, requests, me) : null;
  return gone && { subject, direct: gone.seasons.length > 0 ? gone : undefined };
}

/**
 * A request as a card on Your requests: its state at its foot, a bar on
 * the poster while it's on its way, Play once ready, Request once it has
 * gone, and "Couldn't get it", which opens All requests at its line.
 */
function RequestCard({
  request: r,
  requests,
  me,
  options,
}: {
  request: RequestView;
  /** All of them, for what of this one can be asked for. */
  requests: RequestView[];
  me: Me;
  options: RequestOptions | undefined;
}) {
  const { t } = useTranslation("requests");
  const library = options?.libraries.find((p) => p.library === r.library)?.name;
  const words = stateWords(r, { admin: isAdmin(me), library });
  const to = `/works/${r.work}`;
  const ask = useGoneRequest(r, requests, me);
  const plays = playsNow(r);
  // Play or Request at its foot: its caption says that some or all of it isn't here.
  const said = (r.state === "gone" && ask) || (plays && r.gone.length > 0) ? words.head : null;
  return (
    <div className="rq-card" data-request={r.id}>
      <Link className="entry" to={to}>
        <span className="cover">
          <RequestPoster request={r} />
          <CardBar request={r} />
        </span>
        <strong dir="auto">{r.title}</strong>{" "}
        <small>{[r.year, whatAsked(r), said].filter((x) => x != null && x !== "").join(" · ")}</small>
        {!said && <Unseen>{words.head}</Unseen>}
      </Link>
      {plays ? (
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
          <span>
            <NamesLine text={words.head} names={[library]} />
          </span>
        </Link>
      ) : r.state === "gone" && ask ? (
        <RequestButton {...ask} size="card" />
      ) : (
        <RequestLine request={r} library={library} />
      )}
    </div>
  );
}

/** All requests' groups, in order. */
const GROUPS = ["failed", "going", "ready", "gone", "following"] as const;
type Group = (typeof GROUPS)[number];

/** The group a request is listed in. */
function groupOf(r: RequestView): Group {
  if (r.state === "failed") return "failed";
  if (follows(r)) return "following";
  if (r.state === "gone") return "gone";
  return r.state === "available" ? "ready" : "going";
}

function AllRequests({
  me,
  options,
  optionsFailed,
  list,
  everyone,
  line,
}: {
  me: Me;
  options: RequestOptions | undefined;
  /** What the profile may request, not had: Request again and Remove wait on it. */
  optionsFailed: { error: Error; retry: () => void } | null;
  list: RequestsQuery;
  everyone: boolean;
  /** The request whose line to open at, from a card or the bell. */
  line: string | undefined;
}) {
  const { t } = useTranslation("requests");
  usePageTitle(t("all.title"));
  const admin = isAdmin(me);
  useArrivedAt(line, !!list.data);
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
    <div className="library rq-requests">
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
      <Stale
        className="mb-4"
        error={list.isRefetchError ? list.error : (optionsFailed?.error ?? null)}
        retry={() => {
          if (list.isRefetchError) void list.refetch();
          optionsFailed?.retry();
        }}
      />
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
                <Row key={r.id} request={r} requests={all} me={me} options={options} everyone={everyone} />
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
 * its title focused and the line tinted a moment, once a visit (as
 * Seasons.tsx's episode rows), so drawing again with new data doesn't jump.
 */
function useArrivedAt(line: string | undefined, drawn: boolean) {
  const visit = useLocation().key;
  useEffect(() => {
    if (!line || !drawn) return;
    const row = document.querySelector<HTMLElement>(`.rq-row[data-request="${CSS.escape(line)}"]`);
    if (!row) return;
    // After the shell, which focuses the page on a new address.
    const frame = requestAnimationFrame(() => {
      row.classList.add("rq-arrived");
      row.scrollIntoView?.({ block: "center" });
      row.querySelector<HTMLElement>(".rq-row-title")?.focus({ preventScroll: true });
      window.setTimeout(() => row.classList.remove("rq-arrived"), 1600);
    });
    return () => cancelAnimationFrame(frame);
  }, [line, drawn, visit]);
}

function Row({
  request: r,
  requests,
  me,
  options,
  everyone,
}: {
  request: RequestView;
  /** All of them, for what of this one can be asked for. */
  requests: RequestView[];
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
  const ask = useGoneRequest(r, requests, me);
  const plays = playsNow(r);
  // Ready to watch says it in its heading: its line says since when, after any of it that isn't here.
  const since = plays && !follows(r) && r.ready_at != null ? t("row.since", { when: ago(r.ready_at) }) : null;
  // On Everyone's, who has watched it: it stays there until it goes, as the household's record.
  const saw = everyone ? r.by.filter((p) => watchedBy(r, p)) : [];
  const sawWords =
    saw.length === 0 ? null : r.by.length === 1 ? t("row.watched") : t("row.watchedBy", { names: namesOf(r, saw, me) });
  // "Since yesterday · Watched" under Ready to watch; elsewhere the state, then its line and who watched.
  const partly = r.gone.length > 0 ? words.head : null;
  const head = since ? [partly, since, sawWords].filter(Boolean).join(" · ") : words.head;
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
        {what && (
          <span className="rq-row-what">
            <NamesLine text={what} names={[library]} wraps />
          </span>
        )}
        <span className="rq-by">
          <NamesLine text={who} names={r.names} wraps />
        </span>
      </div>
      <div className="rq-row-state">
        <p className={`rq-line is-${words.tone}`}>
          <Icon name={words.icon} />
          <span>
            <NamesLine text={head} names={[library, ...r.names]} />
          </span>
        </p>
        {r.state === "downloading" && <StateBar request={r} label={t("row.barLabel", { title: r.title })} />}
        {sub && (
          <p className="rq-sub">
            <NamesLine text={sub} names={r.names} wraps />
          </p>
        )}
      </div>
      <div className="rq-row-actions">
        {plays && (
          <Link className={buttonClass("secondary", "min-h-9 px-3")} to={to}>
            <Icon name="play" />
            {t("row.play")}
          </Link>
        )}
        {hasCome(r) && ask && <RequestButton {...ask} size="row" />}
        {r.state === "failed" && options?.may && (
          <AgainButton
            request={r}
            title={r.title}
            className={buttonClass("secondary", "min-h-9 px-3")}
            label={t("row.again")}
          />
        )}
        {/* A ready one too where the profile may make no more or its limits keep some titles from it, so the
            page can be emptied, and one followed, which stays while the show runs. */}
        {(r.state !== "available" || follows(r) || options?.not_here === "off") && (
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
