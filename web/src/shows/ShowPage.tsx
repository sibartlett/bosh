// A show's page (specs/web.md#a-works-page, DESIGN.md#a-shows-seasons-and-episodes,
// mockups/web/index.html#show/show-slow-horses): the film page's banner
// and sheet, with Play naming the next episode ("Resume S5 E4") and its
// episode and time under it, the side facts counting episodes, and then
// the episodes: seasons as tabs (specials last), each with its summary
// and Mark season as watched, and a row for each episode. The season and
// an episode opened in its row are in the address
// (`/works/{show}/season-5/episode-4`).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation } from "react-router";
import { Failure, isAdmin, type WorkDetail, workQuery } from "../api";
import { showFolder, useFolders } from "../folders";
import { duration, longDate, timeLeft } from "../format";
import { NothingHere } from "../nothingHere";
import { FromTheStart, PlayButton } from "../play";
import { useSetCurrentLibrary } from "../shell";
import { Icon, kindIcon, Notice, Problem, Skeleton, UndoNote, usePageTitle, type Note } from "../ui";
import { MissingArt } from "../browse";
import { needsMatchQuery, useWaiting } from "../waiting";
import { InCollections } from "../collections/WorkItems";
import {
  Credits,
  WorkBanner,
  MoreMenu,
  PlaybackLine,
  shownCopy,
  Unmatched,
  useMe,
  type Chosen,
  type Flash,
} from "../work";
import { arrives, episodeCode, lastOf, numberFrom, rowTitle, seasonName, SPECIALS, type ShowDetail } from "./episodes";
import { Episodes } from "./Seasons";
import { comingIn, comingSeason, goingOn, markEpisodes, openingSeason, seasonQuery, showQuery } from "./progress";
import { ListButton, RatingButton } from "../myList/actions";
import "./shows.css";

export function ShowPage({ work, season, episode }: { work: WorkDetail; season?: string; episode?: string }) {
  const show = useQuery(showQuery(work.id));
  useSetCurrentLibrary(show.data?.library?.id ?? work.library?.id ?? null);
  if (show.error instanceof Failure && show.error.status === 404) return <NothingHere />;
  if (show.error && !show.data) return <Problem error={show.error} retry={() => void show.refetch()} />;
  if (!show.data) {
    return (
      <div className="title" aria-busy="true">
        <Skeleton className="film-banner" />
      </div>
    );
  }
  return (
    <Loaded
      work={work}
      show={show.data}
      season={numberFrom(season, "season")}
      episode={numberFrom(episode, "episode")}
    />
  );
}

/** The episodes of the show's own seasons, counted: watched, here and aired, and aired but missing. */
function counts(show: ShowDetail) {
  const own = show.seasons.filter((s) => s.number !== SPECIALS);
  const sum = (key: "missing" | "episodes") => own.reduce((n, s) => n + s[key], 0);
  return {
    seasons: own.length,
    watched: show.watched_episodes,
    here: show.episodes,
    missing: sum("missing"),
    episodes: sum("episodes"),
  };
}

/** "2022–2025", from the first and last air dates. */
function years(show: ShowDetail): string | null {
  const first = show.first_aired?.slice(0, 4) ?? (show.year != null ? String(show.year) : null);
  const last = show.last_aired?.slice(0, 4);
  if (!first) return null;
  return last && last !== first ? `${first}–${last}` : first;
}

function Loaded({
  work,
  show,
  season,
  episode,
}: {
  work: WorkDetail;
  show: ShowDetail;
  season: number | null;
  episode: number | null;
}) {
  const { t } = useTranslation(["shows", "work", "common"]);
  const me = useMe();
  const admin = me ? isAdmin(me) : false;
  const client = useQueryClient();
  const arrived = (useLocation().state as { flash?: string } | null)?.flash;
  const [flash, setFlash] = useState<Flash | null>(arrived ? { tone: "good", title: arrived } : null);
  const [note, setNote] = useState<Note | null>(null);
  const [chosen, setChosen] = useState<Chosen>({ copy: "best" });
  const unidentified = show.origin === "unidentified";
  const known = useWaiting(admin)(show.id);
  const waiting = unidentified && known === true;
  const count = counts(show);
  // Its folder, for administrators: the scanner's, from its first file.
  const folders = useFolders(admin);
  const needsMatch = useQuery({ ...needsMatchQuery, enabled: admin && unidentified });
  const firstFile = waiting ? needsMatch.data?.items.find((item) => item.id === show.id)?.path : undefined;
  const folder = admin && firstFile ? showFolder(firstFile, folders) : null;

  // Next up, as the server has it, and what's coming once the profile is caught up.
  const plays = show.next ?? null;
  const going = goingOn(show);
  const comingNumber = comingSeason(show);
  const comingQuery = useQuery({
    ...seasonQuery(show.id, comingNumber ?? 0),
    enabled: !going && comingNumber !== null,
  });
  const coming = comingQuery.data ? comingIn(comingQuery.data) : null;
  const playsDetail = useQuery({
    ...workQuery(plays?.id ?? ""),
    enabled: !!plays,
  });
  // A copy or track chosen was for that episode's file: another episode starts afresh.
  const [choiceFor, setChoiceFor] = useState(plays?.id);
  if (choiceFor !== plays?.id) {
    setChoiceFor(plays?.id);
    setChosen({ copy: "best" });
  }

  const shown = season !== null && show.seasons.some((s) => s.number === season) ? season : openingSeason(show);
  // At a season's address, the season after the show's name.
  usePageTitle(
    season === null || shown === null
      ? show.title
      : t("window.season", { show: show.title, season: seasonName(shown) }),
  );
  const facts = [
    years(show),
    count.seasons > 0 && shown !== null ? (
      <button
        type="button"
        className="link-button"
        aria-label={t("facts.jump", { seasons: t("facts.seasons", { count: count.seasons }) })}
        onClick={() => {
          const target = document.querySelector<HTMLElement>(
            '.episodes [aria-selected="true"], .episodes:not(:has(.season-tabs)) .episodes-head h2',
          );
          target?.focus({ preventScroll: true });
          target?.scrollIntoView?.({ block: "center" });
        }}
      >
        {t("facts.seasons", { count: count.seasons })}
      </button>
    ) : null,
    show.original_title && show.original_title !== show.title ? show.original_title : null,
    admin && waiting ? t("work:namedFromFolder") : null,
  ].filter((fact) => fact != null);
  const allWatched = count.here > 0 && count.watched >= count.here;
  const starring = show.credits.filter((c) => c.role === "cast").slice(0, 3);
  const creators = show.credits.filter((c) => c.role === "creator");

  // Play: the next episode, else the first from the start.
  const code = plays ? episodeCode(plays.season, plays.number ?? null) : undefined;
  const resume = plays?.why === "resume" ? (plays.resume ?? null) : null;
  const title = plays?.title ?? "";
  const playNote = going
    ? resume?.duration_ms
      ? t("next.going", { title, left: timeLeft(resume.position_ms, resume.duration_ms) })
      : plays?.duration_ms
        ? t("next.notBegun", { title, length: duration(plays.duration_ms) })
        : t("next.titleOnly", { title })
    : undefined;
  const caughtUp =
    !going && (plays?.why === "caught_up" || !plays)
      ? coming
        ? t("next.caughtUp", {
            code: episodeCode(coming.season, coming.episode.number, lastOf(coming.episode)),
            title: rowTitle(coming.episode),
            when: coming.episode.date ? arrives(coming.episode.date, undefined, true) : t("next.soon"),
          })
        : allWatched
          ? t("next.watchedAll")
          : null
      : null;
  const pinned = playsDetail.data ? shownCopy(playsDetail.data.copies, chosen.copy) : undefined;
  const pin = chosen.copy !== "best" || chosen.audio !== undefined || typeof chosen.subtitles === "number";
  const choice = {
    ...(pin && pinned ? { copy: pinned.id } : {}),
    ...(chosen.audio !== undefined ? { audio: chosen.audio } : {}),
    ...(chosen.subtitles !== undefined ? { subtitles: chosen.subtitles } : {}),
  };

  const markAll = async (close: () => void) => {
    close();
    const watched = !allWatched;
    try {
      const undo = await markEpisodes(client, show.id, "show", watched);
      setNote({
        text: watched ? t("mark.allWatched") : t("mark.allUnwatched"),
        undo: () => {
          void undo().then(
            () => setNote({ text: t("work:mark.undone") }),
            (error: Error) => setFlash({ tone: "problem", title: error.message }),
          );
        },
      });
    } catch (error) {
      setNote(null);
      setFlash({ tone: "problem", title: (error as Error).message });
    }
  };

  return (
    <article className="title show-page">
      <WorkBanner backdrop={show.backdrop} library={show.library} />
      <div className="film-sheet">
        <div className="sheet-side">
          {show.poster ? (
            <img
              className="sheet-poster"
              src={show.poster.address}
              alt=""
              width={show.poster.width ?? undefined}
              height={show.poster.height ?? undefined}
            />
          ) : (
            <MissingArt className="sheet-poster" icon={kindIcon("shows")} />
          )}
        </div>
        <div className="sheet-main">
          <div className="sheet-info">
            <h1>
              <bdi>{show.title}</bdi>
            </h1>
            <p className="sheet-facts">
              {facts.map((fact, i) => (
                <span key={i}>{fact}</span>
              ))}
              {show.content_rating && (
                <span className="sheet-rating" aria-label={t("work:rated", { rating: show.content_rating })}>
                  {show.content_rating}
                </span>
              )}
              {show.genres.length > 0 && <span>{show.genres.join(t("common:list.separator"))}</span>}
              {allWatched && <span className="watched-mark">{t("work:watched")}</span>}
            </p>
          </div>
          {flash && (
            <Notice tone={flash.tone} alert={flash.tone === "problem"} title={flash.title} className="page-flash" />
          )}
          <div className="sheet-actions">
            {plays ? (
              <PlayButton
                work={plays.id}
                title={t("player.title", { show: show.title, code, title })}
                resume={resume}
                available={show.available}
                choice={choice}
                code={going ? code : undefined}
                note={playNote}
              />
            ) : count.here === 0 && !caughtUp ? (
              <p className="next-note">{t("next.noneHere")}</p>
            ) : null}
            {plays && resume && (
              <FromTheStart
                work={plays.id}
                title={t("player.title", { show: show.title, code, title })}
                label={t("next.fromStartOf", { code })}
                available={show.available}
                choice={choice}
              />
            )}
            <ListButton work={work} onProblem={(title) => setFlash({ tone: "problem", title })} />
            <RatingButton work={work} onProblem={(title) => setFlash({ tone: "problem", title })} />
            <MoreMenu
              work={work}
              admin={admin}
              onDone={setFlash}
              onMarked={setNote}
              watchItem={(close) =>
                count.here > 0 ? (
                  <button type="button" onClick={() => void markAll(close)}>
                    <Icon name={allWatched ? "minus" : "check"} />
                    <span>
                      {allWatched ? t("mark.allAsUnwatched") : t("mark.allAsWatched")}
                      <small>{t("mark.allHint")}</small>
                    </span>
                  </button>
                ) : null
              }
            />
            {playsDetail.data && playsDetail.data.copies.length > 0 && (
              <PlaybackLine
                work={playsDetail.data}
                chosen={chosen}
                plays={pin && pinned ? pinned.id : "best"}
                onChoose={setChosen}
                admin={admin}
                folders={folders}
              />
            )}
            {caughtUp && <p className="next-note">{caughtUp}</p>}
            <UndoNote className="work-note" note={note} />
          </div>
          {unidentified && known !== undefined && <Unmatched work={work} waiting={waiting} />}
          {(show.summary || starring.length > 0 || creators.length > 0) && (
            <section className="sheet-story" aria-label={t("work:synopsis")}>
              {show.summary && (
                <p className="story" dir="auto">
                  {show.summary}
                </p>
              )}
              {creators.length > 0 && <Byline label={t("story.createdBy")} people={creators} show={show} />}
              {starring.length > 0 && <Byline label={t("story.starring")} people={starring} show={show} />}
            </section>
          )}
        </div>
        {/* After the title and the story, as a screen reader reads it; drawn under the poster, or last on a phone. */}
        <dl className="side-facts">
          {folder && (
            <>
              <dt>{t("side.folder")}</dt>
              <dd className="side-path">
                {/* Long paths break after their separators. */}
                {folder
                  .match(/[^\\/]*[\\/]?/g)
                  ?.filter(Boolean)
                  .map((part, i) => (
                    <span key={i}>
                      {part}
                      <wbr />
                    </span>
                  ))}
              </dd>
            </>
          )}
          {show.first_aired && (
            <>
              <dt>{t("side.firstAired")}</dt>
              <dd>{longDate(show.first_aired)}</dd>
            </>
          )}
          {unidentified
            ? count.episodes > 0 && (
                <>
                  <dt>{t("side.episodes")}</dt>
                  <dd>{t("side.episodeCount", { count: count.episodes })}</dd>
                </>
              )
            : count.here > 0 && (
                <>
                  <dt>{t("side.watched")}</dt>
                  <dd>
                    {t("side.watchedOf", {
                      watched: count.watched,
                      count: count.here,
                    })}
                  </dd>
                </>
              )}
          {count.missing > 0 && (
            <>
              <dt>{t("side.inLibrary")}</dt>
              <dd>
                {t("side.inLibraryOf", {
                  here: count.here,
                  count: count.here + count.missing,
                })}
              </dd>
            </>
          )}
        </dl>
      </div>
      {shown !== null && <Episodes show={show} season={shown} episode={episode} admin={admin} />}
      <Credits work={{ id: show.id, title: show.title, credits: show.credits }} />
      <InCollections work={show.id} libraryKind="shows" />
    </article>
  );
}

/** "Starring A, B and C", each name a link to their page. */
function Byline({ label, people, show }: { label: string; people: ShowDetail["credits"]; show: ShowDetail }) {
  const { t } = useTranslation(["work", "common"]);
  const unique = people.filter((p, i) => people.findIndex((q) => q.person === p.person) === i);
  return (
    <p className="sheet-byline">
      {label}{" "}
      {unique.map((p, i) => (
        <span key={p.person}>
          {i > 0 && (i === unique.length - 1 ? t("andLast") : t("common:list.separator"))}
          <Link
            className="byline-link"
            to={`/people/${p.person}`}
            state={{ from: { href: `/works/${show.id}`, label: show.title } }}
          >
            {p.name}
          </Link>
        </span>
      ))}
    </p>
  );
}
