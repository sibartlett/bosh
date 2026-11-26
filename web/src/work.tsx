// A work's page (specs/web.md#a-works-page, DESIGN.md#hero-and-banner):
// the backdrop with the way back to its library, the poster beside the
// sheet (its title, facts, Play or Resume with the place, the playback
// line, the story and who directed it), then Cast & crew. The playback
// line says what will play here and opens How it plays: the copy, the
// audio and the subtitles, chosen before playing. More marks it watched or
// unwatched, for everyone, said under the actions with Undo;
// administrators find their tools there too (fix the match, edit details,
// choose artwork, scan its folder) and each copy's files folded at the
// foot. Ratings, My List and seasons come with their parts of the server.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Fragment, useId, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from "react";
import { Link, useLocation, useNavigate, useOutletContext, useParams } from "react-router";
import { api, call, Failure, workQuery, type CopyInfo, type Me, type WorkDetail } from "./api";
import type { components } from "./schema";
import { folderOf, useFolders, type Folder } from "./folders";
import { useWaiting } from "./waiting";
import { audioLabel, duration, isHdr, resolution, timeLeft } from "./format";
import { PlayButton } from "./play";
import { isAdmin, useSetCurrentLibrary } from "./shell";
import { languageName, subtitleLabel } from "./subtitles";
import { Picture } from "./browse";
import { Button, controlClass, Dialog, EmptyState, Field, fieldsOf, Icon, kindIcon, Menu, Notice, Problem, Skeleton, Spinner, Stale, type NoticeTone } from "./ui";
import { markWatched, refreshWatchState, type WatchedChange, type WatchedState } from "./watchState";
import "./work.css";

type Credit = components["schemas"]["CreditInfo"];
type Candidate = components["schemas"]["CandidateInfo"];
type WorkFields = components["schemas"]["WorkFields"];
type FieldInfo = components["schemas"]["FieldInfo"];
type ArtworkKind = components["schemas"]["ArtworkKind"];

export function WorkPage() {
  const { id = "" } = useParams();
  return <Work key={id} id={id} />;
}

function Work({ id }: { id: string }) {
  const work = useQuery(workQuery(id));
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

/** The profile signed in, as the shell has it. */
function useMe(): Me | undefined {
  return useOutletContext<Me | undefined>();
}

function Loaded({ work }: { work: WorkDetail }) {
  const me = useMe();
  const admin = me ? isAdmin(me) : false;
  const [chosen, setChosen] = useState<Chosen>({ copy: "best" });
  // What an administrator's last action did, said above the actions; a
  // match that merged it into another says so on that one's page.
  const arrived = (useLocation().state as { flash?: string } | null)?.flash;
  const [flash, setFlash] = useState<Flash | null>(arrived ? { tone: "good", title: arrived } : null);
  // Titled as its files' names say: waiting in Needs a match once the
  // provider's been asked (an administrator's to fix), else on its way.
  const unidentified = work.origin === "unidentified";
  const known = useWaiting(admin)(work.id);
  const waiting = unidentified && known === true;
  // What the last mark did, said under the actions, with Undo.
  const [note, setNote] = useState<Note | null>(null);
  const facts = [
    work.year,
    work.duration_ms ? duration(work.duration_ms) : null,
    work.original_title && work.original_title !== work.title ? work.original_title : null,
    admin && waiting ? `Named from its ${work.kind === "show" ? "folder" : "file"}` : null,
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
  const directors = uniqueBy(work.credits.filter((c) => c.role === "director"));
  const folders = useFolders(admin);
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
          {work.date && (
            <dl>
              <dt>Released</dt>
              <dd>{longDate(work.date)}</dd>
            </dl>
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
              {work.content_rating && (
                <span className="sheet-rating" aria-label={`Rated ${work.content_rating}`}>
                  {work.content_rating}
                </span>
              )}
              {work.genres.length > 0 && <span>{work.genres.join(", ")}</span>}
              {work.watched && <span className="watched-mark">Watched</span>}
            </p>
          </div>
          {flash && <Notice tone={flash.tone} alert={flash.tone === "problem"} title={flash.title} className="page-flash" />}
          <div className="sheet-actions">
            <PlayButton work={work.id} title={work.title} resume={work.resume} available={work.available} choice={choice} />
            <MoreMenu work={work} admin={admin} onDone={setFlash} onMarked={setNote} />
            {work.copies.length > 0 && (
              <PlaybackLine
                work={work}
                chosen={chosen}
                plays={pinned && shown ? shown.id : "best"}
                onChoose={setChosen}
                admin={admin}
                folders={folders}
              />
            )}
            <p className="work-note" role="status">
              {note && (
                <>
                  {note.message}
                  {note.undo && (
                    <button type="button" className="link-button" onClick={note.undo}>
                      Undo
                    </button>
                  )}
                </>
              )}
            </p>
          </div>
          {unidentified && known !== undefined && <Unmatched work={work} waiting={waiting} />}
          {(work.summary || directors.length > 0) && (
            <section className="sheet-story" aria-label="Synopsis">
              {work.summary && (
                <p className="story" dir="auto">
                  {work.summary}
                </p>
              )}
              {directors.length > 0 && (
                <p className="sheet-byline">
                  Directed by{" "}
                  {directors.map((d, i) => (
                    <span key={d.person}>
                      {i > 0 && (i === directors.length - 1 ? " and " : ", ")}
                      <Link className="byline-link" to={`/people/${d.person}`} state={{ from: { href: `/works/${work.id}`, label: work.title } }}>
                        {d.name}
                      </Link>
                    </span>
                  ))}
                </p>
              )}
            </section>
          )}
        </div>
      </div>
      <Credits work={work} />
      {admin && work.copies.some((c) => (c.files ?? []).length > 0) && <CopiesAndFiles copies={work.copies} />}
    </article>
  );
}

/** A work's kind in a sentence: "movie", "show". */
function kindWord(kind: string): string {
  return kind === "show" ? "show" : kind === "movie" ? "movie" : "video";
}

/**
 * A work titled as its files' names say (mockups/web/states.js, the
 * placeholder page). Waiting in Needs a match, an administrator is told
 * it isn't matched and where to choose; otherwise, and to anyone else,
 * its details are on the way. That it plays is said only when it does.
 */
function Unmatched({ work, waiting }: { work: WorkDetail; waiting: boolean }) {
  const what = kindWord(work.kind);
  if (!waiting) {
    return (
      <Notice tone="trouble" icon="scan" live={false} title="Details on the way." className="page-flash">
        <p>
          Bosh is fetching this {what}'s poster and summary.{work.available && " It plays already."}
        </p>
      </Notice>
    );
  }
  return (
    <Notice
      tone="trouble"
      icon="match"
      live={false}
      title="Not matched yet."
      className="page-flash"
      action={<Link to="/settings/libraries/match">See it in Needs a match</Link>}
    >
      <p>
        Bosh couldn't tell which {what} this is, so it shows the name from {work.kind === "show" ? "its folder" : "its file"}.
        {work.available && " It plays like any other."} Choose the match from More.
      </p>
    </Notice>
  );
}

/** Each person once, in the order first credited. */
function uniqueBy(credits: Credit[]): Credit[] {
  const seen = new Set<string>();
  return credits.filter((c) => !seen.has(c.person) && seen.add(c.person));
}

/** "July 17, 2020", from `YYYY-MM-DD`, wherever the browser is. */
function longDate(date: string): string {
  const day = new Date(`${date}T00:00:00Z`);
  if (Number.isNaN(day.getTime())) return date;
  return new Intl.DateTimeFormat("en", { dateStyle: "long", timeZone: "UTC" }).format(day);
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

/** What a copy is like, in a watcher's words: "Best picture, in HDR", "Plays on every device". */
function plainNote(copy: CopyInfo): string | null {
  if (resolution(copy.width, copy.height) === "4K") return isHdr(copy.dynamic_range) ? "Best picture, in HDR" : "Best picture";
  // Until it's read, what it's like isn't known.
  if (!copy.dynamic_range) return null;
  return isHdr(copy.dynamic_range) ? "HDR" : "Plays on every device";
}

/**
 * Offline copies in the playback line: "4K offline", "4K, 1080p and 720p
 * offline", "another copy offline"; with their editions where they differ.
 */
function offlineList(copies: CopyInfo[], editions: boolean): string | null {
  if (copies.length === 0) return null;
  if (copies.some((c) => resolution(c.width, c.height) === null)) {
    return copies.length === 1 ? "another copy offline" : `${copies.length} other copies offline`;
  }
  // Two copies named alike are named once.
  const names = [...new Set(copies.map((c) => copyName(c, editions)))];
  const said = names.length === 1 ? names[0] : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
  return `${said} offline`;
}

/** A line under a copy in How it plays; `off` says it's offline. */
interface NoteLine {
  text: ReactNode;
  off?: boolean;
}

/** The bytes a copy's files take: two parts may be ranges of one file, counted once. */
function copyBytes(copy: CopyInfo): { bytes: number; files: number } {
  const distinct = new Map((copy.files ?? []).map((f) => [f.path, f.size]));
  return { bytes: [...distinct.values()].reduce((n, size) => n + size, 0), files: distinct.size };
}

/**
 * What a copy is like, for the person choosing. Watchers get it in plain
 * words, and why it can't be chosen when it's offline; administrators its
 * HDR and audio, its size and where it is.
 */
function copyNotes(copy: CopyInfo, admin: boolean, where: string | null): NoteLine[] {
  if (!admin) {
    const plain = plainNote(copy);
    return [...(plain ? [{ text: plain }] : []), ...(copy.available ? [] : [{ text: "Offline: its folder can't be reached", off: true }])];
  }
  const audio = copy.audio_tracks.find((t) => t.id === copy.audio) ?? copy.audio_tracks[0];
  const range = copy.dynamic_range ? (rangeWords[copy.dynamic_range] ?? copy.dynamic_range) : "Not yet read";
  const { bytes, files } = copyBytes(copy);
  const place = [files > 0 ? size(bytes) : null, where].filter(Boolean).join(" · ");
  const lines: NoteLine[] = [{ text: [range, audio ? audioLabel(audio) : null].filter(Boolean).join(" · ") }];
  if (!place && copy.available) return lines;
  return [
    ...lines,
    {
      text: (
        <>
          {place}
          {!copy.available && (
            <>
              {place && " · "}
              <b className="off">Offline</b>
            </>
          )}
        </>
      ),
    },
  ];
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
  /** Whether an administrator is looking: they see each copy's details, and what's offline. */
  admin: boolean;
  /** The work's library's folders, where they're known. */
  folders: readonly Folder[];
}) {
  const { work, chosen, plays, onChoose, admin, folders } = props;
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
  // Only administrators can bring an offline copy back, so only they are
  // told of one here. The copy shown is offline when every one is, or
  // when it was chosen and has gone since.
  const quality = resolution(copy.width, copy.height);
  const editions = new Set(work.copies.map((c) => c.edition ?? "")).size > 1;
  const others = offlineList(
    work.copies.filter((c) => c !== copy && !c.available),
    editions,
  );
  const offlineWords = !admin
    ? null
    : work.copies.length > 1 && work.copies.every((c) => !c.available)
      ? "every copy offline"
      : !copy.available
        ? ["offline", others].filter(Boolean).join("; ")
        : others;
  const line: ReactNode[] = [
    quality || offlineWords ? (
      <Fragment key="copy">
        {quality}
        {quality && offlineWords && " "}
        {offlineWords && <span className="off">{`(${offlineWords})`}</span>}
      </Fragment>
    ) : null,
    audio ? audioLabel(audio) : null,
    copy.subtitle_tracks.length === 0 ? null : subtitlesWords,
  ].filter(Boolean);
  /** Where a copy is: its folder, once the libraries' folders are known. */
  const whereOf = (c: CopyInfo) => {
    const first = (c.files ?? [])[0];
    return (first && folderOf(first.path, folders)?.root) ?? null;
  };
  const choose = (next: Chosen, words: string) => {
    onChoose(next);
    setSaid(words);
  };
  return (
    <div className="play-line">
      <button ref={trigger} type="button" className="play-settings" aria-expanded={open} aria-haspopup="dialog" onClick={() => setOpen(!open)}>
        <Icon name="sliders" />
        <span>
          {line.length > 0
            ? line.map((part, i) => (
                <Fragment key={i}>
                  {i > 0 && " · "}
                  {part}
                </Fragment>
              ))
            : "How it plays"}
        </span>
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
                  notes={copyNotes(c, admin, admin ? whereOf(c) : null)}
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
        {(copy.audio_tracks.length > 0 || copy.subtitle_tracks.length > 0) && (
          <p className="picker-note">Bosh remembers these for this {work.kind === "show" ? "show" : "movie"}.</p>
        )}
      </Menu>
    </div>
  );
}

/** A radio row in How it plays. */
function Choice(props: { name: string; checked: boolean; disabled?: boolean; label: string; note?: string | null; notes?: NoteLine[]; onChoose: () => void }) {
  const id = useId();
  const notes = props.notes ?? (props.note ? [{ text: props.note }] : []);
  return (
    <label className={props.disabled ? "choice disabled" : "choice"} htmlFor={id}>
      <input
        id={id}
        type="radio"
        name={props.name}
        checked={props.checked}
        disabled={props.disabled}
        onChange={() => props.onChoose()}
        aria-describedby={notes.length > 0 ? `${id}-note` : undefined}
      />
      <span>
        {props.label}
        <span id={`${id}-note`}>
          {notes.map((line, i) => (
            <small key={i} className={line.off ? "off" : undefined}>
              {line.text}
            </small>
          ))}
        </span>
      </span>
    </label>
  );
}


/** What an administrator's action did, said on the page. */
interface Flash {
  tone: NoticeTone;
  title: string;
}

/** What a mark did, said under the actions, and how to undo it. */
interface Note {
  message: string;
  undo?: () => void;
}

/** The back link a person's page offers, to this work. */
function fromWork(work: WorkDetail) {
  return { from: { href: `/works/${work.id}`, label: work.title } };
}

/* ---- Cast & crew ---- */

/** How many credits a list has before it offers to search them. */
const SEARCH_FROM = 24;

const crewWords: Record<string, string> = {
  director: "Director",
  writer: "Writer",
  producer: "Producer",
  composer: "Music",
};

/** A crew role in words: "Director", "Music". */
export function roleWord(role: string): string {
  return crewWords[role] ?? role.charAt(0).toUpperCase() + role.slice(1);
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
function entries(credits: Credit[]): { cast: Entry[]; crew: Entry[] } {
  type Gathered = { person: string; name: string; photo?: Credit["photo"]; parts: string[]; directs: boolean };
  const cast = new Map<string, Gathered>();
  const crew = new Map<string, Gathered>();
  for (const credit of credits) {
    const into = credit.role === "cast" ? cast : crew;
    const entry = into.get(credit.person) ?? { person: credit.person, name: credit.name, photo: credit.photo, parts: [], directs: false };
    const part = credit.role === "cast" ? (credit.character ?? "") : roleWord(credit.role);
    if (part && !entry.parts.includes(part)) entry.parts.push(part);
    if (credit.role === "director") entry.directs = true;
    entry.photo ??= credit.photo;
    into.set(credit.person, entry);
  }
  const done = (entry: Gathered, by: string): Entry => ({ person: entry.person, name: entry.name, photo: entry.photo, part: entry.parts.join(by) });
  return {
    cast: [...cast.values()].map((e) => done(e, " / ")),
    crew: [...crew.values()].sort((a, b) => Number(b.directs) - Number(a.directs)).map((e) => done(e, ", ")),
  };
}

/** A name's initials, for a person without a photo. */
export function initials(name: string): string {
  return name
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => [...word][0])
    .slice(0, 2)
    .join("");
}

function Credits({ work }: { work: WorkDetail }) {
  const [find, setFind] = useState("");
  const heading = useId();
  if (work.credits.length === 0) return null;
  const { cast, crew } = entries(work.credits);
  const total = cast.length + crew.length;
  const words = find.trim().toLocaleLowerCase();
  const matches = (entry: Entry) => !words || entry.name.toLocaleLowerCase().includes(words) || entry.part.toLocaleLowerCase().includes(words);
  const groups = (
    [
      ["Cast", cast.filter(matches)],
      ["Crew", crew.filter(matches)],
    ] as const
  ).filter(([, list]) => list.length > 0);
  const shown = groups.reduce((n, [, list]) => n + list.length, 0);
  return (
    <section className="credits" aria-labelledby={heading}>
      <div className="credit-heading">
        <h2 id={heading}>Cast &amp; crew</h2>
        <span className="credit-count" role="status">
          {words ? `${shown} of ${total} credits` : total === 1 ? "1 credit" : `${total} credits`}
        </span>
      </div>
      {total > SEARCH_FROM && (
        <label className="credit-search">
          <Icon name="search" />
          <input type="search" aria-label="Find a person or role in these credits" placeholder="Find a person or role" value={find} onChange={(e) => setFind(e.target.value)} />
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
                  <Link className="credit-link" to={`/people/${entry.person}`} state={fromWork(work)}>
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
          No matching credits.{" "}
          <button type="button" className="link-button" onClick={() => setFind("")}>
            Clear search
          </button>
        </p>
      )}
    </section>
  );
}

/* ---- Copies and files ---- */

const rangeWords: Record<string, string> = {
  sdr: "SDR",
  hdr10: "HDR10",
  hdr10plus: "HDR10+",
  hlg: "HLG",
  dolby_vision: "Dolby Vision",
};

/** Bytes as people say them: "23.4 GB", "812 MB". */
export function size(bytes: number): string {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  let n = bytes;
  let unit = 0;
  while (n >= 1000 && unit < units.length - 1) {
    n /= 1000;
    unit += 1;
  }
  const shown = unit === 0 ? String(n) : n >= 100 ? n.toFixed(0) : n.toFixed(1);
  return `${shown}\u00a0${units[unit]}`;
}

/** A file's video in a line: "hevc · 3840 × 1600 · 52.1 Mbps". */
function videoLine(file: components["schemas"]["FileInfo"]): string {
  const rate = file.bit_rate ? `${(file.bit_rate / 1_000_000).toFixed(1)}\u00a0Mbps` : null;
  const frame = file.width && file.height ? `${file.width} × ${file.height}` : null;
  return [file.video_codec, frame, rate].filter(Boolean).join(" · ") || "Not yet read";
}

/**
 * Each copy's files, as they were read (DESIGN.md#hero-and-banner): for
 * administrators, folded away at the foot, as what's looked up now and
 * then rather than what the page is for.
 */
function CopiesAndFiles({ copies }: { copies: CopyInfo[] }) {
  const heading = useId();
  return (
    <section className="adm-files" aria-labelledby={heading}>
      <details className="files-fold">
        <summary>
          <h2 id={heading}>
            Copies and files <span className="pill">Administrators</span>
          </h2>
          <Icon name="down" />
        </summary>
        <p className="files-sub">Each copy's files, as Bosh read them.</p>
        <ul className="copy-files">
          {copies.map((copy) => {
            const files = copy.files ?? [];
            const { bytes, files: distinct } = copyBytes(copy);
            const title = [copy.edition, resolution(copy.width, copy.height) ?? "Not yet read", copy.dynamic_range ? rangeWords[copy.dynamic_range] : null]
              .filter(Boolean)
              .join(" · ");
            return (
              <li key={copy.id}>
                <details>
                  <summary>
                    <Icon name="down" />
                    <span className="cf-title">
                      <strong>{title}</strong>
                      <small>
                        {size(bytes)} · {distinct === 1 ? "1 file" : `${distinct} files`}
                      </small>
                    </span>
                    <span className={copy.available ? "pill ok" : "pill bad"}>{copy.available ? "Online" : "Offline"}</span>
                  </summary>
                  <dl className="probe">
                    {files.map((file, i) => (
                      // Parts, in the order it plays them: one file may be two.
                      <Fragment key={i}>
                        <div>
                          <dt>{files.length > 1 ? `Part ${i + 1}` : "File"}</dt>
                          <dd className="path">
                            {file.path}
                            {!file.available && " (can't be reached)"}
                          </dd>
                        </div>
                        <div>
                          <dt>Container</dt>
                          <dd>{file.container ?? "Not yet read"}</dd>
                        </div>
                        <div>
                          <dt>Video</dt>
                          <dd>{videoLine(file)}</dd>
                        </div>
                        {files.length > 1 && (
                          <div>
                            <dt>Size</dt>
                            <dd>{size(file.size)}</dd>
                          </div>
                        )}
                      </Fragment>
                    ))}
                    <div>
                      <dt>Audio</dt>
                      <dd>
                        {copy.audio_tracks.length > 0 ? (
                          <ul>
                            {copy.audio_tracks.map((t) => (
                              <li key={t.id}>{audioLabel(t)}</li>
                            ))}
                          </ul>
                        ) : (
                          "None"
                        )}
                      </dd>
                    </div>
                    <div>
                      <dt>Subtitles</dt>
                      <dd>
                        {copy.subtitle_tracks.length > 0 ? (
                          <ul>
                            {copy.subtitle_tracks.map((t) => (
                              <li key={t.id}>{subtitleLabel(t)}</li>
                            ))}
                          </ul>
                        ) : (
                          "None"
                        )}
                      </dd>
                    </div>
                    <div>
                      <dt>{distinct > 1 ? "Total size" : "Size"}</dt>
                      <dd>{size(bytes)}</dd>
                    </div>
                  </dl>
                </details>
              </li>
            );
          })}
        </ul>
      </details>
    </section>
  );
}

/* ---- More ---- */

/** A provider's name as people know it. */
function providerName(provider?: string | null): string {
  const names: Record<string, string> = { tmdb: "TMDB", imdb: "IMDb", tvdb: "TVDB" };
  return provider ? (names[provider] ?? provider.toUpperCase()) : "the provider";
}

/** Where a value or a picture came from, in words. */
function sourceName(source: string, provider?: string | null): string {
  const names: Record<string, string> = {
    local: "the files beside it",
    embedded: "the file",
    generated: "the file's name",
    owner: "an edit",
  };
  return source === "provider" ? providerName(provider) : (names[source] ?? source);
}

/** The work as a mark left it: watched or not, and its place, resumed or held. */
function withMark(work: WorkDetail, state: WatchedState): WorkDetail {
  // Its places weren't read back: what's shown stays until it's asked again.
  if (state.partial) return { ...work, watched: state.watched };
  const { resume: _resume, held: _held, ...rest } = work;
  return {
    ...rest,
    watched: state.watched,
    ...(state.resume ? { resume: state.resume } : {}),
    ...(state.held ? { held: state.held } : {}),
  };
}

/** What marking it does, under More's item. */
function markNote(work: WorkDetail): string {
  if (!work.watched) return work.resume ? "Takes it off Continue Watching" : "Shows it as seen";
  const held = work.held;
  const length = held?.duration_ms ?? work.duration_ms;
  if (held && length) return `Back to Resume, ${timeLeft(held.position_ms, length)}`;
  return "It shows as not seen again";
}

function MoreMenu(props: { work: WorkDetail; admin: boolean; onDone: (flash: Flash) => void; onMarked: (note: Note | null) => void }) {
  const { work, onDone, onMarked } = props;
  const [open, setOpen] = useState(false);
  const [dialog, setDialog] = useState<"fix" | "edit" | "art" | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const client = useQueryClient();
  const mark = useMutation({
    mutationFn: ({ body }: { body: WatchedChange; undoing: boolean }) => markWatched(work.id, body),
    onSuccess: (state: WatchedState, { undoing }) => {
      client.setQueryData<WorkDetail>(["work", work.id], (was) => was && withMark(was, state));
      void refreshWatchState(client, work.id);
      if (undoing) {
        onMarked({ message: "Undone." });
        // The Undo pressed has gone: back to More.
        trigger.current?.focus();
        return;
      }
      const undo = { watched: state.was_watched, restore: state.undo };
      onMarked({
        message: state.watched ? "Marked as watched." : "Marked as unwatched.",
        undo: () => mark.mutate({ body: undo, undoing: true }),
      });
    },
    onError: (error) => {
      onMarked(null);
      onDone({ tone: "problem", title: error.message });
    },
  });
  const tmdb = work.ids.find((id) => id.provider === "tmdb")?.value;
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/works/{id}/scan", { params: { path: { id: work.id } } })),
    onSuccess: () => onDone({ tone: "good", title: "Scanning its folder. Changed or new files show here as they're found." }),
    onError: (error) => onDone({ tone: "problem", title: error.message }),
  });
  const openDialog = (which: "fix" | "edit" | "art") => {
    setOpen(false);
    setDialog(which);
  };
  const close = () => {
    setDialog(null);
    // Back to More once the dialog has closed: its item has gone with the menu.
    setTimeout(() => trigger.current?.focus(), 0);
  };
  const matchWord = tmdb ? "Fix the match" : "Choose the match";
  return (
    <div className="more-group">
      <button ref={trigger} type="button" className="sheet-secondary" aria-expanded={open} aria-haspopup="dialog" onClick={() => setOpen(!open)}>
        <Icon name="more" />
        More
      </button>
      <Menu label={`More for ${work.title}`} title="More" open={open} onClose={() => setOpen(false)} trigger={trigger} className="more-menu">
        <button
          type="button"
          disabled={mark.isPending}
          onClick={() => {
            setOpen(false);
            trigger.current?.focus();
            mark.mutate({ body: { watched: !work.watched }, undoing: false });
          }}
        >
          <Icon name={work.watched ? "minus" : "check"} />
          <span>
            {work.watched ? "Mark as unwatched" : "Mark as watched"}
            <small>{markNote(work)}</small>
          </span>
        </button>
        {props.admin && (
          <>
            <p className="menu-head">For administrators</p>
            <button type="button" onClick={() => openDialog("fix")}>
          <Icon name="match" />
          <span>
            {matchWord}
            <small>{tmdb ? `Matched to TMDB ${tmdb}` : "Not matched to a provider yet"}</small>
          </span>
        </button>
        <button type="button" onClick={() => openDialog("edit")}>
          <Icon name="pencil" />
          <span>
            Edit details<small>Title, summary, genres and more</small>
          </span>
        </button>
        <button type="button" onClick={() => openDialog("art")}>
          <Icon name="image" />
          <span>
            Choose artwork<small>Poster and backdrop</small>
          </span>
        </button>
        <button
          type="button"
         
          disabled={scan.isPending}
          onClick={() => {
            setOpen(false);
            scan.mutate();
          }}
        >
          <Icon name="scan" />
          <span>
            Scan its folder<small>Look for changed or new files now</small>
          </span>
        </button>
          </>
        )}
      </Menu>
      <Dialog
        open={dialog === "fix"}
        onClose={close}
        title={matchWord}
        className="adm-dialog wide"
        description={
          tmdb ? (
            <>
              Now matched to{" "}
              <strong>
                {work.title}
                {work.year != null && ` (${work.year})`}
              </strong>
              , TMDB {tmdb}. Another match replaces its details and artwork; your own edits stay.
            </>
          ) : (
            <>Bosh couldn't tell which film this is. The one you choose gives it its details and artwork.</>
          )
        }
        actions={<Button onClick={close}>Cancel</Button>}
      >
        <FixBody work={work} current={tmdb} onClose={close} onDone={onDone} />
      </Dialog>
      <Dialog
        open={dialog === "edit"}
        onClose={close}
        title="Edit details"
        className="adm-dialog wide"
        description="Each field you change becomes your own and stays through refreshes. The value it replaced is kept, so you can go back to it."
      >
        <EditBody work={work} onClose={close} />
      </Dialog>
      <Dialog
        open={dialog === "art"}
        onClose={close}
        title="Choose artwork"
        className="adm-dialog wide"
        description="Without a choice, Bosh uses local artwork, then the file's own, then the provider's best in the library's language. A choice saves at once."
      >
        <ArtworkBody work={work} onClose={close} />
      </Dialog>
    </div>
  );
}

/** Why a candidate scored as it did, for and against. */
function reasons(candidate: Candidate): [boolean, string][] {
  const why: [boolean, string][] = [[candidate.same_title, candidate.same_title ? "The title matches" : "The title differs"]];
  if (candidate.years_off != null) {
    why.push(
      candidate.years_off === 0
        ? [true, `The year matches: ${candidate.year}`]
        : [false, `The year is ${candidate.years_off} ${candidate.years_off === 1 ? "year" : "years"} off`],
    );
  }
  return why;
}

/** A candidate's name: "Tenet (2020)". */
function candidateName(candidate: Candidate): string {
  return candidate.year != null ? `${candidate.title} (${candidate.year})` : candidate.title;
}

/**
 * Fix the match (DESIGN.md#the-candidate-list): the provider's candidates
 * for its title and year, best first with why, then searching again or
 * entering an id.
 */
function FixBody({ work, current, onClose, onDone }: { work: WorkDetail; current?: string; onClose: () => void; onDone: (flash: Flash) => void }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [search, setSearch] = useState<{ title: string; year: number | null }>({ title: work.title, year: work.year ?? null });
  const [asked, setAsked] = useState<"list" | "id" | null>(null);
  const library = work.library?.id;
  const candidates = useQuery({
    queryKey: ["candidates", search.title, search.year, library],
    queryFn: () =>
      call(
        api.GET("/api/v1/metadata/candidates", {
          params: { query: { title: search.title, ...(search.year != null ? { year: search.year } : {}), ...(library ? { library } : {}) } },
        }),
      ),
    // Each search is the provider's answer now.
    staleTime: 0,
    gcTime: 0,
  });
  const match = useMutation({
    mutationFn: (to: { provider: string; id: string; name?: string }) =>
      call(api.POST("/api/v1/works/{id}/match", { params: { path: { id: work.id } }, body: { provider: to.provider, id: to.id } })),
    onSuccess: (result, to) => {
      const said = `Matched to ${to.name ?? `${providerName(to.provider)} ${to.id}`}. Bosh is fetching its artwork.`;
      onClose();
      // Its details, its place in lists and searches: all of it changes.
      void client.invalidateQueries();
      if (result.merged) {
        navigate(`/works/${result.work}`, { state: { flash: `${said} It was already in your libraries, so this copy joined it.` } });
      } else {
        onDone({ tone: "good", title: said });
      }
    },
  });
  const failed = match.error;
  const idError = failed instanceof Failure ? failed.fields.id : undefined;
  const lookUp = (event: FormEvent<HTMLFormElement>) => {
    const { provider = "tmdb", id = "" } = fieldsOf(event);
    if (!id.trim()) return;
    setAsked("id");
    match.mutate({ provider, id: id.trim() });
  };
  const searchAgain = (event: FormEvent<HTMLFormElement>) => {
    const { title = "", year = "" } = fieldsOf(event);
    const number = Number.parseInt(year, 10);
    if (!title.trim()) return;
    setSearch({ title: title.trim(), year: Number.isFinite(number) ? number : null });
  };
  const list = candidates.data?.items ?? [];
  return (
    <>
      {failed && !(asked === "id" && idError) && <Problem error={failed} />}
      <div aria-busy={candidates.isFetching} aria-live="polite">
        {candidates.isPending ? (
          <Spinner />
        ) : candidates.error ? (
          <Problem error={candidates.error} retry={() => void candidates.refetch()} />
        ) : list.length === 0 ? (
          <p className="cand-none">No candidates. Search with another title or year, or enter an id.</p>
        ) : (
          <ol className="cand-list" aria-label="Candidates, best first">
            {list.map((c, i) => {
              const isCurrent = c.provider === "tmdb" && c.id === current;
              const why = reasons(c);
              return (
                <li key={`${c.provider}-${c.id}`} className={isCurrent ? "cand is-current" : "cand"}>
                  <span className="cand-poster">
                    {c.poster ? <img src={c.poster} alt="" loading="lazy" /> : <Icon name="movie" />}
                  </span>
                  <div>
                    <h3 className="cand-title">
                      {c.title}
                      {c.year != null && <span>{c.year}</span>}
                    </h3>
                    <p className="cand-meta">
                      Movie · {providerName(c.provider)} {c.id}
                      {c.original_title && c.original_title !== c.title && ` · ${c.original_title}`}
                    </p>
                    <p className="cand-score">
                      <span className="score-bar" aria-hidden="true">
                        <span style={{ width: `${c.score}%` }} />
                      </span>
                      <span>
                        Score {c.score}
                        <span className="sr-only"> out of 100</span>
                      </span>
                      {i === 0 && !isCurrent && <span className="pill">Best match</span>}
                      {isCurrent && <span className="pill ok">Current match</span>}
                    </p>
                    <ul className="why" aria-label={`Why it scored ${c.score}`}>
                      {why.map(([good, text]) => (
                        <li key={text} className={good ? "for" : "against"}>
                          <Icon name={good ? "check" : "minus"} />
                          <span className="sr-only">{good ? "For: " : "Against: "}</span>
                          {text}
                        </li>
                      ))}
                    </ul>
                  </div>
                  {!isCurrent && (
                    <Button
                      aria-label={`Choose ${candidateName(c)}`}
                      busy={match.isPending && match.variables?.id === c.id && asked === "list" ? "Choosing…" : false}
                      disabled={match.isPending}
                      onClick={() => {
                        setAsked("list");
                        match.mutate({ provider: c.provider, id: c.id, name: candidateName(c) });
                      }}
                    >
                      Choose
                    </Button>
                  )}
                </li>
              );
            })}
          </ol>
        )}
      </div>
      <div className="other-ways">
        <form className="other-way" onSubmit={searchAgain} noValidate>
          <h4>Search again</h4>
          <div className="row">
            <Field label="Title" name="title" defaultValue={search.title} autoComplete="off" className="grow" />
            <Field label="Year (optional)" name="year" defaultValue={search.year ?? ""} inputMode="numeric" autoComplete="off" required={false} className="year" />
            <Button type="submit" icon="search">
              Search
            </Button>
          </div>
        </form>
        <form className="other-way" onSubmit={lookUp} noValidate>
          <h4>Enter an id</h4>
          <div className="row">
            <Field label="Provider">
              {(control) => (
                <select {...control} name="provider" defaultValue="tmdb">
                  <option value="tmdb">TMDB</option>
                  <option value="imdb">IMDb</option>
                </select>
              )}
            </Field>
            <Field
              label="Id"
              name="id"
              autoComplete="off"
              spellCheck={false}
              className="grow"
              hint="From the film's address on the provider's site, like 577922 on TMDB or tt6723592 on IMDb."
              error={asked === "id" ? idError : undefined}
            />
            <Button type="submit" busy={match.isPending && asked === "id" ? "Looking up…" : false}>
              Look up
            </Button>
          </div>
        </form>
      </div>
    </>
  );
}

const fieldLabels: Record<string, string> = {
  title: "Title",
  sort_title: "Sort title",
  original_title: "Original title",
  date: "Release date",
  content_rating: "Rating",
  genres: "Genres",
  tagline: "Tagline",
  summary: "Summary",
};

/** A field's value as its control shows it: genres joined by commas. */
function valueText(value: unknown): string {
  if (Array.isArray(value)) return value.map(String).join(", ");
  return value == null ? "" : String(value);
}

/** What a control's text sets the field to: genres a list, nothing as null. */
function valueOf(field: string, text: string): string[] | string | null {
  if (field === "genres") {
    return text
      .split(",")
      .map((genre) => genre.trim())
      .filter(Boolean);
  }
  return text.trim() === "" ? null : text.trim();
}

/** "Nov 24, 2026", from milliseconds since 1970. */
function shortDay(ms: number): string {
  return new Intl.DateTimeFormat("en", { dateStyle: "medium" }).format(new Date(ms));
}

/**
 * Edit details: each field saved as it's left, becoming the owner's and
 * staying through refreshes; the value an edit replaced is kept, and one
 * press goes back to it.
 */
function EditBody({ work, onClose }: { work: WorkDetail; onClose: () => void }) {
  const client = useQueryClient();
  const key = ["fields", work.id];
  const fields = useQuery({
    queryKey: key,
    queryFn: () => call(api.GET("/api/v1/works/{id}/fields", { params: { path: { id: work.id } } })),
    staleTime: 0,
  });
  const [said, setSaid] = useState("Changes save as you make them.");
  const [errors, setErrors] = useState<Record<string, string>>({});
  const change = useMutation({
    mutationFn: (body: { field: string; set?: unknown; revert?: true }) =>
      call(
        api.PATCH("/api/v1/works/{id}/fields", {
          params: { path: { id: work.id } },
          body: (body.revert ? { revert: [body.field] } : { set: { [body.field]: body.set } }) as components["schemas"]["FieldsChange"],
        }),
      ),
    onSuccess: (answer: WorkFields, body) => {
      client.setQueryData(key, answer);
      void client.invalidateQueries({ queryKey: ["work", work.id] });
      const label = fieldLabels[body.field] ?? body.field;
      setSaid(body.revert ? `${label} went back to the value it replaced.` : `Saved ${label.toLowerCase()}.`);
      setErrors(({ [body.field]: _, ...rest }) => rest);
    },
    onError: (error, body) => {
      const why = error instanceof Failure ? (Object.values(error.fields)[0] ?? error.message) : error.message;
      setErrors((now) => ({ ...now, [body.field]: why }));
      setSaid("");
    },
  });
  if (fields.error && !fields.data) return <Problem error={fields.error} retry={() => void fields.refetch()} />;
  if (!fields.data) return <Spinner />;
  const provider = fields.data.provider;
  return (
    <>
      <form className="meta-form" noValidate onSubmit={(event) => event.preventDefault()}>
        {fields.data.fields.map((info) => (
          <FieldRow
            // A value the server answered with starts the field afresh.
            key={`${info.field}:${JSON.stringify(info.value)}:${info.source}`}
            info={info}
            provider={provider}
            error={errors[info.field]}
            onSave={(value) => change.mutate({ field: info.field, set: value })}
            onRevert={() => change.mutate({ field: info.field, revert: true })}
          />
        ))}
      </form>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted" aria-live="polite">
          {said}
        </p>
        <Button kind="primary" onClick={onClose}>
          Done
        </Button>
      </div>
    </>
  );
}

function FieldRow(props: { info: FieldInfo; provider?: string | null; error?: string; onSave: (value: unknown) => void; onRevert: () => void }) {
  const { info, provider } = props;
  const id = useId();
  const shown = valueText(info.value);
  const [draft, setDraft] = useState(shown);
  const label = fieldLabels[info.field] ?? info.field;
  const save = () => {
    const value = valueOf(info.field, draft);
    if (valueText(value) !== shown) props.onSave(value);
  };
  const replaced = info.replaced;
  const from = replaced ? sourceName(replaced.source, provider) : null;
  const control = {
    id,
    value: draft,
    "aria-describedby": `${id}-source${props.error ? ` ${id}-error` : ""}`,
    "aria-invalid": props.error ? (true as const) : undefined,
    className: controlClass,
    onChange: (event: { target: { value: string } }) => setDraft(event.target.value),
    onBlur: save,
  };
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {label}
      </label>
      {info.field === "summary" ? (
        <textarea {...control} rows={5} dir="auto" />
      ) : (
        <input
          {...control}
          type={info.field === "date" ? "date" : "text"}
          dir="auto"
          onKeyDown={(event) => {
            if (event.key === "Enter") save();
          }}
        />
      )}
      {props.error && (
        <span id={`${id}-error`} className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {props.error}
        </span>
      )}
      <p id={`${id}-source`} className={info.source === "owner" ? "source is-override" : "source"}>
        {info.source === "owner" ? (
          <>
            <Icon name="pencil" />
            <span>
              Your edit{replaced?.on ? `, ${shortDay(replaced.on)}` : ""}.
              {replaced && from && ` It replaced the value from ${from}: “${valueText(replaced.value) || "nothing"}”.`}
            </span>
            {replaced && (
              <Button kind="quiet" onClick={props.onRevert}>
                {replaced.source === "provider" ? `Use ${providerName(provider)}'s` : "Go back to it"}
              </Button>
            )}
          </>
        ) : (
          <span>{shown ? `From ${sourceName(info.source, provider)}` : "Not set"}</span>
        )}
      </p>
    </div>
  );
}

/** A picture's label: "TMDB · English", "The file · No text". */
function pictureLabel(option: components["schemas"]["ArtworkOptionInfo"], provider: string): string {
  // A choice whose picture the work no longer lists.
  if (option.source === "owner") return "Your choice";
  const from = sourceName(option.source, provider);
  const named = from.charAt(0).toUpperCase() + from.slice(1);
  return `${named} · ${option.language ? languageName(option.language) : "No text"}`;
}

/**
 * Choose artwork: the poster and backdrop, each a grid of what the work
 * has, by language where the provider says, with the automatic choice
 * first. A choice saves at once.
 */
function ArtworkBody({ work, onClose }: { work: WorkDetail; onClose: () => void }) {
  const client = useQueryClient();
  const art = useQuery({
    queryKey: ["artwork", work.id],
    queryFn: () => call(api.GET("/api/v1/works/{id}/artwork", { params: { path: { id: work.id } } })),
    staleTime: 0,
  });
  const [tab, setTab] = useState("poster");
  const [said, setSaid] = useState("");
  const ids = useId();
  const provider = work.ids.find((id) => id.provider === "tmdb") ? "tmdb" : "provider";
  const choose = useMutation({
    mutationFn: (to: { kind: string; option: string | null }) =>
      call(api.PUT("/api/v1/works/{id}/artwork/{kind}", { params: { path: { id: work.id, kind: to.kind } }, body: { option: to.option } })),
    onSuccess: (_, to) => {
      void art.refetch();
      void client.invalidateQueries({ queryKey: ["work", work.id] });
      const kind = to.kind === "poster" ? "Poster" : "Backdrop";
      setSaid(to.option ? `${kind} chosen.` : `${kind} left to Bosh.`);
    },
    onError: (error) => setSaid(error.message),
  });
  if (art.error && !art.data) return <Problem error={art.error} retry={() => void art.refetch()} />;
  if (!art.data) return <Spinner />;
  const kinds = art.data.kinds;
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const at = kinds.findIndex((k) => k.kind === tab);
    const by = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    if (!by) return;
    event.preventDefault();
    const next = kinds[(at + by + kinds.length) % kinds.length];
    if (!next) return;
    setTab(next.kind);
    document.getElementById(`${ids}-tab-${next.kind}`)?.focus();
  };
  return (
    <>
      <div className="art-tabs" role="tablist" aria-label="Kind of picture" onKeyDown={move}>
        {kinds.map((k) => (
          <button
            key={k.kind}
            type="button"
            role="tab"
            id={`${ids}-tab-${k.kind}`}
            aria-selected={tab === k.kind}
            aria-controls={`${ids}-panel-${k.kind}`}
            tabIndex={tab === k.kind ? 0 : -1}
            onClick={() => setTab(k.kind)}
          >
            {k.kind === "poster" ? "Poster" : "Backdrop"}
          </button>
        ))}
      </div>
      {kinds.map((k) => (
        <div key={k.kind} role="tabpanel" id={`${ids}-panel-${k.kind}`} aria-labelledby={`${ids}-tab-${k.kind}`} hidden={tab !== k.kind}>
          <ArtGrid kind={k} provider={provider} busy={choose.isPending} onChoose={(option) => choose.mutate({ kind: k.kind, option })} />
        </div>
      ))}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted" aria-live="polite">
          {said}
        </p>
        <Button kind="primary" onClick={onClose}>
          Done
        </Button>
      </div>
    </>
  );
}

function ArtGrid({ kind, provider, busy, onChoose }: { kind: ArtworkKind; provider: string; busy: boolean; onChoose: (option: string | null) => void }) {
  const name = useId();
  const label = kind.kind === "poster" ? "Poster" : "Backdrop";
  return (
    <fieldset className={`art-grid art-${kind.kind}`} disabled={busy}>
      <legend className="sr-only">{label}</legend>
      <label className="art-opt">
        <input type="radio" name={name} checked={!kind.by_owner} onChange={() => onChoose(null)} />
        <span className="art-auto">
          <Icon name="refresh" />
        </span>
        <span>
          <strong>Automatic choice</strong>
          <small>Bosh chooses, and keeps it up to date</small>
        </span>
      </label>
      {kind.options.map((option) => (
        <label key={option.id} className="art-opt">
          <input
            type="radio"
            name={name}
            checked={kind.by_owner && option.chosen}
            onChange={() => onChoose(option.id)}
            aria-label={`${pictureLabel(option, provider)}${option.width && option.height ? `, ${option.width} × ${option.height}` : ""}`}
          />
          <img src={option.address} alt="" loading="lazy" />
          <span>
            <strong>{pictureLabel(option, provider)}</strong>
            <small>
              {[option.width && option.height ? `${option.width} × ${option.height}` : null, !kind.by_owner && option.chosen ? "Shown now" : null]
                .filter(Boolean)
                .join(" · ")}
            </small>
          </span>
        </label>
      ))}
      {kind.options.length === 0 && <p className="text-sm text-muted">No {label.toLowerCase()}s yet.</p>}
    </fieldset>
  );
}
