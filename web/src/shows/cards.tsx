// An episode in Continue Watching (DESIGN.md#a-shows-seasons-and-episodes):
// its still with its bar, the show's name, "S5 E4 · Missiles" cut to one
// line, then the time left or "Next episode" for one not begun ("Up next"
// is the queue's word). Pressing it plays the episode.
//
// Home's rows carry each episode's show, season and number (`episode`),
// with the show's poster and backdrop; a work without them is drawn as any
// other. Coming soon's episodes are drawn in the same shape, with when each
// airs in place of the time left and no play mark: one opens its season.
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { WorkInfo } from "../api";
import { Picture, share } from "../browse";
import { timeLeft } from "../format";
import { usePlayWhere } from "../play";
import { resumeWidths } from "../pictures";
import type { components } from "../schema";
import { Icon, Unseen } from "../ui";
import { airs, episodeCode, episodePath } from "./episodes";

type Episode = components["schemas"]["EpisodeCard"];
type Coming = components["schemas"]["ComingEpisodeCard"];

/** An episode's show and place there, where a row's work is an episode that has them. */
export function episodeOf(work: Pick<WorkInfo, "kind" | "episode">): Episode | null {
  return work.kind === "episode" && work.episode ? work.episode : null;
}

/** "S5 E4 · Missiles" ("S1 E1–2" for two in one file), or the title alone where the number isn't known. */
export function episodeLine(work: WorkInfo, show: Episode): string {
  const code = show.season != null ? episodeCode(show.season, show.number ?? null, show.last_number ?? null) : null;
  return code ? `${code} · ${work.title}` : work.title;
}

/** "Harbor Lights · S1 E3", or the show alone where the season isn't known. */
export function placeLine(show: Episode): string {
  const code = show.season != null ? episodeCode(show.season, show.number, show.last_number) : null;
  return code ? `${show.show_title} · ${code}` : show.show_title;
}

// Saved position determines playback. Only the bar and time left need a duration.
function playback(resume: WorkInfo["resume"]) {
  if (!resume || resume.position_ms <= 0) return { resumes: false, place: null, left: null };
  const duration = resume.duration_ms;
  if (!duration || duration <= 0) return { resumes: true, place: null, left: null };
  return { resumes: true, place: share(resume), left: timeLeft(resume.position_ms, duration) };
}

export function EpisodeCard({ work, show }: { work: WorkInfo; show: Episode }) {
  const { t } = useTranslation(["shows", "player"]);
  const { resumes, place, left } = playback(show.next ? null : work.resume);
  const line = episodeLine(work, show);
  // Plays where Play goes: the player chosen in the cast menu, else here.
  const { start, status } = usePlayWhere({
    work: work.id,
    title: t("player.short", { show: show.show_title, line }),
    show: show.show,
    available: work.available,
    sayWhy: true,
  });
  const detail = left ?? (resumes ? t("player:play.resume") : t("card.next"));
  const picture = show.still ?? work.backdrop ?? work.poster;
  return (
    <>
      <button
        type="button"
        className="resume-card"
        data-page-start=""
        data-resume-show={show.show}
        aria-disabled={!work.available || undefined}
        onClick={() => start(resumes ? undefined : 0)}
      >
        <Unseen first>{resumes ? left && t("player:play.resume") : t("player:play.play")}</Unseen>
        <ResumeArt picture={picture} place={place} kind="tv" />
        <strong>
          <bdi>{show.show_title}</bdi>
        </strong>{" "}
        <span className="resume-episode">
          <bdi>{line}</bdi>
        </span>{" "}
        <small className="resume-time">{detail}</small>
      </button>
      {status}
    </>
  );
}

/**
 * An episode on Coming soon: its still, else its show's backdrop (the poster
 * only where there's none), the show, the code and title, and when it airs, "Airs Friday". It opens its
 * season at the episode; nothing plays until it's here.
 */
export function ComingCard({ episode }: { episode: Coming }) {
  const show = episode.show;
  const code = episode.season != null ? episodeCode(episode.season, episode.number) : null;
  const line = code ? `${code} · ${episode.title}` : episode.title;
  const when = airs(episode.airs);
  const to = episode.season != null ? episodePath(show.id, episode.season, episode.number) : `/works/${show.id}`;
  return (
    <Link className="resume-card" to={to}>
      <ResumeArt picture={episode.still ?? show.backdrop ?? show.poster} place={null} kind="tv" />
      <strong>
        <bdi>{show.title}</bdi>
      </strong>{" "}
      <span className="resume-episode">
        <bdi>{line}</bdi>
      </span>{" "}
      <small className="resume-time">{when}</small>
    </Link>
  );
}

/** A film in Continue Watching, on its backdrop. Pressing it plays the film from where it was left. */
export function MovieResumeCard({ work, arriving = false }: { work: WorkInfo; arriving?: boolean }) {
  const { t } = useTranslation(["browse", "player"]);
  const { resumes, place, left } = playback(work.resume);
  const unavailable = work.available ? null : t("poster.unavailable");
  const { start, status } = usePlayWhere({
    work: work.id,
    title: work.title,
    show: null,
    available: work.available,
    sayWhy: true,
  });
  return (
    <>
      <button
        type="button"
        className={arriving ? "resume-card arriving" : "resume-card"}
        data-page-start=""
        aria-disabled={!work.available || undefined}
        onClick={() => start(resumes ? undefined : 0)}
      >
        <Unseen first>{left && t("player:play.resume")}</Unseen>
        <ResumeArt picture={work.backdrop} place={place} kind="movie" />
        {unavailable && (
          <span className="badges" aria-hidden="true">
            <span className="badge state">{unavailable}</span>
          </span>
        )}
        <strong>
          <bdi>{work.title}</bdi>
        </strong>{" "}
        <span className="resume-episode">{work.year}</span>{" "}
        <small className="resume-time">{left ?? (resumes ? t("player:play.resume") : t("player:play.play"))}</small>
        <Unseen>{unavailable}</Unseen>
      </button>
      {status}
    </>
  );
}

function ResumeArt({
  picture,
  place,
  kind,
}: {
  picture: WorkInfo["backdrop"];
  place: number | null;
  kind: "tv" | "movie";
}) {
  return (
    <span className="resume-still">
      {picture ? (
        <Picture
          src={picture.address}
          width={picture.width}
          height={picture.height}
          widths={resumeWidths}
          sizes="auto, (max-width: 680px) 78vw, 320px"
        />
      ) : (
        <Icon name={kind} />
      )}
      {place !== null && <progress max={1} value={place} aria-hidden="true" />}
    </span>
  );
}
