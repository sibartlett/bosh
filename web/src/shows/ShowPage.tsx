// A show's page (specs/web.md#a-works-page, DESIGN.md#a-shows-seasons-and-episodes,
// mockups/web/index.html#show/show-slow-horses): the film page's hero and
// sheet, with Play naming the next episode ("Resume S5 E4") and its
// episode and time under it, the side facts counting episodes, and then
// the episodes: seasons as poster tiles or tabs (specials last), each with its summary
// and Mark season as watched, and a row for each episode. The season and
// an episode opened in its row are in the address
// (`/works/{show}/season-5/episode-4`).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { Failure, isAdmin, type WorkDetail, workQuery } from "../api";
import { showFolder, useFolders } from "../folders";
import { duration, longDate, timeLeft } from "../format";
import { NothingHere } from "../nothingHere";
import { FromTheStart, PlayButton } from "../play";
import { useSetCurrentLibrary } from "../shell";
import { Icon, Notice, PHONE, Problem, Skeleton, UndoNote, useMediaQuery, usePageTitle, type Note } from "../ui";
import { needsMatchQuery, useWaiting } from "../waiting";
import { InCollections } from "../collections/WorkItems";
import {
  ActionRow,
  BrokenPath,
  MoreMenu,
  PlaybackLine,
  shownCopy,
  RowBreak,
  Sheet,
  Unmatched,
  useMe,
  WorkHero,
  type Chosen,
  type Flash,
} from "../work";
import { bylines, CastRow, Details, FactsLine, facts, MoreLikeThis, pictureAndSound, sharedFacts } from "../aboutWork";
import { airs, episodeCode, lastOf, numberFrom, rowTitle, seasonName, SPECIALS, type ShowDetail } from "./episodes";
import { Episodes } from "./Seasons";
import { comingIn, comingSeason, goingOn, markEpisodes, openingSeason, seasonQuery, showQuery } from "./progress";
import { ListButton, RatingButton } from "../myList/actions";
import { ShowRequest } from "../requests/WorkRequest";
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
  const { t } = useTranslation(["shows", "work", "common", "shell"]);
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
  const wide = !useMediaQuery(PHONE);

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
  const seasons =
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
    ) : null;
  const allWatched = count.here > 0 && count.watched >= count.here;

  // Play: the next episode, else the first from the start.
  const code = plays ? episodeCode(plays.season, plays.number ?? null) : undefined;
  const resume = plays?.why === "resume" ? (plays.resume ?? null) : null;
  const title = plays?.title ?? "";
  const playNote = going ? (
    <>
      <bdi>{t("next.titleOnly", { title })}</bdi>
      {resume?.duration_ms
        ? timeLeft(resume.position_ms, resume.duration_ms)
        : plays?.duration_ms
          ? duration(plays.duration_ms)
          : null}
    </>
  ) : undefined;
  const caughtUp =
    !going && (plays?.why === "caught_up" || !plays)
      ? coming
        ? t("next.caughtUp", {
            code: episodeCode(coming.season, coming.episode.number, lastOf(coming.episode)),
            title: rowTitle(coming.episode),
            when: coming.episode.date ? airs(coming.episode.date, undefined, true) : t("next.soon"),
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

  const actions = (
    <>
      {flash && (
        <Notice tone={flash.tone} alert={flash.tone === "problem"} title={flash.title} className="page-flash" />
      )}
      <ActionRow hero={wide}>
        {plays ? (
          <PlayButton
            work={plays.id}
            title={t("player.title", { show: show.title, code, title })}
            resume={resume}
            available={show.available}
            choice={choice}
            code={going ? code : undefined}
            note={playNote}
            forgets={{ work: show.id, title: show.title }}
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
        <RowBreak />
        <ShowRequest show={show} />
        <ListButton
          work={work}
          onProblem={(title) => setFlash({ tone: "problem", title })}
          onFollow={() => (text) => setNote((now) => (now === note ? { text } : now))}
        />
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
      </ActionRow>
    </>
  );
  // A page kept from an older server has no summary.
  const sound = show.formats ? pictureAndSound(show.formats) : null;
  const status = show.status && ["continuing", "ended", "canceled"].includes(show.status) ? show.status : null;
  return (
    <article className="title show-page">
      <WorkHero
        work={show}
        wide={wide}
        facts={
          <>
            <FactsLine
              year={years(show)}
              length={seasons}
              note={admin && waiting ? t("work:namedFromFolder") : null}
              rating={show.content_rating}
              genres={show.genres}
              watched={allWatched}
            />
            {work.following && (
              <span className="inline-flex items-center gap-1 text-sm font-semibold text-spring">
                <Icon name="bell" className="size-4" />
                {t("shell:nt.following")}
              </span>
            )}
          </>
        }
        actions={actions}
      />
      <Sheet
        notice={unidentified && known !== undefined && <Unmatched work={work} waiting={waiting} />}
        story={wide ? null : show.summary}
      />
      <Details
        work={work}
        tagline={show.tagline}
        bylines={bylines(show, "show")}
        facts={[
          ...facts(
            !!folder && { term: t("side.folder"), value: <BrokenPath className="side-path" path={folder} /> },
            !!show.first_aired && { term: t("side.firstAired"), value: longDate(show.first_aired) },
            !!status && { term: t("side.status"), value: t(`side.statuses.${status as "continuing"}`) },
          ),
          ...sharedFacts(show, "show"),
          ...facts(
            !!sound && { term: t("work:about.pictureAndSound"), value: sound, wide: true },
            unidentified
              ? count.episodes > 0 && {
                  term: t("side.episodes"),
                  value: t("side.episodeCount", { count: count.episodes }),
                }
              : count.here > 0 && {
                  term: t("side.watched"),
                  value: t("side.watchedOf", { watched: count.watched, count: count.here }),
                },
            count.missing > 0 && {
              term: t("side.inLibrary"),
              value: t("side.inLibraryOf", { here: count.here, count: count.here + count.missing }),
            },
          ),
        ]}
      />
      {shown !== null && <Episodes show={show} season={shown} episode={episode} admin={admin} />}
      <CastRow work={show} kind="show" />
      <MoreLikeThis work={show} />
      <InCollections work={show.id} libraryKind="shows" />
    </article>
  );
}
