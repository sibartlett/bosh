// An episode in Continue Watching (DESIGN.md#a-shows-seasons-and-episodes):
// its still with its bar, the show's name, "S5 E4 · Missiles" cut to one
// line, then the time left or "Next episode" for one not begun ("Up next"
// is the queue's word). Pressing it plays the episode.
//
// Home's rows carry each episode's show, season and number (`show`), as
// search's episodes have them; a work without its show is drawn as any other.
import { useTranslation } from "react-i18next";
import type { WorkInfo } from "../api";
import { Picture, share } from "../browse";
import { timeLeft } from "../format";
import { usePlayWhere } from "../play";
import type { components } from "../schema";
import { Icon } from "../ui";
import { episodeCode } from "./episodes";

type EpisodeShow = components["schemas"]["EpisodeShow"];

/** An episode's show and place there, where a row's work is an episode that has them. */
export function episodeOf(work: WorkInfo): EpisodeShow | null {
  return work.kind === "episode" && work.show ? work.show : null;
}

/** "S5 E4 · Missiles", or the title alone where the number isn't known. */
export function episodeLine(work: WorkInfo, show: EpisodeShow): string {
  const code = show.season != null ? episodeCode(show.season, show.number) : null;
  return code ? `${code} · ${work.title}` : work.title;
}

export function EpisodeCard({ work, show }: { work: WorkInfo; show: EpisodeShow }) {
  const { t } = useTranslation("shows");
  const place = share(work.resume);
  const line = episodeLine(work, show);
  // Plays where Play goes: the player chosen in the cast menu, else here.
  const { start, status } = usePlayWhere({
    work: work.id,
    title: t("player.short", { show: show.title, line }),
    available: work.available,
    sayWhy: true,
  });
  const detail = work.resume?.duration_ms && place !== null ? timeLeft(work.resume.position_ms, work.resume.duration_ms) : t("card.next");
  const picture = work.backdrop ?? work.poster;
  const label = place !== null ? t("card.resume", { show: show.title, line, detail }) : t("card.play", { show: show.title, line, detail });
  return (
    <>
      <button type="button" className="resume-card" aria-label={label} aria-disabled={!work.available || undefined} onClick={() => start(place !== null ? undefined : 0)}>
        <span className="resume-still">
          {picture ? <Picture src={picture.address} width={picture.width} height={picture.height} /> : <Icon name="tv" />}
          {place !== null && <progress max={1} value={place} aria-hidden="true" />}
        </span>
        <strong>
          <bdi>{show.title}</bdi>
        </strong>
        <span className="resume-episode">
          <bdi>{line}</bdi>
        </span>
        <small>{detail}</small>
      </button>
      {status}
    </>
  );
}
