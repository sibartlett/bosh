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
import { Failure, workQuery, type WorkDetail } from "../api";
import { Picture } from "../browse";
import { duration, timeLeft } from "../format";
import { NothingHere } from "../nothingHere";
import { FromTheStart, PlayButton } from "../play";
import { isAdmin, useSetCurrentLibrary } from "../shell";
import { Icon, kindIcon, Notice, Problem, Skeleton } from "../ui";
import { useWaiting } from "../waiting";
import { BackLink, Credits, longDate, MoreMenu, PlaybackLine, shownCopy, Unmatched, useMe, type Chosen, type Flash, type Note } from "../work";
import { arrives, episodeCode, lastOf, numberFrom, rowTitle, runtimeOf, SPECIALS, type ShowDetail } from "./episodes";
import { Episodes } from "./Seasons";
import { comingIn, comingSeason, markEpisodes, nextIn, nextSeason, openingSeason, playable, seasonQuery, showEpisodes, showQuery, type Place } from "./progress";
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
  return <Loaded work={work} show={show.data} season={numberFrom(season, "season")} episode={numberFrom(episode, "episode")} />;
}

/** The episodes of the show's own seasons, counted: watched, here and aired, and aired but missing. */
function counts(show: ShowDetail) {
  const own = show.seasons.filter((s) => s.number !== SPECIALS);
  const sum = (key: "watched_here" | "copied" | "missing" | "episodes") => own.reduce((n, s) => n + s[key], 0);
  return {
    seasons: own.length,
    watched: sum("watched_here"),
    here: sum("copied"),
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

function Loaded({ work, show, season, episode }: { work: WorkDetail; show: ShowDetail; season: number | null; episode: number | null }) {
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

  // Next up, and what's coming once the profile is caught up.
  const nextNumber = nextSeason(show);
  const comingNumber = comingSeason(show);
  const firstNumber = show.seasons.find((s) => s.number !== SPECIALS && s.copied > 0)?.number ?? null;
  const nextQuery = useQuery({
    ...seasonQuery(show.id, nextNumber ?? 0),
    enabled: nextNumber !== null,
  });
  const next: Place | null = nextQuery.data ? nextIn(nextQuery.data) : null;
  const comingQuery = useQuery({
    ...seasonQuery(show.id, comingNumber ?? 0),
    enabled: nextNumber === null && comingNumber !== null,
  });
  const coming = comingQuery.data ? comingIn(comingQuery.data) : null;
  const firstQuery = useQuery({
    ...seasonQuery(show.id, firstNumber ?? 0),
    enabled: nextNumber === null && firstNumber !== null,
  });
  const first = firstQuery.data?.episodes.find(playable);
  const plays: Place | null = next ?? (first && firstQuery.data ? { season: firstQuery.data.number, episode: first } : null);
  const playsDetail = useQuery({
    ...workQuery(plays?.episode.id ?? ""),
    enabled: !!plays,
  });
  // Play's episode couldn't be had: said, with Try again, in Play's place.
  const playsError = nextNumber !== null ? nextQuery.error : firstNumber !== null ? firstQuery.error : null;
  // A copy or track chosen was for that episode's file: another episode starts afresh.
  const [choiceFor, setChoiceFor] = useState(plays?.episode.id);
  if (choiceFor !== plays?.episode.id) {
    setChoiceFor(plays?.episode.id);
    setChosen({ copy: "best" });
  }

  const shown = season !== null && show.seasons.some((s) => s.number === season) ? season : openingSeason(show);
  const facts = [
    years(show),
    count.seasons > 0 ? t("facts.seasons", { count: count.seasons }) : null,
    show.original_title && show.original_title !== show.title ? show.original_title : null,
    admin && waiting ? t("work:namedFromFolder") : null,
  ].filter((fact) => fact != null);
  const allWatched = count.here > 0 && count.watched >= count.here;
  const starring = show.credits.filter((c) => c.role === "cast").slice(0, 3);
  const creators = show.credits.filter((c) => c.role === "creator");

  // Play: the next episode, else the first from the start.
  const code = plays ? episodeCode(plays.season, plays.episode.number, lastOf(plays.episode)) : undefined;
  const resume = next?.episode.resume && !next.episode.watched ? next.episode.resume : null;
  const length = plays ? runtimeOf(plays.episode) : null;
  const playNote = next
    ? resume?.duration_ms
      ? t("next.going", {
          title: rowTitle(next.episode),
          left: timeLeft(resume.position_ms, resume.duration_ms),
        })
      : length
        ? t("next.notBegun", {
            title: rowTitle(next.episode),
            length: duration(length),
          })
        : t("next.titleOnly", { title: rowTitle(next.episode) })
    : undefined;
  const caughtUp =
    nextNumber === null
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
      const episodes = await showEpisodes(client, show);
      const undo = await markEpisodes(client, show.id, episodes, watched);
      setNote({
        message: watched ? t("mark.allWatched") : t("mark.allUnwatched"),
        undo: () => {
          void undo().then(
            () => setNote({ message: t("work:mark.undone") }),
            (error: Error) => setFlash({ tone: "problem", title: error.message }),
          );
        },
      });
    } catch (error) {
      setNote(null);
      setFlash({ tone: "problem", title: (error as Error).message });
      // Those marked before it failed can be put back.
      const undo = (error as { undo?: () => Promise<void> }).undo;
      if (undo)
        setNote({
          message: watched ? t("mark.someWatched") : t("mark.someUnwatched"),
          undo: () =>
            void undo().then(
              () => setNote({ message: t("work:mark.undone") }),
              (again: Error) => setFlash({ tone: "problem", title: again.message }),
            ),
        });
    }
  };

  return (
    <article className="title show-page">
      {show.backdrop ? (
        <div className="film-banner">
          <Picture src={show.backdrop.address} width={show.backdrop.width} height={show.backdrop.height} eager />
          {show.library && <BackLink library={show.library} />}
        </div>
      ) : (
        <>
          {show.library && <BackLink library={show.library} plain />}
          <div className="film-banner plain" />
        </>
      )}
      <div className="film-sheet">
        <div className="sheet-side">
          {show.poster ? (
            <img className="sheet-poster" src={show.poster.address} alt="" width={show.poster.width ?? undefined} height={show.poster.height ?? undefined} />
          ) : (
            <span className="sheet-poster placeholder">
              <Icon name={kindIcon("shows")} />
              <span className="placeholder-title">
                <bdi>{show.title}</bdi>
              </span>
            </span>
          )}
          <dl>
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
          {flash && <Notice tone={flash.tone} alert={flash.tone === "problem"} title={flash.title} className="page-flash" />}
          <div className="sheet-actions">
            {plays ? (
              <PlayButton
                work={plays.episode.id}
                title={t("player.title", {
                  show: show.title,
                  code,
                  title: rowTitle(plays.episode),
                })}
                resume={resume}
                available={plays.episode.available}
                choice={choice}
                code={next ? code : undefined}
                note={playNote}
              />
            ) : count.here === 0 && !caughtUp ? (
              <p className="next-note">{t("next.noneHere")}</p>
            ) : playsError ? (
              <Problem error={playsError} retry={() => void (nextNumber !== null ? nextQuery.refetch() : firstQuery.refetch())} />
            ) : null}
            {plays && resume && (
              <FromTheStart
                work={plays.episode.id}
                title={t("player.title", {
                  show: show.title,
                  code,
                  title: rowTitle(plays.episode),
                })}
                label={t("next.fromStartOf", { code })}
                available={plays.episode.available}
                choice={choice}
              />
            )}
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
              <PlaybackLine work={playsDetail.data} chosen={chosen} plays={pin && pinned ? pinned.id : "best"} onChoose={setChosen} admin={admin} folders={[]} />
            )}
            {caughtUp && <p className="next-note">{caughtUp}</p>}
            <p className="work-note" role="status">
              {note && (
                <>
                  {note.message}
                  {note.undo && (
                    <button type="button" className="link-button" onClick={note.undo}>
                      {t("work:undo")}
                    </button>
                  )}
                </>
              )}
            </p>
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
      </div>
      {shown !== null && <Episodes show={show} season={shown} episode={episode} admin={admin} />}
      <Credits work={{ id: show.id, title: show.title, credits: show.credits }} />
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
          <Link className="byline-link" to={`/people/${p.person}`} state={{ from: { href: `/works/${show.id}`, label: show.title } }}>
            {p.name}
          </Link>
        </span>
      ))}
    </p>
  );
}
