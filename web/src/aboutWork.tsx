// What a film's or show's page holds below its hero (DESIGN.md#below-the-hero,
// specs/web.md#a-works-page): the facts line the hero carries, shared by
// films and shows; the details (the tagline and bylines beside a grid of
// facts, Picture and sound among them); Cast & crew as a row of faces, its
// See all a page of its own; and More like this.
import { useQuery } from "@tanstack/react-query";
import { Fragment, useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useParams } from "react-router";
import { api, call, Failure, isAdmin, type WorkDetail, workQuery } from "./api";
import { PosterCard, Shelf } from "./browse";
import { caseless } from "./caseless";
import { andList, channels, compact, decimal, isHdr, resolution } from "./format";
import { i18n, locale, t as tAll } from "./i18n";
import { countryName, languageCode, languageName } from "./names";
import { NothingHere } from "./nothingHere";
import { useMe } from "./requests/data";
import { EditLabels } from "./EditLabels";
import { NotHereCardView } from "./requests/NotHere";
import type { components } from "./schema";
import { useSetCurrentLibrary } from "./shell";
import { showQuery } from "./shows/progress";
import { Icon, Problem, Skeleton, usePageTitle } from "./ui";

type Credit = components["schemas"]["CreditInfo"];
type PageFacts = components["schemas"]["PageFactsInfo"];

/** Where a person's page goes back to: this work's page. */
export function fromWork(work: { id: string; title: string }) {
  return { from: { href: `/works/${work.id}`, label: work.title } };
}

/* ---- The facts line ---- */

/**
 * The hero's facts line, one piece for films and shows: the year (a show's
 * years), the length (a film's runtime, a show's seasons), the age rating
 * in its box, up to two genres, then the profile's state.
 */
export function FactsLine(props: {
  year: string | number | null | undefined;
  length?: ReactNode;
  /** An administrator's note on where its name came from. */
  note?: string | null;
  rating?: string | null;
  genres: readonly string[];
  watched: boolean;
}) {
  const { t } = useTranslation(["work", "common"]);
  const lead = [props.year, props.length, props.note].filter((fact) => fact != null && fact !== "");
  return (
    <p className="sheet-facts">
      {lead.map((fact, i) => (
        <span key={i}>{fact}</span>
      ))}
      {props.rating && (
        <span className="sheet-rating" aria-label={t("rated", { rating: props.rating })}>
          {props.rating}
        </span>
      )}
      {props.genres.length > 0 && <span>{props.genres.slice(0, 2).join(t("common:list.separator"))}</span>}
      {props.watched && <span className="watched-mark">{t("watched")}</span>}
    </p>
  );
}

/* ---- The details ---- */

/** One fact: its term and its value; `wide` takes two columns where there are two. */
export interface Fact {
  term: string;
  value: ReactNode;
  wide?: boolean;
}

/** A fact for each value given: the rest are left out. */
export function facts(...given: (Fact | null | false | undefined)[]): Fact[] {
  return given.filter((fact): fact is Fact => !!fact && fact.value != null && fact.value !== "");
}

/**
 * The details under the hero: the tagline and bylines (the lead) beside the
 * facts. With no lead, the facts keep narrow columns; with neither, nothing.
 */
export function Details({
  work,
  tagline,
  bylines,
  facts,
}: {
  work: WorkDetail;
  tagline?: string | null;
  bylines: ReactNode[];
  facts: Fact[];
}) {
  const { t } = useTranslation("work");
  const me = useMe();
  const admin = isAdmin(me);
  const labels = work.labels ?? [];
  const showLabels = work.kind !== "extra" && (admin || (me?.profile.main && labels.length > 0));
  const lead = !!tagline || bylines.length > 0;
  const hasFacts = facts.length > 0 || showLabels;
  if (!lead && !hasFacts) return null;
  return (
    <section className={lead ? "about" : "about no-lead"} aria-label={t("about.label")}>
      {lead && (
        <div className="about-lead">
          {tagline && (
            <p className="tagline" dir="auto">
              {tagline}
            </p>
          )}
          {bylines.map((byline, i) => (
            <Fragment key={i}>{byline}</Fragment>
          ))}
        </div>
      )}
      {hasFacts && (
        <dl className="about-facts">
          {facts.map((fact) => (
            <div key={fact.term} className={fact.wide ? "wide" : undefined}>
              <dt>{fact.term}</dt>
              <dd>{fact.value}</dd>
            </div>
          ))}
          {showLabels && (
            <div className="work-labels">
              <dt>{t("labels.term")}</dt>
              <dd>
                {labels.length > 0 && (
                  <span>
                    {labels.map((label, i) => (
                      <Fragment key={label}>
                        {i > 0 && " · "}
                        <bdi>{label}</bdi>
                      </Fragment>
                    ))}
                  </span>
                )}
                {admin && <EditLabels work={work} labels={labels} />}
              </dd>
            </div>
          )}
        </dl>
      )}
    </section>
  );
}

/** "Directed by A, B and C", each name a link to their page; nothing with no one. */
function Byline({
  label,
  people,
  work,
}: {
  label: string;
  people: readonly Credit[];
  work: { id: string; title: string };
}) {
  const { t } = useTranslation(["work", "common"]);
  if (people.length === 0) return null;
  return (
    <p className="sheet-byline">
      {label}{" "}
      {people.map((p, i) => (
        <span key={p.person}>
          {i > 0 && (i === people.length - 1 ? t("andLast") : t("common:list.separator"))}
          <Link className="byline-link" to={`/people/${p.person}`} state={fromWork(work)}>
            {p.name}
          </Link>
        </span>
      ))}
    </p>
  );
}

/** The roles a page's bylines name, besides Starring. */
const BYLINED = { movie: ["director", "writer"], show: ["creator"] } as const;

/** Whether a row of faces has no cast and only people the bylines already name. */
function onlyBylines(credits: readonly Credit[], row: readonly { person: string }[], kind: "movie" | "show"): boolean {
  if (credits.some((c) => c.role === "cast")) return false;
  const roles: readonly string[] = BYLINED[kind];
  const named = new Set(credits.filter((c) => roles.includes(c.role)).map((c) => c.person));
  return row.every((face) => named.has(face.person));
}

/** The bylines a page leads with: a film's director, writers and stars; a show's creators and stars. */
export function bylines(work: { id: string; title: string; credits: readonly Credit[] }, kind: "movie" | "show") {
  // Each person once (an actor credited twice is one of the three).
  const of = (role: string) =>
    work.credits.filter(
      (c, i, all) => c.role === role && all.findIndex((d) => d.role === role && d.person === c.person) === i,
    );
  const starring: [string, Credit[]] = [tAll("work:about.starring"), of("cast").slice(0, 3)];
  const lines: [string, Credit[]][] =
    kind === "show"
      ? [[tAll("work:about.createdBy"), of("creator")], starring]
      : [[tAll("work:directedBy"), of("director")], [tAll("work:about.writtenBy"), of("writer")], starring];
  return lines
    .filter(([, people]) => people.length > 0)
    .map(([label, people]) => <Byline key={label} label={label} people={people} work={work} />);
}

/**
 * The facts a film and a show share, after their own first ones: studios
 * (a show's networks), countries, the original title when it isn't the
 * title, the original language when it isn't the library's, and the
 * outside score with its votes, named by where it's from.
 */
export function sharedFacts(
  work: PageFacts & { title: string; original_title?: string | null; library?: { language?: string } | null },
  kind: "movie" | "show",
): Fact[] {
  const libraryLanguage = work.library?.language;
  const several = (n: number) => n > 1;
  // A page kept from an older server (offline, or a kept screen) has neither.
  const studios = (work.studios as string[] | undefined) ?? [];
  const countries = (work.countries as string[] | undefined) ?? [];
  const original = work.original_title?.trim();
  const language = work.original_language ? languageCode(work.original_language) : null;
  const libraryCode = libraryLanguage ? languageCode(libraryLanguage) : null;
  return facts(
    studios.length > 0 && {
      term:
        kind === "show"
          ? tAll(several(studios.length) ? "work:about.networks" : "work:about.network")
          : tAll(several(studios.length) ? "work:about.studios" : "work:about.studio"),
      value: andList(studios),
    },
    countries.length > 0 && {
      term: tAll(several(countries.length) ? "work:about.countries" : "work:about.country"),
      value: andList(countries.map(countryName)),
    },
    !!original &&
      original !== work.title && {
        term: tAll("work:about.originalTitle"),
        value: (
          <span lang={language ?? undefined} dir="auto">
            {original}
          </span>
        ),
      },
    // Only when the library's language is known: a page kept from an older server hasn't it.
    !!language &&
      !!libraryCode &&
      language !== libraryCode && {
        term: tAll("work:about.originalLanguage"),
        value: languageName(language),
      },
    work.audience_rating != null && {
      term: work.audience_provider
        ? tAll("work:about.score", { provider: providerName(work.audience_provider) })
        : tAll("work:about.scoreUnnamed"),
      value: (
        <>
          {decimal(work.audience_rating, 1)}
          <span className="out-of">
            {work.audience_votes
              ? tAll("work:about.outOfVotes", { votes: compact(work.audience_votes), count: work.audience_votes })
              : tAll("work:about.outOf")}
          </span>
        </>
      ),
    },
  );
}

/** A provider's name as people know it: "TMDB". */
export function providerName(provider?: string | null): string {
  if (!provider) return tAll("work:providers.unknown");
  const key = `work:providers.${provider}`;
  return i18n.exists(key)
    ? tAll(key as `work:providers.${"tmdb" | "imdb" | "tvdb"}`)
    : provider.toLocaleUpperCase(locale());
}

/** What copies hold, each different picture and sound once, as the server sums them up. */
export type Formats = components["schemas"]["FormatsInfo"];

/**
 * What the library holds, in plain words (Picture and sound): each
 * picture, best first, then the languages its main audio can be heard in
 * with the most channels any has, then audio description where there is
 * one. "4K HDR, 1080p · English and French 5.1 · Audio description".
 */
export function pictureAndSound(formats: Formats): string | null {
  const ranked = [...formats.pictures].sort(
    (a, b) => pixels(b) - pixels(a) || Number(isHdr(b.dynamic_range)) - Number(isHdr(a.dynamic_range)),
  );
  const pictures = [
    ...new Set(
      ranked
        .map((c) => {
          const name = resolution(c.width, c.height);
          return name && (isHdr(c.dynamic_range) ? tAll("work:about.hdr", { picture: name }) : name);
        })
        .filter((name): name is string => !!name),
    ),
  ];
  const languages = [
    ...new Set(
      formats.audio
        .map((track) => track.language)
        .filter((code): code is string => !!code)
        .map(languageCode),
    ),
  ]
    .filter((code) => code !== "und" && code !== "zxx" && code !== "mul")
    .map(languageName);
  const most = channels(Math.max(0, ...formats.audio.map((track) => track.channels ?? 0)));
  const sound = [languages.length > 0 ? andList(languages) : null, most].filter(Boolean).join(" ");
  const described = formats.audio_description ? tAll("common:audio.description") : null;
  const parts = [pictures.join(tAll("common:list.separator")), sound, described].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : null;
}

function pixels(picture: { width?: number | null; height?: number | null }): number {
  return (picture.width ?? 0) * (picture.height ?? 0);
}

/* ---- Cast & crew ---- */

/** How many faces the row shows; See all has the rest. */
const ROW = 20;
/** How many of those who made it the row shows, after the cast. */
const MAKERS = 4;

/**
 * The faces of Cast & crew: the cast in billing order, then its directors,
 * writers and creators (four at most), twenty in all, each person once;
 * with neither, the crew it has. `total` is how many entries See all
 * lists, `more` whether it lists any the row doesn't.
 */
export function faces(credits: readonly Credit[]): { row: Entry[]; total: number; more: boolean } {
  const { cast, crew } = entries(credits);
  const lead = crew
    .filter((e) => e.makes !== Infinity)
    .sort((a, b) => a.makes - b.makes)
    .slice(0, MAKERS);
  // Who acts in what they made, billed where the cast's places reach, is
  // that face only; one billed past them is a maker's face instead.
  const billed = new Map(cast.map((e, i) => [e.person, i]));
  const makers = lead.filter((e) => !((billed.get(e.person) ?? Infinity) < ROW - lead.length));
  const making = new Set(makers.map((e) => e.person));
  const shown = [...cast.filter((e) => !making.has(e.person)).slice(0, ROW - makers.length), ...makers];
  const row = shown.length > 0 ? shown : crew.slice(0, ROW);
  const all = [...cast, ...crew];
  const faced = new Set(row.map((e) => e.person));
  return { row, total: all.length, more: all.some((e) => !faced.has(e.person)) };
}

/**
 * Cast & crew: a row of faces, each opening the person; See all opens the
 * full list. Left out when it has no cast and only the people the
 * bylines already name: See all would add no one.
 */
export function CastRow({
  work,
  kind,
}: {
  work: { id: string; title: string; credits: readonly Credit[] };
  kind: "movie" | "show";
}) {
  const { t } = useTranslation("work");
  if (work.credits.length === 0) return null;
  const { row, total, more } = faces(work.credits);
  if (!more && onlyBylines(work.credits, row, kind)) return null;
  return (
    <Shelf
      title={t("credits.title")}
      rowClassName="faces"
      more={more ? { to: `/works/${work.id}/cast`, label: t("about.seeAll", { count: total }) } : undefined}
    >
      {row.map((face) => (
        <Link
          key={face.person}
          className="face"
          to={`/people/${face.person}`}
          state={fromWork(work)}
          aria-label={face.part ? t("about.face", { name: face.name, part: face.part }) : face.name}
        >
          <Portrait name={face.name} photo={face.photo} className="face-photo" />
          <strong aria-hidden="true">{face.name}</strong>
          {face.part && <small aria-hidden="true">{face.part}</small>}
        </Link>
      ))}
    </Shelf>
  );
}

/**
 * See all (`/works/{id}/cast`): a work's whole Cast & crew as a page of its
 * own, searchable past 24, so Back from a person comes back to it.
 */
export function CastPage() {
  const { id = "" } = useParams();
  const { t } = useTranslation("work");
  const work = useQuery(workQuery(id));
  const isShow = work.data?.kind === "show";
  // A show's credits are its show's, as its page has them.
  const show = useQuery({ ...showQuery(id), enabled: isShow });
  const title = work.data?.title;
  usePageTitle(title ? t("about.castOf", { title }) : undefined);
  useSetCurrentLibrary(work.data?.library?.id ?? null);
  if (work.error instanceof Failure && work.error.status === 404) return <NothingHere />;
  const error = work.error ?? show.error;
  const data = work.data && (isShow ? show.data : work.data);
  if (error && !data)
    return <Problem error={error} retry={() => void (show.error ? show.refetch() : work.refetch())} />;
  if (!work.data || !data) {
    return (
      <div className="title cast-page" aria-busy="true">
        <Skeleton className="title-bone" />
        <Skeleton className="line-bone" />
        <Skeleton className="line-bone" />
      </div>
    );
  }
  const whole = { id: work.data.id, title: work.data.title, credits: data.credits };
  return (
    <article className="title cast-page">
      <Link className="back" to={`/works/${whole.id}`}>
        <Icon name="left" />
        {whole.title}
      </Link>
      <Credits work={whole} />
    </article>
  );
}

/* ---- Cast & crew: the whole list ---- */

/** How many credits a list has before it offers to search them. */
const SEARCH_FROM = 24;

/** A crew role in words: "Director", "Music"; one the client doesn't know, as the server names it. */
export function roleWord(role: string): string {
  const key = `work:crew.${role}`;
  return i18n.exists(key)
    ? tAll(key as `work:crew.${"director" | "writer" | "producer" | "composer" | "creator" | "guest"}`)
    : role.charAt(0).toLocaleUpperCase(locale()) + role.slice(1);
}

/** One person in Cast & crew, with every part they had in it. */
interface Entry {
  person: string;
  name: string;
  photo?: Credit["photo"];
  part: string;
  /** How they made it, for the row of faces: director 0, creator 1, writer 2; anything else Infinity. */
  makes: number;
}

const MAKES: Record<string, number> = { director: 0, creator: 1, writer: 2 };

/**
 * Cast in the order credited, then guest stars, each person once with all
 * their characters; crew a person at a time with all their jobs, directors
 * first.
 */
function entries(credits: readonly Credit[]): { cast: Entry[]; crew: Entry[] } {
  type Gathered = Omit<Entry, "part"> & { parts: string[] };
  const cast = new Map<string, Gathered>();
  const crew = new Map<string, Gathered>();
  for (const credit of credits) {
    // An episode's guest stars are cast too. One whose character isn't known is a guest.
    const acts = credit.role === "cast" || credit.role === "guest";
    const into = acts ? cast : crew;
    const entry = into.get(credit.person) ?? {
      person: credit.person,
      name: credit.name,
      photo: credit.photo,
      parts: [],
      makes: Infinity,
    };
    const part = (acts && credit.character) || (credit.role === "cast" ? "" : roleWord(credit.role));
    if (part && !entry.parts.includes(part)) entry.parts.push(part);
    entry.makes = Math.min(entry.makes, MAKES[credit.role] ?? Infinity);
    entry.photo ??= credit.photo;
    into.set(credit.person, entry);
  }
  const done = ({ parts, ...entry }: Gathered, by: string): Entry => ({ ...entry, part: parts.join(by) });
  return {
    cast: [...cast.values()].map((e) => done(e, " / ")),
    crew: [...crew.values()].sort((a, b) => Number(b.makes === 0) - Number(a.makes === 0)).map((e) => done(e, ", ")),
  };
}

/** A name's initials, for a person without a photo: its first and last words' ("Clemens von Wedemeyer", CW). */
export function initials(name: string): string {
  const words = name.split(/\s+/).filter(Boolean);
  return [words[0], words.length > 1 ? words.at(-1) : undefined]
    .map((word) => (word ? ([...word][0] ?? "") : ""))
    .join("")
    .toLocaleUpperCase(locale());
}

/** A round photo, or their initials. */
export function Portrait({
  name,
  photo,
  className,
}: {
  name: string;
  photo?: components["schemas"]["PhotoInfo"] | null;
  className: string;
}) {
  return photo ? (
    <img className={className} src={photo.address} alt="" loading="lazy" />
  ) : (
    <span className={`${className} person-initials`} aria-hidden="true">
      {initials(name)}
    </span>
  );
}

/** The whole Cast & crew, searchable past 24, each person opening with Back to See all. */
function Credits({ work }: { work: { id: string; title: string; credits: readonly Credit[] } }) {
  const { t } = useTranslation("work");
  const from = { from: { href: `/works/${work.id}/cast`, label: t("about.castOf", { title: work.title }) } };
  const [find, setFind] = useState("");
  const heading = useId();
  if (work.credits.length === 0) return null;
  const { cast, crew } = entries(work.credits);
  const total = cast.length + crew.length;
  const words = caseless(find.trim());
  const matches = (entry: Entry) =>
    !words || caseless(entry.name).includes(words) || caseless(entry.part).includes(words);
  const groups = (
    [
      [t("credits.cast"), cast.filter(matches)],
      [t("credits.crew"), crew.filter(matches)],
    ] as const
  ).filter(([, list]) => list.length > 0);
  const shown = groups.reduce((n, [, list]) => n + list.length, 0);
  return (
    <section className="credits" aria-labelledby={heading}>
      <div className="credit-heading">
        <h1 id={heading}>{t("credits.title")}</h1>
        <span className="credit-count" role="status">
          {words ? t("credits.someOf", { count: total, shown, total }) : t("credits.count", { count: total })}
        </span>
      </div>
      {total > SEARCH_FROM && (
        <label className="credit-search">
          <Icon name="search" />
          <input
            type="search"
            aria-label={t("credits.findLabel")}
            placeholder={t("credits.find")}
            value={find}
            onChange={(e) => setFind(e.target.value)}
          />
        </label>
      )}
      {groups.map(([label, list]) => (
        <section key={label} className="credit-group" aria-label={label}>
          <h2>{label}</h2>
          <ul className="cast-list">
            {list.map((entry) => (
              <li key={entry.person}>
                <Portrait name={entry.name} photo={entry.photo} className="cast-photo" />
                <div className="credit-name">
                  <Link className="credit-link" to={`/people/${entry.person}`} state={from}>
                    {entry.name}
                  </Link>
                  {entry.part && <small>{entry.part}</small>}
                </div>
                <Icon name="right" className="credit-go" />
              </li>
            ))}
          </ul>
        </section>
      ))}
      {shown === 0 && (
        <p className="no-credit">
          {t("credits.noMatches")}{" "}
          <button type="button" className="link-button" onClick={() => setFind("")}>
            {t("credits.clearSearch")}
          </button>
        </p>
      )}
    </section>
  );
}

/* ---- More like this ---- */

/** What's like a work, in the libraries, as the profile may see it: best first. */
export function relatedQuery(work: string) {
  return {
    // Not under ["work", id], so a change to the work alone doesn't ask
    // again; the lists' refreshes (marks, My List, the catalog) do.
    queryKey: ["related", work],
    queryFn: () => call(api.GET("/api/v1/works/{id}/related", { params: { path: { id: work } } })),
  };
}

/** More like this: a shelf of Home's poster cards, left out when there's nothing like it. */
export function MoreLikeThis({ work }: { work: Pick<WorkDetail, "id"> }) {
  const { t } = useTranslation("work");
  const related = useQuery(relatedQuery(work.id));
  const items = related.data?.items ?? [];
  const elsewhere = related.data?.not_here ?? [];
  if (items.length === 0 && elsewhere.length === 0) return null;
  return (
    <Shelf title={t("about.likeThis")}>
      {items.map((item) => (
        <PosterCard key={item.id} work={item} />
      ))}
      {elsewhere.map((card) => (
        <NotHereCardView key={`${card.kind}:${card.tmdb}`} card={card} />
      ))}
    </Shelf>
  );
}
