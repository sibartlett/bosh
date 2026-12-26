// A person's page (specs/web.md#a-persons-page, DESIGN.md#person-page):
// their photo, name, what they're known for, when and where they were
// born, and a biography clamped to three lines; then their works the
// profile can see, newest first, each with their part, and a choice of
// the jobs that narrow the list, with counts, kept in the address.
import { SearchBack } from "./SearchBack";
import { useQuery } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useLocation, useParams } from "react-router";
import { api, call, Failure } from "./api";
import { count, longDate } from "./format";
import { t } from "./i18n";
import type { components } from "./schema";
import { GridSkeleton, MissingArt, Picture } from "./browse";
import { CardWithMenu, WorkCardMenu } from "./collections/CardMenu";
import {
  EmptyState,
  Icon,
  kindIcon,
  NamesLine,
  Problem,
  Skeleton,
  Stale,
  Unseen,
  useClamped,
  usePageTitle,
} from "./ui";
import { Portrait, roleWord } from "./aboutWork";
import { NotHereCardView } from "./requests/NotHere";
import { episodeOf, placeLine } from "./shows/cards";
import "./work.css";

type PersonDetail = components["schemas"]["PersonDetail"];
type PersonWork = components["schemas"]["PersonWorkInfo"];

/** The jobs a person's work is chosen by, in the order the choice lists them; their names are `person:departments`. */
const departments = ["acting", "directing", "writing", "producing", "music"] as const;

type Department = (typeof departments)[number];

/** The department a role is in. */
function departmentOf(role: string): Department {
  const of: Record<string, Department> = {
    cast: "acting",
    guest: "acting",
    director: "directing",
    creator: "writing",
    writer: "writing",
    producer: "producing",
    composer: "music",
  };
  return of[role] ?? "acting";
}

/** What a role's department is called: "Acting", for a search's person card too. */
export function knownAs(role: string): string {
  return t(`person:departments.${departmentOf(role)}`);
}

/** Their departments, most works first: what they're known for. */
function knownFor(works: PersonWork[]): [Department, string, number][] {
  const counts = new Map<Department, number>();
  for (const { roles } of works) {
    for (const department of new Set(roles.map((r) => departmentOf(r.role)))) {
      counts.set(department, (counts.get(department) ?? 0) + 1);
    }
  }
  return departments
    .filter((key) => counts.has(key))
    .map((key): [Department, string, number] => [key, t(`person:departments.${key}`), counts.get(key) ?? 0])
    .sort((a, b) => b[2] - a[2]);
}

/** What they did in it: "as Neil", "Director, Writer", or both. */
function partIn(work: Pick<PersonWork, "roles">): string {
  // A guest star whose character isn't known is only a guest.
  const plays = (r: PersonWork["roles"][number]) => r.role === "cast" || !!r.character;
  const acted = work.roles.filter(plays);
  const jobs = work.roles.filter((r) => !plays(r)).map((r) => roleWord(r.role));
  const characters = acted.map((r) => r.character).filter(Boolean);
  const playing =
    acted.length === 0
      ? ""
      : characters.length > 0
        ? t("person:as", { characters: characters.join(" / ") })
        : t("person:cast");
  return [playing, [...new Set(jobs)].join(", ")].filter(Boolean).join(" · ");
}

export function PersonPage() {
  const { id = "", role } = useParams();
  return <Person key={id} id={id} role={role} />;
}

function Person({ id, role }: { id: string; role?: string }) {
  const location = useLocation();
  const { t } = useTranslation("person");
  const person = useQuery({
    queryKey: ["person", id],
    queryFn: () => call(api.GET("/api/v1/people/{id}", { params: { path: { id } } })),
  });
  const missing = person.error instanceof Failure && person.error.status === 404;
  usePageTitle(missing ? t("notFound.title") : person.data?.name);
  // Back to where they came from; a visit by address goes back to Search.
  const from = (location.state as { from?: { href: string; label: string } } | null)?.from ?? {
    href: "/search",
    label: t("search"),
  };
  const back = (
    <SearchBack>
      <Link className="back" to={from.href}>
        <Icon name="left" />
        {from.label}
      </Link>
    </SearchBack>
  );
  if (missing) {
    return (
      <EmptyState icon="search" title={t("notFound.title")} level={1} action={<Link to="/search">{t("search")}</Link>}>
        {t("notFound.body")}
      </EmptyState>
    );
  }
  if (person.error && !person.data) return <Problem error={person.error} retry={() => void person.refetch()} />;
  if (!person.data) {
    return (
      <div aria-busy="true">
        {back}
        <div className="person-head">
          <Skeleton className="person-photo" />
        </div>
        <GridSkeleton count={6} />
      </div>
    );
  }
  return (
    <>
      <Stale className="mb-4" error={person.isRefetchError ? person.error : null} retry={() => void person.refetch()} />
      {back}
      <Loaded person={person.data} role={role} />
    </>
  );
}

function Loaded({ person, role }: { person: PersonDetail; role?: string }) {
  // A choice keeps the way back.
  const state: unknown = useLocation().state;
  const { t } = useTranslation("person");
  const roles = knownFor(person.works);
  const total = person.works.length;
  // The choice holds only the jobs that narrow the list: one in every
  // title adds nothing, and names the first choice instead.
  const narrowing = roles.filter(([, , n]) => n < total);
  const whole = roles.filter(([, , n]) => n === total);
  const allLabel = whole.length === 1 && whole[0] ? whole[0][1] : t("all");
  const chosen = narrowing.some(([key]) => key === role) ? role : "all";
  const works = person.works.filter((w) => chosen === "all" || w.roles.some((r) => departmentOf(r.role) === chosen));
  const elsewhere = (person.not_here ?? []).filter(
    (w) => chosen === "all" || w.roles.some((r) => departmentOf(r.role) === chosen),
  );
  const born = person.born ? t("born", { date: longDate(person.born) }) : null;
  const died = person.died ? t("died", { date: longDate(person.died) }) : null;
  const base = `/people/${person.id}`;
  return (
    <>
      <div className="person-head">
        <Portrait name={person.name} photo={person.photo} className="person-photo" />
        <div className="person-info">
          <h1>{person.name}</h1>
          <p className="person-facts">
            {roles.length > 0 && <span>{roles.map(([, label]) => label).join(" · ")}</span>}
            {born && (
              <span>
                {born}
                {person.birthplace && (
                  <>
                    , <span className="nowrap">{person.birthplace}</span>
                  </>
                )}
              </span>
            )}
            {died && <span>{died}</span>}
          </p>
        </div>
        {person.biography && <Biography text={person.biography} />}
      </div>
      <section className="person-works" aria-labelledby="works-title">
        <div className="person-works-head">
          <h2 id="works-title">
            <Trans
              t={t}
              i18nKey="inYourLibraries"
              components={{
                count: <span className="credit-count">{t("titles", { count: total, shown: count(total) })}</span>,
              }}
            />
          </h2>
          {narrowing.length > 0 && (
            <nav className="section-links person-roles" aria-label={t("showWorkIn")}>
              {[["all", allLabel, total] as const, ...narrowing].map(([key, label, n]) => (
                <Link
                  key={key}
                  to={key === "all" ? base : `${base}/${key}`}
                  state={state}
                  replace
                  aria-current={key === chosen ? "page" : undefined}
                >
                  {label}
                  <small>{count(n)}</small>
                </Link>
              ))}
            </nav>
          )}
        </div>
        <ul className="poster-grid" role="list">
          {works.map((w) => (
            <li key={w.work.id}>
              <WorkCard work={w} />
            </li>
          ))}
        </ul>
      </section>
      {elsewhere.length > 0 && (
        <section className="person-works rq-other" aria-labelledby="not-here-title">
          <div className="person-works-head">
            <h2 id="not-here-title">
              <Trans
                t={t}
                i18nKey="notHere"
                components={{
                  count: (
                    <span className="credit-count">
                      {t("titles", { count: elsewhere.length, shown: count(elsewhere.length) })}
                    </span>
                  ),
                }}
              />
            </h2>
          </div>
          <ul className="poster-grid" role="list">
            {elsewhere.map((w) => (
              <li key={`${w.title.kind}:${w.title.tmdb}`}>
                <NotHereCardView card={w.title} part={partIn(w)} />
              </li>
            ))}
          </ul>
        </section>
      )}
    </>
  );
}

/** Three lines of their story, and More when the clamp hides some. */
function Biography({ text }: { text: string }) {
  const { t } = useTranslation("person");
  const [open, setOpen] = useState(false);
  const bio = useRef<HTMLParagraphElement>(null);
  const clamped = useClamped(bio, open, text);
  return (
    <div className="person-story">
      <p ref={bio} id="person-bio" className={open ? "person-bio open" : "person-bio"} dir="auto">
        {text}
      </p>
      {(clamped || open) && (
        <button
          type="button"
          className="link-button"
          aria-controls="person-bio"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {open ? t("less") : t("more")}
        </button>
      )}
    </div>
  );
}

/** One of their works: its poster, title, year and their part, and its ⋯ as any card's. */
function WorkCard({ work: credit }: { work: PersonWork }) {
  const { t } = useTranslation(["common", "person"]);
  const { work } = credit;
  const part = partIn(credit);
  // The server names the show only to a profile that sees it.
  const show = episodeOf(work);
  return (
    <CardWithMenu label={work.title} menu={(props) => <WorkCardMenu work={work} {...props} />}>
      {(handlers) => (
        <Link className={work.available ? "entry" : "entry unavailable"} to={`/works/${work.id}`} {...handlers}>
          <span className="cover">
            {work.poster ? (
              <Picture src={work.poster.address} width={work.poster.width} height={work.poster.height} />
            ) : (
              <MissingArt icon={kindIcon(work.kind === "show" ? "shows" : "movies")} />
            )}
          </span>
          <strong dir="auto">{work.title}</strong>{" "}
          {show && (
            <>
              <small className="wrap-anywhere">
                <NamesLine text={placeLine(show)} names={[show.show_title]} wraps />
              </small>{" "}
            </>
          )}
          <small>
            {work.year != null && <span>{work.year}</span>}
            {work.year != null && part && " · "}
            {part && <span className="credit-part">{part}</span>}
          </small>
          <Unseen>{!work.available && t("person:unavailable")}</Unseen>
        </Link>
      )}
    </CardWithMenu>
  );
}
