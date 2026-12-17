// What a film's or show's page holds below its hero (DESIGN.md#below-the-hero,
// specs/web.md#a-works-page): the facts line the hero carries, shared by
// films and shows; the details (the tagline and bylines beside a grid of
// facts, Picture and sound among them); Cast & crew as a row of faces, its
// See all a page of its own; and More like this.
import { useQuery } from "@tanstack/react-query";
import { Fragment, useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useParams } from "react-router";
import { api, call, type CopyInfo, Failure, type WorkDetail, workQuery } from "./api";
import { PosterCard, Shelf } from "./browse";
import { caseless } from "./caseless";
import { andList, channels, decimal, isHdr, longDate, resolution } from "./format";
import { libraryQuery } from "./folders";
import { i18n, locale, t as tAll } from "./i18n";
import { countryName, languageCode, languageName } from "./names";
import { NothingHere } from "./nothingHere";
import type { components } from "./schema";
import { showQuery } from "./shows/progress";
import { Icon, Problem, Skeleton, usePageTitle } from "./ui";

type Credit = components["schemas"]["CreditInfo"];
type PageFacts = components["schemas"]["PageFactsInfo"];

/** Where a person's page goes back to: this work's page, or its See all. */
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
export function Details({ tagline, bylines, facts }: { tagline?: string | null; bylines: ReactNode[]; facts: Fact[] }) {
  const { t } = useTranslation("work");
  const lead = !!tagline || bylines.length > 0;
  if (!lead && facts.length === 0) return null;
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
      {facts.length > 0 && (
        <dl className="about-facts">
          {facts.map((fact) => (
            <div key={fact.term} className={fact.wide ? "wide" : undefined}>
              <dt>{fact.term}</dt>
              <dd>{fact.value}</dd>
            </div>
          ))}
        </dl>
      )}
    </section>
  );
}

/** "Directed by A, B and C", each name a link to their page; nothing with no one. */
export function Byline({
  label,
  people,
  work,
}: {
  label: string;
  people: readonly Credit[];
  work: { id: string; title: string };
}) {
  const { t } = useTranslation(["work", "common"]);
  const unique = people.filter((p, i) => people.findIndex((q) => q.person === p.person) === i);
  if (unique.length === 0) return null;
  return (
    <p className="sheet-byline">
      {label}{" "}
      {unique.map((p, i) => (
        <span key={p.person}>
          {i > 0 && (i === unique.length - 1 ? t("andLast") : t("common:list.separator"))}
          <Link className="byline-link" to={`/people/${p.person}`} state={fromWork(work)}>
            {p.name}
          </Link>
        </span>
      ))}
    </p>
  );
}

/** The bylines a page leads with: a film's director, writers and stars; a show's creators and stars. */
export function bylines(work: { id: string; title: string; credits: readonly Credit[] }, kind: "movie" | "show") {
  const of = (role: string) => work.credits.filter((c) => c.role === role);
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
  work: PageFacts & { title: string; original_title?: string | null; library?: { id: string } | null },
  kind: "movie" | "show",
  libraryLanguage: string | null | undefined,
): Fact[] {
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
    // Only once the library's language is known, so it isn't said and then taken back.
    !!language &&
      !!libraryCode &&
      language !== libraryCode && {
        term: tAll("work:about.originalLanguage"),
        value: languageName(language),
      },
    work.audience_rating != null && {
      term: tAll("work:about.score", { provider: providerName(work.audience_provider) }),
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

/** A number as it's said short: "22K", "870". */
function compact(n: number): string {
  return n.toLocaleString(locale(), { notation: "compact", maximumFractionDigits: 1 });
}

/** The library's language, for Original language: unknown until asked. */
export function useLibraryLanguage(library: string | null | undefined): string | null {
  const detail = useQuery({ ...libraryQuery(library ?? ""), enabled: !!library, staleTime: 60_000 });
  return detail.data?.language ?? null;
}

/** A release date as the facts say it. */
export function dateFact(term: string, day: string | null | undefined): Fact | null {
  return day ? { term, value: longDate(day) } : null;
}

/**
 * What the library holds, in plain words (Picture and sound): each copy's
 * picture, best first, then the languages its main audio can be heard in
 * with the most channels any has, then audio description where there is
 * one. "4K HDR, 1080p · English and French 5.1 · Audio description".
 */
export function pictureAndSound(copies: readonly CopyInfo[]): string | null {
  const ranked = [...copies].sort(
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
  const tracks = copies.flatMap((c) => c.audio_tracks);
  const main = tracks.filter((track) => !track.commentary && !track.audio_description);
  const languages = [
    ...new Set(
      main
        .map((track) => track.language)
        .filter((code): code is string => !!code)
        .map(languageCode),
    ),
  ]
    .filter((code) => code !== "und" && code !== "zxx" && code !== "mul")
    .map(languageName);
  const most = channels(Math.max(0, ...main.map((track) => track.channels ?? 0)));
  const sound = [languages.length > 0 ? andList(languages) : null, most].filter(Boolean).join(" ");
  const described = tracks.some((track) => track.audio_description) ? tAll("work:about.audioDescription") : null;
  const parts = [pictures.join(tAll("common:list.separator")), sound, described].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : null;
}

function pixels(copy: CopyInfo): number {
  return (copy.width ?? 0) * (copy.height ?? 0);
}

/* ---- Cast & crew ---- */

/** How many faces the row shows; See all has the rest. */
const ROW = 20;
/** How many of those who made it the row shows, after the cast. */
const MAKERS = 4;

/** A face: one person, with every part they had in it. */
interface Face {
  person: string;
  name: string;
  photo?: Credit["photo"];
  part: string;
}

/**
 * The faces of Cast & crew: the cast in billing order, then its directors,
 * writers and creators (four at most), twenty in all; and how many people
 * See all lists.
 */
export function faces(credits: readonly Credit[]): { row: Face[]; total: number } {
  const people = new Map<string, Face & { parts: string[]; cast: boolean; makes: number }>();
  const rank = { director: 0, creator: 1, writer: 2 } as Record<string, number>;
  for (const credit of credits) {
    // The cast and the crew are each a person's entry in See all.
    const key = `${credit.role === "cast" ? "cast" : "crew"}:${credit.person}`;
    const entry = people.get(key) ?? {
      person: credit.person,
      name: credit.name,
      photo: credit.photo,
      part: "",
      parts: [],
      cast: credit.role === "cast",
      makes: Infinity,
    };
    const part = credit.role === "cast" ? (credit.character ?? "") : roleWord(credit.role);
    if (part && !entry.parts.includes(part)) entry.parts.push(part);
    if (credit.role in rank) entry.makes = Math.min(entry.makes, rank[credit.role]!);
    entry.photo ??= credit.photo;
    people.set(key, entry);
  }
  const all = [...people.values()].map((e) => ({ ...e, part: e.parts.join(e.cast ? " / " : ", ") }));
  const cast = all.filter((e) => e.cast);
  const makers = all
    .filter((e) => !e.cast && e.makes !== Infinity)
    .sort((a, b) => a.makes - b.makes)
    .slice(0, MAKERS);
  const row = [...cast.slice(0, ROW - makers.length), ...makers];
  return { row, total: all.length };
}

/** Cast & crew: a row of faces, each opening the person; See all opens the full list. */
export function CastRow({ work }: { work: { id: string; title: string; credits: readonly Credit[] } }) {
  const { t } = useTranslation("work");
  if (work.credits.length === 0) return null;
  const { row, total } = faces(work.credits);
  return (
    <Shelf
      title={t("credits.title")}
      rowClassName="faces"
      more={
        total > row.length ? { to: `/works/${work.id}/cast`, label: t("about.seeAll", { count: total }) } : undefined
      }
    >
      {row.map((face) => (
        <Link
          key={face.person}
          className="face"
          to={`/people/${face.person}`}
          state={fromWork(work)}
          aria-label={face.part ? t("about.face", { name: face.name, part: face.part }) : face.name}
        >
          {face.photo ? (
            <img src={face.photo.address} alt="" loading="lazy" />
          ) : (
            <span className="face-initials" aria-hidden="true">
              {initials(face.name)}
            </span>
          )}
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
  if (work.error instanceof Failure && work.error.status === 404) return <NothingHere />;
  const error = work.error ?? show.error;
  const data = work.data && (isShow ? show.data : work.data);
  if (error && !data)
    return <Problem error={error} retry={() => void (show.error ? show.refetch() : work.refetch())} />;
  if (!work.data || !data) {
    return (
      <div className="title cast-page" aria-busy="true">
        <Skeleton className="credits-bone" />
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
      <Credits
        work={whole}
        page
        from={{ from: { href: `/works/${whole.id}/cast`, label: t("about.castOf", { title: whole.title }) } }}
      />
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
    ? tAll(key as `work:crew.${"director" | "writer" | "producer" | "composer" | "creator"}`)
    : role.charAt(0).toLocaleUpperCase(locale()) + role.slice(1);
}

/** A row in Cast & crew: one person, with every part they had in it. */
interface Entry {
  person: string;
  name: string;
  photo?: Credit["photo"];
  part: string;
}

/**
 * Cast in the order credited, each person once with all their
 * characters; crew a person at a time with all their jobs, directors
 * first.
 */
function entries(credits: readonly Credit[]): { cast: Entry[]; crew: Entry[] } {
  type Gathered = { person: string; name: string; photo?: Credit["photo"]; parts: string[]; directs: boolean };
  const cast = new Map<string, Gathered>();
  const crew = new Map<string, Gathered>();
  for (const credit of credits) {
    const into = credit.role === "cast" ? cast : crew;
    const entry = into.get(credit.person) ?? {
      person: credit.person,
      name: credit.name,
      photo: credit.photo,
      parts: [],
      directs: false,
    };
    const part = credit.role === "cast" ? (credit.character ?? "") : roleWord(credit.role);
    if (part && !entry.parts.includes(part)) entry.parts.push(part);
    if (credit.role === "director") entry.directs = true;
    entry.photo ??= credit.photo;
    into.set(credit.person, entry);
  }
  const done = (entry: Gathered, by: string): Entry => ({
    person: entry.person,
    name: entry.name,
    photo: entry.photo,
    part: entry.parts.join(by),
  });
  return {
    cast: [...cast.values()].map((e) => done(e, " / ")),
    crew: [...crew.values()].sort((a, b) => Number(b.directs) - Number(a.directs)).map((e) => done(e, ", ")),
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

/**
 * The whole Cast & crew, searchable past 24: See all's page (`page`, its
 * heading the page's), each person opening with Back to `from`.
 */
export function Credits({
  work,
  page = false,
  from,
}: {
  work: { id: string; title: string; credits: readonly Credit[] };
  page?: boolean;
  from: ReturnType<typeof fromWork>;
}) {
  const { t } = useTranslation("work");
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
        {page ? <h1 id={heading}>{t("credits.title")}</h1> : <h2 id={heading}>{t("credits.title")}</h2>}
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
          <h3>{label}</h3>
          <ul className="cast-list">
            {list.map((entry) => (
              <li key={entry.person}>
                {entry.photo ? (
                  <img src={entry.photo.address} alt="" loading="lazy" />
                ) : (
                  <span className="cast-initial" aria-hidden="true">
                    {initials(entry.name)}
                  </span>
                )}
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
    queryKey: ["work", work, "related"],
    queryFn: () => call(api.GET("/api/v1/works/{id}/related", { params: { path: { id: work } } })),
  };
}

/** More like this: a shelf of Home's poster cards, left out when there's nothing like it. */
export function MoreLikeThis({ work }: { work: Pick<WorkDetail, "id"> }) {
  const { t } = useTranslation("work");
  const related = useQuery(relatedQuery(work.id));
  const items = related.data?.items ?? [];
  if (items.length === 0) return null;
  return (
    <Shelf title={t("about.likeThis")}>
      {items.map((item) => (
        <PosterCard key={item.id} work={item} />
      ))}
    </Shelf>
  );
}
