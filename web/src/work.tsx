// A work's page (specs/web.md#a-works-page, DESIGN.md#hero-and-banner):
// the backdrop with the way back to its library, the poster beside the
// sheet (its title, facts, Play or Resume with the place, the playback
// line and the story). The playback line says what will play here and
// opens How it plays: the copy, the audio and the subtitles, chosen before
// playing. Cast, ratings, My List, marks, seasons and administrators' tools
// come with their parts of the server.
import { useQuery } from "@tanstack/react-query";
import { useId, useRef, useState } from "react";
import { Link, useParams } from "react-router";
import { api, call, Failure, type CopyInfo, type WorkDetail } from "./api";
import { audioLabel, duration, isHdr, resolution } from "./format";
import { PlayButton } from "./play";
import { useSetCurrentLibrary } from "./shell";
import { subtitleLabel } from "./subtitles";
import { Picture } from "./browse";
import { EmptyState, Icon, kindIcon, Menu, Problem, Skeleton, Stale } from "./ui";

export function WorkPage() {
  const { id = "" } = useParams();
  return <Work key={id} id={id} />;
}

function Work({ id }: { id: string }) {
  const work = useQuery({
    queryKey: ["work", id],
    queryFn: () => call(api.GET("/api/v1/works/{id}", { params: { path: { id } } })),
  });
  useSetCurrentLibrary(work.data?.library?.id ?? null);
  if (work.error instanceof Failure && work.error.status === 404) {
    return (
      <EmptyState icon="movie" title="There's nothing here" level={1} action={<Link to="/">Go to Home</Link>}>
        It may have been merged with another, or its files removed.
      </EmptyState>
    );
  }
  // A failure after it's shown leaves it shown, and says so above.
  if (work.error && !work.data) return <Problem error={work.error} retry={() => void work.refetch()} />;
  if (!work.data) {
    return (
      <div className="title" aria-busy="true">
        <Skeleton className="film-banner" />
      </div>
    );
  }
  return (
    <>
      <Stale className="mb-4" error={work.isRefetchError ? work.error : null} retry={() => void work.refetch()} />
      <Loaded work={work.data} />
    </>
  );
}

function Loaded({ work }: { work: WorkDetail }) {
  const [chosen, setChosen] = useState<Chosen>({ copy: "best" });
  const facts = [
    work.year,
    work.duration_ms ? duration(work.duration_ms) : null,
    work.original_title && work.original_title !== work.title ? work.original_title : null,
  ].filter((fact) => fact != null);
  const back = work.library;
  const shown = shownCopy(work.copies, chosen.copy);
  // A track is its copy's: asking for one names the copy too. Subtitles
  // off are off in any copy, and leave the server to choose it.
  const pinned = chosen.copy !== "best" || chosen.audio !== undefined || typeof chosen.subtitles === "number";
  const choice = {
    ...(pinned && shown ? { copy: shown.id } : {}),
    ...(chosen.audio !== undefined ? { audio: chosen.audio } : {}),
    ...(chosen.subtitles !== undefined ? { subtitles: chosen.subtitles } : {}),
  };
  return (
    <article className="title">
      {work.backdrop ? (
        <div className="film-banner">
          <Picture src={work.backdrop.address} width={work.backdrop.width} height={work.backdrop.height} eager />
          {back && <BackLink library={back} />}
        </div>
      ) : (
        <>
          {back && <BackLink library={back} plain />}
          <div className="film-banner plain" />
        </>
      )}
      <div className="film-sheet">
        <div className="sheet-side">
          {work.poster ? (
            <img className="sheet-poster" src={work.poster.address} alt="" width={work.poster.width ?? undefined} height={work.poster.height ?? undefined} />
          ) : (
            <span className="sheet-poster placeholder">
              <Icon name={kindIcon(work.library?.kind ?? "movies")} />
            </span>
          )}
        </div>
        <div className="sheet-main">
          <div className="sheet-info">
            <h1>
              <bdi>{work.title}</bdi>
            </h1>
            <p className="sheet-facts">
              {facts.map((fact, i) => (
                <span key={i}>{fact}</span>
              ))}
              {work.watched && <span className="watched-mark">Watched</span>}
            </p>
          </div>
          <div className="sheet-actions">
            <PlayButton work={work.id} title={work.title} resume={work.resume} available={work.available} choice={choice} />
            {work.copies.length > 0 && (
              <PlaybackLine work={work} chosen={chosen} plays={pinned && shown ? shown.id : "best"} onChoose={setChosen} />
            )}
          </div>
          {work.summary && (
            <p className="story" dir="auto">
              {work.summary}
            </p>
          )}
        </div>
      </div>
    </article>
  );
}

function BackLink({ library, plain }: { library: NonNullable<WorkDetail["library"]>; plain?: boolean }) {
  return (
    <Link className={plain ? "back" : "back on-art"} to={`/libraries/${library.id}`}>
      <Icon name="left" />
      {library.name}
    </Link>
  );
}

/** What the person chose in How it plays; left out, the server's choice. */
interface Chosen {
  /** A copy's id, or the server choosing for each device. */
  copy: string;
  audio?: number;
  /** A track, or null for none. */
  subtitles?: number | null;
}

/** The copy whose tracks are offered: the one chosen, else the first that plays now, else the first. */
function shownCopy(copies: CopyInfo[], chosen: string): CopyInfo | undefined {
  return copies.find((c) => c.id === chosen) ?? copies.find((c) => c.available) ?? copies[0];
}

/** A copy in a watcher's words: "4K · Director's Cut". */
function copyName(copy: CopyInfo, editions: boolean): string {
  return [resolution(copy.width, copy.height) ?? "Not yet read", editions ? copy.edition : null]
    .filter(Boolean)
    .join(" · ");
}

/** What a copy is like, for the person choosing. */
function copyNote(copy: CopyInfo): string | null {
  if (!copy.available) return "Offline: its files can't be reached now.";
  if (isHdr(copy.dynamic_range)) return "Best picture, in HDR";
  return null;
}

/**
 * The playback line (DESIGN.md#hero-and-banner): "1080p · English 5.1 ·
 * Subtitles off", opening How it plays below it.
 */
function PlaybackLine(props: {
  work: WorkDetail;
  chosen: Chosen;
  /** The copy that plays: "best", or the one a choice pinned. */
  plays: string;
  onChoose: (chosen: Chosen) => void;
}) {
  const { work, chosen, plays, onChoose } = props;
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const copy = shownCopy(work.copies, chosen.copy);
  const [said, setSaid] = useState("");
  const ids = { copy: useId(), audio: useId(), subtitles: useId() };
  if (!copy) return null;
  const audioId = chosen.audio ?? copy.audio ?? null;
  const audio = copy.audio_tracks.find((t) => t.id === audioId);
  // The server's subtitles go with the audio it plays unasked; with other
  // audio, it chooses them again as it plays, so none is claimed here.
  const otherAudio = chosen.audio !== undefined && chosen.audio !== copy.audio;
  const subtitlesId = chosen.subtitles !== undefined ? chosen.subtitles : otherAudio ? undefined : (copy.subtitles ?? null);
  const subtitles = copy.subtitle_tracks.find((t) => t.id === subtitlesId);
  const subtitlesWords =
    subtitlesId === undefined ? "Subtitles as usual" : subtitles ? `${subtitleLabel(subtitles)} subtitles` : "Subtitles off";
  const line = [
    resolution(copy.width, copy.height),
    audio ? audioLabel(audio) : null,
    copy.subtitle_tracks.length === 0 ? null : subtitlesWords,
  ].filter(Boolean);
  const editions = new Set(work.copies.map((c) => c.edition ?? "")).size > 1;
  const choose = (next: Chosen, words: string) => {
    onChoose(next);
    setSaid(words);
  };
  return (
    <div className="play-line">
      <button ref={trigger} type="button" className="play-settings" aria-expanded={open} aria-haspopup="dialog" onClick={() => setOpen(!open)}>
        <Icon name="sliders" />
        <span>{line.length > 0 ? line.join(" · ") : "How it plays"}</span>
        <Icon name="down" />
      </button>
      <p className="sr-only" role="status">
        {said}
      </p>
      <Menu label="How it plays" title="How it plays" open={open} onClose={() => setOpen(false)} trigger={trigger} className="settings-menu">
        <div className="ps-groups">
          {work.copies.length > 1 && (
            <fieldset>
              <legend>Copy</legend>
              <Choice
                name={ids.copy}
                checked={plays === "best"}
                label="Best for each device"
                note="Bosh picks what plays best on each screen."
                onChoose={() => choose({ copy: "best" }, "Copy: best for each device")}
              />
              {work.copies.map((c) => (
                <Choice
                  key={c.id}
                  name={ids.copy}
                  checked={plays === c.id}
                  disabled={!c.available}
                  label={copyName(c, editions)}
                  note={copyNote(c)}
                  // Another copy has its own tracks.
                  onChoose={() => choose({ copy: c.id }, `Copy: ${copyName(c, editions)}`)}
                />
              ))}
            </fieldset>
          )}
          {copy.audio_tracks.length > 0 && (
            <fieldset>
              <legend>Audio</legend>
              {copy.audio_tracks.map((t) => (
                <Choice
                  key={t.id}
                  name={ids.audio}
                  checked={t.id === audioId}
                  label={audioLabel(t)}
                  onChoose={() => choose({ ...chosen, audio: t.id }, `Audio: ${audioLabel(t)}`)}
                />
              ))}
            </fieldset>
          )}
          {copy.subtitle_tracks.length > 0 && (
            <fieldset>
              <legend>Subtitles</legend>
              <Choice
                name={ids.subtitles}
                checked={subtitlesId === null}
                label="Off"
                onChoose={() => choose({ ...chosen, subtitles: null }, "Subtitles off")}
              />
              {copy.subtitle_tracks.map((t) => (
                <Choice
                  key={t.id}
                  name={ids.subtitles}
                  checked={t.id === subtitlesId}
                  label={subtitleLabel(t)}
                  onChoose={() => choose({ ...chosen, subtitles: t.id }, `Subtitles: ${subtitleLabel(t)}`)}
                />
              ))}
            </fieldset>
          )}
        </div>
        {copy.subtitle_tracks.length > 0 && <p className="picker-note">Bosh remembers the subtitles for this {work.kind === "show" ? "show" : "film"}.</p>}
      </Menu>
    </div>
  );
}

/** A radio row in How it plays. */
function Choice(props: { name: string; checked: boolean; disabled?: boolean; label: string; note?: string | null; onChoose: () => void }) {
  const id = useId();
  return (
    <label className={props.disabled ? "choice disabled" : "choice"} htmlFor={id}>
      <input
        id={id}
        type="radio"
        name={props.name}
        checked={props.checked}
        disabled={props.disabled}
        onChange={() => props.onChoose()}
        aria-describedby={props.note ? `${id}-note` : undefined}
      />
      <span>
        {props.label}
        {props.note && (
          <small id={`${id}-note`} className={props.disabled ? "off" : undefined}>
            {props.note}
          </small>
        )}
      </span>
    </label>
  );
}

