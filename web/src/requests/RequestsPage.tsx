// Requests (specs/web.md#requests-and-the-calendar,
// DESIGN.md#requests-and-discover): the profile's requests, and for
// administrators everyone's, grouped as Couldn't get, On the way and Ready
// to watch; empty, it points to Discover while that's in the navigation.
// Each row opens its title and says what was asked, for which
// library, who asked and when, and its state; Play once it's here, Request
// again once it couldn't be got, Remove while it's open.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link, useParams } from "react-router";
import { isAdmin, type Me } from "../api";
import { libraryKindOf, MissingArt, Picture } from "../browse";
import { useDiscoverShown } from "../discover/data";
import { ago, count } from "../format";
import { NothingHere } from "../nothingHere";
import { buttonClass, EmptyState, Icon, kindIcon, Problem, Skeleton, Stale, usePageTitle } from "../ui";
import {
  requestsListed,
  requestsQuery,
  stateWords,
  useRequestOptions,
  whatAsked,
  whoAndWhen,
  type RequestOptions,
  type RequestView,
} from "./data";
import { AgainButton, RemoveRequest, StateBar } from "./Request";
import "./requests.css";

/** The groups, in order, and the states each holds, in the order they're listed. */
const GROUPS = [
  ["failed", ["failed"]],
  ["going", ["downloading", "importing", "searching", "requested"]],
  ["ready", ["available"]],
] as const;

export function RequestsPage({ me }: { me: Me }) {
  const { t } = useTranslation("requests");
  usePageTitle(t("pageTitle"));
  const admin = isAdmin(me);
  const options = useRequestOptions();
  const sub = useParams()["*"];
  const everyone = admin && sub === "everyone";
  // A member's page stays while it has requests, though it may make no more.
  const listed = requestsListed(options);
  const list = useQuery({ ...requestsQuery(admin), enabled: admin || listed });
  // Where to find something to request, while Discover is in the navigation.
  const discover = useDiscoverShown();
  if (!admin && options && !listed) return <NothingHere />;
  if (list.error && !list.data) return <Problem error={list.error} retry={() => void list.refetch()} />;
  const all = list.data?.requests ?? [];
  const own = all.filter((r) => r.profile === me.profile.id || r.by.includes(me.profile.id));
  const shown = everyone ? all : own;
  const groups = GROUPS.map(
    ([key, states]) =>
      [
        key,
        shown
          .filter((r) => (states as readonly string[]).includes(r.state))
          .sort((a, b) => states.indexOf(a.state as never) - states.indexOf(b.state as never) || b.made - a.made),
      ] as const,
  ).filter(([, rows]) => rows.length > 0);
  return (
    <div className="library rq-requests">
      <div className="library-head">
        <div className="library-name">
          <Icon name="requests" />
          <h1>{t("pageTitle")}</h1>
        </div>
        {admin && (
          <nav className="section-links search-kinds rq-whose" aria-label={t("whose")}>
            <Link to="/requests" replace aria-current={everyone ? undefined : "page"}>
              {t("yours")}
              <small>{count(own.length)}</small>
            </Link>
            <Link to="/requests/everyone" replace aria-current={everyone ? "page" : undefined}>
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
            options?.not_here &&
            (discover ? (
              <Link className="empty-link" to="/discover">
                {t("empty.discover")}
              </Link>
            ) : (
              <Link className="empty-link" to="/search">
                {t("empty.search")}
              </Link>
            ))
          }
        >
          {!options?.not_here ? t("empty.lineSeasons") : discover ? t("empty.lineDiscover") : t("empty.line")}
        </EmptyState>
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
  return (
    <li className="rq-row">
      <Link className="rq-row-art" to={to} tabIndex={-1} aria-hidden="true">
        <span className="rq-thumb">
          {r.poster ? (
            <Picture src={r.poster.address} width={r.poster.width} height={r.poster.height} sizes="56px" />
          ) : (
            <MissingArt icon={kindIcon(libraryKindOf(r.kind))} />
          )}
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
          <span>{words.head}</span>
        </p>
        {r.state === "downloading" && <StateBar request={r} label={t("row.barLabel", { title: r.title })} />}
        {words.sub && <p className="rq-sub">{words.sub}</p>}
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
