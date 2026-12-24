// A show's episodes (DESIGN.md#episode-row, #a-shows-seasons-and-episodes):
// its seasons as tabs in the show's order, specials last, kept in the
// address; the season's summary with Mark season as watched and Undo;
// and a row for each episode. A row's still plays it, its round button
// marks it, and its title opens the row in place: the whole summary and,
// for administrators, its file. An episode's address
// (`/works/{show}/season-5/episode-4`) opens the season with that row open,
// in view and focused. Rows still to air say when they arrive; aired ones
// with no file are listed in their place, dashed, "Not in the library";
// two episodes in one file are one row, "1–2 A / B".
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Fragment, useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router";
import { workQuery } from "../api";
import { Picture, PlayMark, share } from "../browse";
import { timeLeft } from "../format";
import { forward } from "../navigation/direction";
import { EpisodeDownload, SeasonDownload, useEpisodeDownloadWords } from "../downloads/Control";
import { usePlayWhere } from "../play";
import { cx, Icon, Problem, Spinner, UndoNote, type Note } from "../ui";
import { SeasonRequest, useSeasonBox, useSeasonMarks } from "../requests/WorkRequest";
import {
  airDate,
  airs,
  episodeCode,
  episodePath,
  lastOf,
  rowLength,
  rowNumber,
  rowTitle,
  runtimeOf,
  seasonName,
  SPECIALS,
  type EpisodeInfo,
  type SeasonDetail,
  type ShowDetail,
} from "./episodes";
import { markable, markEpisode, markEpisodes, playable, seasonQuery } from "./progress";
import { EpisodeQueueMenu } from "./queueSlot";

export function Episodes({
  show,
  season,
  episode,
  admin,
}: {
  show: ShowDetail;
  season: number;
  episode: number | null;
  admin: boolean;
}) {
  const { t } = useTranslation("shows");
  const marked = useSeasonMarks(show);
  const navigate = useNavigate();
  const { state } = useLocation();
  const heading = useId();
  const ids = useId();
  const tabs = useRef<HTMLDivElement>(null);
  const seasons = show.seasons;
  const choose = (number: number, focus = false) => {
    navigate(episodePath(show.id, number), { replace: true, state });
    if (focus) requestAnimationFrame(() => document.getElementById(`${ids}-tab-${number}`)?.focus());
  };
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const at = seasons.findIndex((s) => s.number === season);
    const keys: Record<string, number> = {
      ArrowRight: at + (forward(event.currentTarget, "ArrowRight") ? 1 : -1),
      ArrowLeft: at + (forward(event.currentTarget, "ArrowLeft") ? 1 : -1),
      Home: 0,
      End: seasons.length - 1,
    };
    const to = keys[event.key];
    if (to === undefined) return;
    event.preventDefault();
    const next = seasons[(to + seasons.length) % seasons.length];
    if (next) choose(next.number, true);
  };
  // The chosen tab in view, in a row of tabs that scrolls on a phone.
  useEffect(() => {
    const row = tabs.current;
    const tab = row?.querySelector<HTMLElement>("[aria-selected=true]");
    if (!row || !tab || typeof tab.scrollIntoView !== "function") return;
    const a = tab.getBoundingClientRect();
    const b = row.getBoundingClientRect();
    row.scrollLeft = Math.max(0, row.scrollLeft + a.left - b.left - (row.clientWidth - a.width) / 2);
  }, [season]);
  if (seasons.length === 0) return null;
  // People know a season by its poster: tiles when every season has one.
  const tiles = seasons.every((s) => s.poster);
  return (
    <section className="episodes" aria-labelledby={heading}>
      <div className="episodes-head">
        <h2 id={heading} tabIndex={-1}>
          {t("episodes.title")}
        </h2>
      </div>
      {seasons.length > 1 ? (
        <div
          className={tiles ? "season-tabs has-posters" : "season-tabs"}
          role="tablist"
          aria-label={t("episodes.seasons")}
          ref={tabs}
          onKeyDown={move}
        >
          {seasons.map((s) => {
            const mark = marked.get(s.number);
            return (
              <button
                key={s.number}
                type="button"
                className={cx(mark?.absent && !mark.asked && "rq-tab-absent")}
                role="tab"
                id={`${ids}-tab-${s.number}`}
                aria-selected={s.number === season}
                aria-controls={`${ids}-panel`}
                tabIndex={s.number === season ? 0 : -1}
                onClick={() => choose(s.number)}
              >
                {tiles && s.poster && (
                  <Picture
                    src={s.poster.address}
                    width={s.poster.width}
                    height={s.poster.height}
                    sizes="(max-width: 680px) 88px, 116px"
                  />
                )}
                {seasonName(s.number)}
                {mark && <span className={cx("rq-tab-mark", mark.asked && "is-asked")}>{mark.text}</span>}
              </button>
            );
          })}
        </div>
      ) : (
        <p className="season-single">{seasonName(season)}</p>
      )}
      <div
        id={`${ids}-panel`}
        {...(seasons.length > 1 ? { role: "tabpanel", "aria-labelledby": `${ids}-tab-${season}` } : {})}
      >
        <Season key={season} show={show} number={season} episode={episode} admin={admin} />
      </div>
    </section>
  );
}

/** A season's years: "2024", "2024–2025". */
function seasonYears(season: SeasonDetail): string | null {
  const all = [...new Set(season.episodes.map((e) => e.date?.slice(0, 4)).filter((y): y is string => !!y))].sort();
  if (all.length === 0) return null;
  return all.length > 1 ? `${all[0]}–${all.at(-1)}` : (all[0] ?? null);
}

function Season({
  show,
  number,
  episode,
  admin,
}: {
  show: ShowDetail;
  number: number;
  episode: number | null;
  admin: boolean;
}) {
  const { t } = useTranslation("shows");
  const client = useQueryClient();
  const navigate = useNavigate();
  const { state } = useLocation();
  const season = useQuery(seasonQuery(show.id, number));
  const [said, setSaid] = useState<Note | null>(null);
  const [busy, setBusy] = useState(false);
  const markButton = useRef<HTMLButtonElement>(null);
  // The row an address opens is in view and focused, once drawn: the
  // page's own, or one followed later (a link, back), even to the address
  // already shown (a new visit has a new key). One opened by its title
  // stays where it is.
  const toggled = useRef(false);
  const visit = useLocation().key;
  const loaded = !!season.data;
  // Said in the season's box below, when it's there.
  const box = useSeasonBox(show, number);
  // The box says how many episodes aren't here, so the bar doesn't again.
  const boxSaysMissing = box.shown && !box.asked;
  useEffect(() => {
    if (toggled.current) {
      toggled.current = false;
      return;
    }
    if (episode === null || !season.data) return;
    const first = season.data.episodes.find((e) => covers(e, episode));
    if (first?.number == null) return;
    const row = document.getElementById(rowId(show.id, number, first.number));
    if (!row) return;
    requestAnimationFrame(() => {
      row.scrollIntoView?.({ block: "center" });
      row.querySelector<HTMLElement>(".ep-open")?.focus({ preventScroll: true });
    });
    // Drawn again with new data (`loaded` stays true), the page stays where it is.
  }, [episode, loaded, show.id, number, visit]);
  if (season.error && !season.data) return <Problem error={season.error} retry={() => void season.refetch()} />;
  if (!season.data) return <Spinner />;
  const episodes = season.data.episodes;
  // A row for the first of two in one file; the second is in its `also`.
  const seconds = new Set(episodes.flatMap((e) => (e.also ?? []).map((a) => a.id)));
  const rows = episodes.filter((e) => !seconds.has(e.id));
  const toAir = episodes.filter((e) => e.state === "to_air").length;
  const missing = episodes.filter((e) => e.state === "missing").length;
  const specials = number === SPECIALS;
  const summary = [
    specials ? t("season.specials", { count: episodes.length }) : t("season.episodes", { count: episodes.length }),
    seasonYears(season.data),
    toAir > 0 ? t("season.toAir", { count: toAir }) : null,
    missing > 0 && !boxSaysMissing ? t("season.missing", { count: missing }) : null,
  ].filter(Boolean);
  const marks = markable(season.data);
  const all = marks.length > 0 && marks.every((e) => e.watched);
  const markSeason = async () => {
    setBusy(true);
    const watched = !all;
    try {
      const undo = await markEpisodes(client, show.id, { season: number }, watched);
      const name = specials ? t("season.specialsName") : seasonName(number);
      setSaid({
        text: watched ? t("season.marked", { name }) : t("season.unmarked", { name }),
        undo: () => {
          void undo().then(
            () => {
              setSaid({ text: t("season.undone") });
              markButton.current?.focus();
            },
            (error: Error) => setSaid({ text: error.message }),
          );
        },
      });
    } catch (error) {
      setSaid({ text: (error as Error).message });
    } finally {
      setBusy(false);
    }
  };
  const toggle = (row: EpisodeInfo) => {
    // The address follows the row opened: shared, it opens the page there.
    const open = row.number !== null && !(episode !== null && covers(row, episode));
    const to = open ? row.number : null;
    // Only a change of address runs the effect that reads this.
    if (to === episode) return;
    toggled.current = true;
    navigate(episodePath(show.id, number, to), { state, replace: true });
  };
  return (
    <>
      <div className="season-bar">
        <p className="season-summary">{summary.join(" · ")}</p>
        {marks.length > 0 && (
          <button
            ref={markButton}
            type="button"
            className="sheet-secondary"
            disabled={busy}
            onClick={() => void markSeason()}
          >
            <Icon name={all ? "minus" : "check"} />
            {all
              ? specials
                ? t("season.markSpecialsUnwatched")
                : t("season.markUnwatched", { number })
              : specials
                ? t("season.markSpecialsWatched")
                : t("season.markWatched", { number })}
          </button>
        )}
        <SeasonDownload show={show.title} showId={show.id} season={number} episodes={rows} />
        <UndoNote className="work-note" note={said} />
      </div>
      <SeasonRequest show={show} box={box} />
      <ol className="episode-list">
        {rows.map((row) => (
          <EpisodeRow
            key={row.id}
            show={show}
            season={number}
            episode={row}
            open={episode !== null && covers(row, episode)}
            onToggle={() => toggle(row)}
            onSaid={setSaid}
            admin={admin}
          />
        ))}
      </ol>
    </>
  );
}

/** Whether a row is episode `number`'s: its own, or the second in its file. */
function covers(row: EpisodeInfo, number: number): boolean {
  return row.number === number || (row.also ?? []).some((e) => e.number === number);
}

/** A row's element id, for the address that opens it. */
function rowId(show: string, season: number, episode: number): string {
  return `ep-${show}-${season}-${episode}`;
}

/** How a row is drawn: watched, part way, still to air, missing, or not yet watched. */
function stateOf(episode: EpisodeInfo): "watched" | "playing" | "upcoming" | "missing" | "unwatched" {
  if (episode.state === "to_air") return "upcoming";
  if (episode.watched) return "watched";
  if (episode.state === "missing") return "missing";
  if (episode.resume && episode.resume.position_ms > 0) return "playing";
  return "unwatched";
}

function EpisodeRow(props: {
  show: ShowDetail;
  season: number;
  episode: EpisodeInfo;
  open: boolean;
  onToggle: () => void;
  onSaid: (said: Note) => void;
  admin: boolean;
}) {
  const { show, season, episode, open, admin } = props;
  const { t } = useTranslation("shows");
  const client = useQueryClient();
  const more = useId();
  const [announced, setAnnounced] = useState("");
  const [marking, setMarking] = useState(false);
  const kind = stateOf(episode);
  const missing = episode.state === "missing";
  const last = lastOf(episode);
  const code = episodeCode(season, episode.number, last);
  const title = rowTitle(episode);
  const resume = kind === "playing" ? episode.resume : null;
  const downloadWords = useEpisodeDownloadWords(episode.id);
  const place = share(resume);
  const left = resume?.duration_ms ? timeLeft(resume.position_ms, resume.duration_ms) : null;
  const length = runtimeOf(episode);
  const meta = [
    kind === "upcoming" || missing || !length ? null : rowLength(length),
    episode.date ? airDate(episode.date) : null,
    last != null ? t("row.twoInOne") : null,
    missing ? t("row.notInLibrary") : null,
    kind === "watched"
      ? t("row.watched")
      : kind === "playing"
        ? left
        : kind === "upcoming" && episode.date
          ? airs(episode.date)
          : null,
  ].filter(Boolean);
  // The file's path, for administrators, once the row is open.
  const detail = useQuery({
    ...workQuery(episode.id),
    enabled: open && admin && playable(episode),
  });
  const paths = [...new Set((detail.data?.copies ?? []).flatMap((c) => (c.files ?? []).map((f) => f.path)))];
  const mark = async () => {
    setMarking(true);
    const watched = !episode.watched;
    try {
      await markEpisode(client, show.id, episode, watched);
      setAnnounced(watched ? t("row.markedWatched", { code, title }) : t("row.markedUnwatched", { code, title }));
    } catch (error) {
      setAnnounced((error as Error).message);
    } finally {
      setMarking(false);
    }
  };
  const playTitle = t("player.title", { show: show.title, code, title });
  // Plays where Play goes: the player chosen in the cast menu, else here.
  const { start, status } = usePlayWhere({
    work: episode.id,
    title: playTitle,
    available: episode.available,
    sayWhy: true,
  });
  const art = (
    <>
      {episode.still ? (
        <Picture
          src={episode.still.address}
          width={episode.still.width}
          height={episode.still.height}
          sizes="auto, (max-width: 680px) 40vw, 220px"
        />
      ) : (
        // No still yet (to come, or a show waiting for its details): its number on the well.
        <span className="still-number" aria-hidden="true">
          {episode.number ?? ""}
        </span>
      )}
      {place !== null && <progress max={1} value={place} aria-hidden="true" />}
    </>
  );
  const media =
    kind === "upcoming" ? (
      <span className={episode.still ? "episode-still" : "episode-still no-still"}>{art}</span>
    ) : missing ? (
      <span className="episode-still is-blank" aria-hidden="true">
        <span>{episode.number ?? ""}</span>
      </span>
    ) : (
      <button
        type="button"
        className={episode.still ? "episode-still" : "episode-still no-still"}
        aria-label={
          left
            ? t("row.resume", { code, title, left })
            : t(resume ? "row.resumeWithoutTime" : "row.play", { code, title })
        }
        aria-disabled={!episode.available || undefined}
        onClick={() => start(resume ? undefined : 0)}
      >
        {art}
        <PlayMark round />
      </button>
    );
  const looks = ["episode", `is-${kind}`, missing && kind !== "missing" ? "is-missing" : null, open ? "is-open" : null]
    .filter(Boolean)
    .join(" ");
  return (
    <li className={looks} id={episode.number != null ? rowId(show.id, season, episode.number) : undefined}>
      <div className="ep-media">
        {media}
        {kind !== "upcoming" && (
          <button
            type="button"
            className="ep-seen"
            aria-pressed={episode.watched}
            aria-label={t("row.watchedToggle", { code, title })}
            disabled={marking}
            onClick={() => void mark()}
          >
            <Icon name="check" />
          </button>
        )}
        <span className="sr-only" role="status">
          {announced}
        </span>
      </div>
      <div className="episode-text">
        <div className="episode-heading">
          {kind !== "upcoming" && !missing && episode.available && (
            <EpisodeQueueMenu
              episode={episode.id}
              label={t("row.label", { code, title })}
              title={title}
              onSaid={props.onSaid}
            />
          )}
          <EpisodeDownload show={show.title} season={season} episode={episode} code={code} />
          <h3>
            <button
              type="button"
              className="ep-open"
              aria-expanded={open}
              aria-controls={more}
              onClick={props.onToggle}
            >
              <span className="episode-number">{rowNumber(episode)}</span>{" "}
              <bdi>
                {episode.also?.length ? episode.title : head(episode.title)}
                {(episode.also ?? []).map((e, i, all) => (
                  <Fragment key={e.id}>
                    {" "}
                    <span className="ep-and">/</span> {i === all.length - 1 ? head(e.title) : e.title}
                  </Fragment>
                ))}
                {/* The title's last word and the chevron never part. */}
                <span className="ep-last">
                  {tail(episode.also?.length ? episode.also[episode.also.length - 1]!.title : episode.title)}
                  <Icon name="down" />
                </span>
              </bdi>
            </button>
          </h3>
          <p className="episode-meta">
            {meta.join(" · ")}
            {downloadWords && (
              <>
                {meta.length > 0 && " · "}
                <span className={`ep-dl-state is-${downloadWords.shown}`}>{downloadWords.text}</span>
              </>
            )}
          </p>
        </div>
        {status}
        <div className="episode-summary" id={more}>
          {episode.summary && <p dir="auto">{episode.summary}</p>}
          {open && admin && paths.length > 0 && (
            <p className="episode-file">
              <span className="sr-only">{t("row.file")} </span>
              {paths.map((path) => (
                <span key={path} className="media-meta">
                  {/* Long paths break after their slashes. */}
                  {path.split("/").map((part, i, all) => (
                    <span key={i}>
                      {part}
                      {i < all.length - 1 && (
                        <>
                          /<wbr />
                        </>
                      )}
                    </span>
                  ))}
                </span>
              ))}
            </p>
          )}
        </div>
      </div>
    </li>
  );
}

/** A title but its last word, with the space before it. */
function head(title: string): string {
  const at = title.trimEnd().lastIndexOf(" ");
  return at < 0 ? "" : title.slice(0, at + 1);
}

/** A title's last word. */
function tail(title: string): string {
  const trimmed = title.trimEnd();
  return trimmed.slice(trimmed.lastIndexOf(" ") + 1);
}
