import { Follow } from "./Follow";
// A work's page (specs/web.md#a-works-page, DESIGN.md#hero-and-banner):
// led by its backdrop with the way back to its library and no poster, its
// logo or title and facts on the hero's night (and on a wide screen the
// story, Play or Resume with the place and the playback line too), then
// who directed it and the side facts, then Cast & crew. The playback
// line says what will play here and opens How it plays: the copy, the
// audio and the subtitles, chosen before playing. More marks it watched or
// unwatched, for everyone, said under the actions with Undo;
// administrators find their tools there too (fix the match, edit details,
// choose artwork, scan its folder) and each copy's files folded at the
// foot. My List and the profile's rating sit between Play and More.
import { Sheet, WorkHero } from "./workHero";
import { PartOf } from "./boxSets/BoxSets";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Fragment, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, useLocation, useParams } from "react-router";
import { InCollections, useWorkListItems } from "./collections/WorkItems";
import { bylines, CastRow, Details, FactsLine, facts, MoreLikeThis, pictureAndSound, sharedFacts } from "./aboutWork";
import { api, call, type CopyInfo, Failure, isAdmin, type WorkDetail, workQuery } from "./api";
import type { components } from "./schema";
import { folderOf, useFolders, type Folder } from "./folders";
import { useWaiting } from "./waiting";
import {
  andList,
  audioLabel,
  count,
  decimal,
  duration,
  isHdr,
  longDate,
  percent,
  rangeName,
  resolution,
  size,
  timeLeft,
} from "./format";
import { useFocusNearby } from "./focusNearby";
import { ForgetFiles, useUnplayable } from "./forgetFiles";
import { Announcer, useSay } from "./settings/common";
import { t } from "./i18n";
import { NothingHere } from "./nothingHere";
import { FromTheStart, PlayButton, WhyBelow, whyNot } from "./play";
import { QueueMenuItems, useQueueTarget } from "./queue/QueueMenuItems";
import { useSetCurrentLibrary } from "./shell";
import { subtitleLabel } from "./subtitles";
import {
  BareButton,
  Button,
  Icon,
  MenuButton,
  Notice,
  Problem,
  Skeleton,
  Spinner,
  Stale,
  UndoNote,
  useMediaQuery,
  usePageTitle,
  PHONE,
  type Note,
  type NoticeTone,
} from "./ui";
import { markWatched, noteMark, type WatchedChange, type WatchedState } from "./watchState";
import { episodePath } from "./shows/episodes";
import { ShowPage } from "./shows/ShowPage";
import { ListButton, RatingButton } from "./myList/actions";
import { FilmDownload } from "./downloads/Control";
import { loadAhead } from "./ahead";
import { useMe } from "./requests/data";
import { useRetryPreviews } from "./retryPreviews";
export { useMe };
import { useFilmRequest } from "./requests/WorkRequest";
import { WorkManageItems, WorkManageDialog, type WorkDialog } from "./workManage";
import "./work.css";

export function WorkPage() {
  const { id = "", season, episode } = useParams();
  return <Work key={id} id={id} season={season} episode={episode} />;
}

/**
 * A work's page at its address: a show's page, opened on a season or with
 * an episode's row open (`/works/{show}/season-5/episode-4`); an episode,
 * which has no page of its own, is its row on its show's.
 */
function Work({ id, season, episode }: { id: string; season?: string; episode?: string }) {
  const work = useQuery(workQuery(id));
  usePageTitle(work.data?.title);
  useSetCurrentLibrary(work.data?.library?.id ?? null);
  // Play is what's pressed next: the player's code, loaded once the page is idle.
  usePlayerAhead(work.data !== undefined);
  // One it doesn't see answers as one that doesn't exist.
  if (work.error instanceof Failure && work.error.status === 404) return <NothingHere />;
  // A failure after it's shown leaves it shown, and says so above.
  if (work.error && !work.data) return <Problem error={work.error} retry={() => void work.refetch()} />;
  if (!work.data) {
    return (
      <div className="title" aria-busy="true">
        <Skeleton className="film-banner" />
      </div>
    );
  }
  const place = work.data.show;
  if (work.data.kind === "episode" && place) {
    return <Navigate to={episodePath(place.id, place.season ?? 1, place.number)} replace />;
  }
  return (
    <>
      <Stale className="mb-4" error={work.isRefetchError ? work.error : null} retry={() => void work.refetch()} />
      {work.data.kind === "show" ? (
        <ShowPage work={work.data} season={season} episode={episode} />
      ) : (
        <Loaded work={work.data} />
      )}
    </>
  );
}

/** Loads the player's code ahead once `ready`, when the browser is idle (ahead.ts). */
function usePlayerAhead(ready: boolean) {
  useEffect(() => {
    if (!ready) return;
    if (typeof requestIdleCallback === "function") {
      const asked = requestIdleCallback(() => loadAhead("player"), { timeout: 3000 });
      return () => cancelIdleCallback(asked);
    }
    const asked = setTimeout(() => loadAhead("player"), 1000);
    return () => clearTimeout(asked);
  }, [ready]);
}

function Loaded({ work }: { work: WorkDetail }) {
  const { t } = useTranslation(["work", "common"]);
  const me = useMe();
  const admin = isAdmin(me);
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
  const shown = shownCopy(work.copies, chosen.copy);
  // A track is its copy's: asking for one names the copy too. Subtitles
  // off are off in any copy, and leave the server to choose it.
  const pinned = chosen.copy !== "best" || chosen.audio !== undefined || typeof chosen.subtitles === "number";
  const choice = {
    ...(pinned && shown ? { copy: shown.id } : {}),
    ...(chosen.audio !== undefined ? { audio: chosen.audio } : {}),
    ...(chosen.subtitles !== undefined ? { subtitles: chosen.subtitles } : {}),
  };
  const plays = { work: work.id, title: work.title, available: work.available, choice };
  const folders = useFolders(admin);
  const wide = !useMediaQuery(PHONE);
  // A film with no copy here: Request, or its state, in Play's place.
  const asked = useFilmRequest(work, me);
  const actions = (
    <>
      {flash && (
        <Notice tone={flash.tone} alert={flash.tone === "problem"} title={flash.title} className="page-flash" />
      )}
      <ActionRow hero={wide}>
        {asked.lead ?? <PlayButton {...plays} resume={work.resume} />}
        {work.resume && <FromTheStart {...plays} label={t("fromStartOf", { title: work.title })} />}
        <RowBreak />
        {work.listable && <ListButton work={work} onProblem={(title) => setFlash({ tone: "problem", title })} />}
        {asked.remove}
        {work.kind !== "show" && <FilmDownload work={work} />}
        <RatingButton work={work} onProblem={(title) => setFlash({ tone: "problem", title })} />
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
        <UndoNote className="work-note" note={note} />
      </ActionRow>
    </>
  );
  const sound = pictureAndSound(work.formats);
  return (
    <article className="title">
      <WorkHero
        work={work}
        wide={wide}
        facts={
          <FactsLine
            year={work.year}
            length={work.duration_ms ? duration(work.duration_ms) : null}
            note={admin && waiting ? t("namedFromFile") : null}
            rating={work.content_rating}
            genres={work.genres}
            watched={work.watched}
          />
        }
        actions={actions}
      />
      <Sheet
        notice={unidentified && known !== undefined && <Unmatched work={work} waiting={waiting} />}
        story={wide ? null : work.summary}
      />
      <Details
        work={work}
        tagline={work.tagline}
        bylines={bylines(work, "movie")}
        facts={[
          ...facts(!!work.date && { term: t("released"), value: longDate(work.date) }),
          ...sharedFacts(work, "movie"),
          ...facts(
            !!sound && { term: t("about.pictureAndSound"), value: sound, wide: true },
            work.watched && { term: t("about.watchStatus"), value: t("watched") },
          ),
        ]}
      />
      {work.kind === "movie" && <PartOf work={work.id} />}
      <CastRow work={work} kind="movie" />
      <MoreLikeThis work={work} />
      <InCollections work={work.id} libraryKind={work.library?.kind} />
      {admin && work.copies.some((c) => (c.files ?? []).length > 0) && (
        <CopiesAndFiles work={work.id} copies={work.copies} />
      )}
    </article>
  );
}

/** A work's kind in a sentence: "movie", "show". */
function kindWord(kind: string): string {
  return kind === "show" ? t("work:kinds.show") : kind === "movie" ? t("work:kinds.movie") : t("work:kinds.video");
}

/**
 * A work titled as its files' names say (mockups/web/states.js, the
 * placeholder page). Waiting in Needs a match, an administrator is told
 * it isn't matched and where to choose; otherwise, and to anyone else,
 * its details are on the way. That it plays is said only when it does.
 */
export function Unmatched({ work, waiting }: { work: WorkDetail; waiting: boolean }) {
  const { t } = useTranslation("work");
  const what = kindWord(work.kind);
  if (!waiting) {
    return (
      <Notice tone="trouble" icon="scan" live={false} title={t("unmatched.onTheWay")} className="page-flash">
        <p>
          {t("unmatched.fetching", { what })}
          {work.available && ` ${t("unmatched.playsAlready")}`}
        </p>
      </Notice>
    );
  }
  // A show's notice ends in one sentence, linked (DESIGN.md#a-shows-seasons-and-episodes,
  // "A show waiting for its match"; the mockup's #show/nm-severance).
  if (work.kind === "show") {
    return (
      <Notice tone="trouble" icon="match" live={false} title={t("unmatched.notMatched")} className="page-flash">
        <p>
          {t("unmatched.fromFolder", { what })}
          {work.available && ` ${t("unmatched.playsLikeAny")}`}{" "}
          <Trans
            t={t}
            i18nKey="unmatched.chooseHere"
            components={{
              page: <Link className="tap-line underline underline-offset-2" to="/settings/libraries/match" />,
            }}
          />
        </p>
      </Notice>
    );
  }
  return (
    <Notice
      tone="trouble"
      icon="match"
      live={false}
      title={t("unmatched.notMatched")}
      className="page-flash"
      action={<Link to="/settings/libraries/match">{t("unmatched.seeIt")}</Link>}
    >
      <p>
        {t("unmatched.fromFile", { what })}
        {work.available && ` ${t("unmatched.playsLikeAny")}`}
        {` ${t("unmatched.chooseFromMore")}`}
      </p>
    </Notice>
  );
}

/**
 * Play and its actions. In the hero the row never half wraps: when the
 * quiet actions can't all sit beside Play (and From the start), they take
 * a row of their own under it, after the `RowBreak`.
 */
export function ActionRow({ hero, children }: { hero: boolean; children: ReactNode }) {
  const row = useRef<HTMLDivElement>(null);
  const [split, setSplit] = useState(false);
  useLayoutEffect(() => {
    const element = row.current;
    if (!hero) return setSplit(false);
    if (!element || typeof ResizeObserver === "undefined") return;
    const measure = () => {
      // Measured as one row: the class comes off, and goes back on (as the
      // state says it) if the quiet actions wrap below Play.
      element.classList.remove("two-rows");
      const brk = element.querySelector(":scope > .row-break");
      const lead = brk?.previousElementSibling;
      // With nothing before the break (a show caught up), nothing to wrap below.
      if (!(lead instanceof HTMLElement)) return setSplit(false);
      const quiet: HTMLElement[] = [];
      for (let next = brk?.nextElementSibling; next; next = next.nextElementSibling) {
        if (next.matches(".play-line, .work-note, .next-note, .below-actions")) break;
        if (next instanceof HTMLElement && next.offsetParent) quiet.push(next);
      }
      // From the start shows on a TV only: Play leads without it.
      const first = lead.offsetParent ? lead : element.firstElementChild;
      const bottom = first?.getBoundingClientRect().bottom ?? 0;
      const wraps = quiet.some((q) => q.getBoundingClientRect().top >= bottom - 2);
      element.classList.toggle("two-rows", wraps);
      setSplit(wraps);
    };
    measure();
    void document.fonts?.ready.then(measure);
    // The row's width and each action's (Play becoming Resume, a label
    // changing); splitting changes only the row's height, so its own
    // height changing is passed over.
    let width = -1;
    const watch = new ResizeObserver((entries) => {
      let resized = false;
      for (const entry of entries) {
        if (entry.target !== element) resized = true;
        else if (entry.contentRect.width !== width) {
          width = entry.contentRect.width;
          resized = true;
        }
      }
      if (resized) measure();
    });
    const observe = () => {
      watch.disconnect();
      watch.observe(element);
      for (const child of element.children) if (!child.matches(".row-break")) watch.observe(child);
    };
    observe();
    // An action coming or going (From the start, a note) is measured too.
    const changes = new MutationObserver(() => {
      observe();
      measure();
    });
    changes.observe(element, { childList: true });
    return () => {
      watch.disconnect();
      changes.disconnect();
    };
  }, [hero]);
  return (
    <div ref={row} data-start-row="" className={split ? "sheet-actions two-rows" : "sheet-actions"}>
      <WhyBelow>{children}</WhyBelow>
    </div>
  );
}

/** Where the action row breaks when its quiet actions take a row of their own. */
export function RowBreak() {
  return <span className="row-break" aria-hidden="true" />;
}

/** What the person chose in How it plays; left out, the server's choice. */
export interface Chosen {
  /** A copy's id, or the server choosing for each device. */
  copy: string;
  audio?: number;
  /** A track, or null for none. */
  subtitles?: number | null;
}

/** The copy whose tracks are offered: the one chosen, else the first that plays now, else the first. */
export function shownCopy(copies: CopyInfo[], chosen: string): CopyInfo | undefined {
  return copies.find((c) => c.id === chosen) ?? copies.find((c) => c.available) ?? copies[0];
}

/** A copy in a watcher's words: "4K · Director's Cut". */
function copyName(copy: CopyInfo, editions: boolean): string {
  return [resolution(copy.width, copy.height) ?? t("work:notYetRead"), editions ? copy.edition : null]
    .filter(Boolean)
    .join(" · ");
}

/** What a copy is like, in a watcher's words: "Best picture, in HDR", "Plays on every device". */
function plainNote(copy: CopyInfo): string | null {
  if (resolution(copy.width, copy.height) === "4K")
    return isHdr(copy.dynamic_range) ? t("work:copies.bestHdr") : t("work:copies.best");
  // Until it's read, what it's like isn't known.
  if (!copy.dynamic_range) return null;
  return isHdr(copy.dynamic_range) ? "HDR" : t("work:copies.everyDevice");
}

/**
 * Copies that can't play in the playback line: "4K offline", "4K, 1080p
 * and 720p offline", "another copy offline", "1080p missing"; with their
 * editions where they differ. Those offline, then those missing.
 */
function offlineList(copies: CopyInfo[], editions: boolean): string | null {
  const words = [
    unplayableWords(
      copies.filter((c) => c.unavailable !== "missing"),
      editions,
      "work:copies.othersOffline",
      "work:copies.offline",
    ),
    unplayableWords(
      copies.filter((c) => c.unavailable === "missing"),
      editions,
      "work:copies.othersMissing",
      "work:copies.missing",
    ),
  ].filter(Boolean);
  return words.length > 0 ? words.join("; ") : null;
}

function unplayableWords(
  copies: CopyInfo[],
  editions: boolean,
  others: "work:copies.othersOffline" | "work:copies.othersMissing",
  named: "work:copies.offline" | "work:copies.missing",
): string | null {
  if (copies.length === 0) return null;
  if (copies.some((c) => resolution(c.width, c.height) === null)) return t(others, { count: copies.length });
  // Two copies named alike are named once.
  const names = [...new Set(copies.map((c) => copyName(c, editions)))];
  return t(named, { copies: andList(names) });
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
    return [
      ...(plain ? [{ text: plain }] : []),
      ...(copy.available
        ? []
        : [{ text: copy.unavailable === "missing" ? t("work:copies.gone") : t("work:copies.unreachable"), off: true }]),
    ];
  }
  const audio = copy.audio_tracks.find((track) => track.id === copy.audio) ?? copy.audio_tracks[0];
  const range = copy.dynamic_range ? rangeName(copy.dynamic_range) : t("work:notYetRead");
  const { bytes, files } = copyBytes(copy);
  const bytesWords = files > 0 ? size(bytes) : null;
  // A folder may be longer than the column: it breaks after its slashes.
  const place = (bytesWords || where) && (
    <>
      {bytesWords}
      {bytesWords && where && " · "}
      {where && <BrokenPath path={where} />}
    </>
  );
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
              <b className="off">
                {copy.unavailable === "missing" ? t("work:copies.missingMark") : t("work:copies.offlineMark")}
              </b>
            </>
          )}
        </>
      ),
    },
  ];
}

/** What the playback line says when no copy plays, by why not. */
const everyCopyWords = {
  missing: "plays.everyCopyMissing",
  offline: "plays.everyCopyOffline",
  mixed: "plays.noCopyPlays",
} as const;

/**
 * The playback line (DESIGN.md#hero-and-banner): "1080p · English 5.1 ·
 * Subtitles off", opening How it plays below it.
 */
export function PlaybackLine(props: {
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
  const { t } = useTranslation("work");
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const copy = shownCopy(work.copies, chosen.copy);
  const [said, setSaid] = useState("");
  const ids = { copy: useId(), audio: useId(), subtitles: useId() };
  if (!copy) return null;
  const audioId = chosen.audio ?? copy.audio ?? null;
  const audio = copy.audio_tracks.find((track) => track.id === audioId);
  // The server's subtitles go with the audio it plays unasked; with other
  // audio, it chooses them again as it plays, so none is claimed here.
  const otherAudio = chosen.audio !== undefined && chosen.audio !== copy.audio;
  const subtitlesId =
    chosen.subtitles !== undefined ? chosen.subtitles : otherAudio ? undefined : (copy.subtitles ?? null);
  const subtitles = copy.subtitle_tracks.find((track) => track.id === subtitlesId);
  const subtitlesWords =
    subtitlesId === undefined
      ? t("plays.subtitlesAsUsual")
      : subtitles
        ? t("plays.subtitlesOf", { track: subtitleLabel(subtitles) })
        : t("plays.subtitlesOff");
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
      ? t(everyCopyWords[whyNot(work.copies)])
      : !copy.available
        ? [copy.unavailable === "missing" ? t("plays.missing") : t("plays.offline"), others].filter(Boolean).join("; ")
        : others;
  const line: ReactNode[] = [
    quality || offlineWords ? (
      <Fragment key="copy">
        {quality}
        {quality && offlineWords && " "}
        {offlineWords && <span className="off">{`(${offlineWords})`}</span>}
      </Fragment>
    ) : null,
    // The menu says which track is the original; the line says what plays.
    audio ? audioLabel(audio, { original: false }) : null,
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
      <p className="sr-only" role="status">
        {said}
      </p>
      <MenuButton
        open={open}
        onOpenChange={setOpen}
        trigger={trigger}
        buttonClassName="play-settings"
        button={
          <>
            <Icon name="sliders" />
            <span>
              {line.length > 0
                ? line.map((part, i) => (
                    <Fragment key={i}>
                      {i > 0 && " · "}
                      {part}
                    </Fragment>
                  ))
                : t("plays.title")}
            </span>
            <Icon name="down" />
          </>
        }
        label={t("plays.title")}
        title={t("plays.title")}
        menuClassName="settings-menu"
      >
        <div className="ps-groups">
          {work.copies.length > 1 && (
            <fieldset>
              <legend>{t("plays.copy")}</legend>
              <Choice
                name={ids.copy}
                checked={plays === "best"}
                label={t("plays.bestForEach")}
                note={t("plays.bestNote")}
                onChoose={() => choose({ copy: "best" }, t("plays.copyBestSaid"))}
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
                  onChoose={() => choose({ copy: c.id }, t("plays.copySaid", { copy: copyName(c, editions) }))}
                />
              ))}
            </fieldset>
          )}
          {copy.audio_tracks.length > 0 && (
            <fieldset>
              <legend>{t("plays.audio")}</legend>
              {copy.audio_tracks.map((track) => (
                <Choice
                  key={track.id}
                  name={ids.audio}
                  checked={track.id === audioId}
                  label={audioLabel(track)}
                  onChoose={() =>
                    choose({ ...chosen, audio: track.id }, t("plays.audioSaid", { track: audioLabel(track) }))
                  }
                />
              ))}
            </fieldset>
          )}
          {copy.subtitle_tracks.length > 0 && (
            <fieldset>
              <legend>{t("plays.subtitles")}</legend>
              <Choice
                name={ids.subtitles}
                checked={subtitlesId === null}
                label={t("plays.off")}
                onChoose={() => choose({ ...chosen, subtitles: null }, t("plays.subtitlesOff"))}
              />
              {copy.subtitle_tracks.map((track) => (
                <Choice
                  key={track.id}
                  name={ids.subtitles}
                  checked={track.id === subtitlesId}
                  label={subtitleLabel(track)}
                  onChoose={() =>
                    choose(
                      { ...chosen, subtitles: track.id },
                      t("plays.subtitlesSaid", { track: subtitleLabel(track) }),
                    )
                  }
                />
              ))}
            </fieldset>
          )}
        </div>
        {copy.subtitle_tracks.length > 0 && (
          <p className="picker-note">{work.kind === "show" ? t("plays.remembersShow") : t("plays.remembersMovie")}</p>
        )}
      </MenuButton>
    </div>
  );
}

/** A radio row in How it plays. */
function Choice(props: {
  name: string;
  checked: boolean;
  disabled?: boolean;
  label: string;
  note?: string | null;
  notes?: NoteLine[];
  onChoose: () => void;
}) {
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

/** A path, broken after its separators where it doesn't fit; a part longer than a line breaks anywhere. */
export function BrokenPath({ path, className }: { path: string; className?: string }) {
  return (
    <span className={className ? `broken-path ${className}` : "broken-path"}>
      {path
        .match(/[^\\/]*[\\/]?/g)
        ?.filter(Boolean)
        .map((part, i) => (
          <Fragment key={i}>
            {part}
            <wbr />
          </Fragment>
        ))}
    </span>
  );
}

/** What an administrator's action did, said on the page. */
export interface Flash {
  tone: NoticeTone;
  title: string;
}

/* ---- Copies and files ---- */

/** A file's video in a line: "hevc · 3840 × 1600 · 52.1 Mbps". */
function videoLine(file: components["schemas"]["FileInfo"]): string {
  const rate = file.bit_rate ? t("common:size.mbps", { n: decimal(file.bit_rate / 1_000_000, 1) }) : null;
  const frame = file.width && file.height ? `${file.width} × ${file.height}` : null;
  return [file.video_codec, frame, rate].filter(Boolean).join(" · ") || t("work:notYetRead");
}

/**
 * Each copy's files, as they were read (DESIGN.md#hero-and-banner): for
 * administrators, folded away at the foot, as what's looked up now and
 * then rather than what the page is for.
 */
export function CopiesAndFiles({ work, copies }: { work: string; copies: CopyInfo[] }) {
  const { t } = useTranslation("work");
  const heading = useId();
  const previews = useQuery(copyPreviewsQuery(work));
  return (
    <Announcer>
      <section className="adm-files" aria-labelledby={heading}>
        <details className="files-fold">
          <summary>
            <h2 id={heading}>
              <Trans t={t} i18nKey="files.title" components={{ pill: <span className="pill" /> }} />
            </h2>
            <Icon name="down" />
          </summary>
          <p className="files-sub">{t("files.sub")}</p>
          <ul className="copy-files">
            {copies.map((copy) => {
              const files = copy.files ?? [];
              const { bytes, files: distinct } = copyBytes(copy);
              const title = [
                copy.edition,
                resolution(copy.width, copy.height) ?? t("notYetRead"),
                copy.dynamic_range ? rangeName(copy.dynamic_range) : null,
              ]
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
                          {size(bytes)} · {t("files.count", { count: distinct })}
                        </small>
                      </span>
                      <span className={copy.available ? "pill ok" : "pill bad"}>
                        {copy.available
                          ? t("files.online")
                          : copy.unavailable === "missing"
                            ? t("files.missing")
                            : t("files.offline")}
                      </span>
                    </summary>
                    <dl className="probe">
                      {files.map((file, i) => (
                        // Parts, in the order it plays them: one file may be two.
                        <Fragment key={i}>
                          <div>
                            <dt>{files.length > 1 ? t("files.part", { n: i + 1 }) : t("files.file")}</dt>
                            <dd className="path">
                              {file.path}
                              {!file.available &&
                                ` ${file.unavailable === "missing" ? t("files.gone") : t("files.unreachable")}`}
                            </dd>
                          </div>
                          <div>
                            <dt>{t("files.container")}</dt>
                            <dd>{file.container ?? t("notYetRead")}</dd>
                          </div>
                          <div>
                            <dt>{t("files.video")}</dt>
                            <dd>{videoLine(file)}</dd>
                          </div>
                          {files.length > 1 && (
                            <div>
                              <dt>{t("files.size")}</dt>
                              <dd>{size(file.size)}</dd>
                            </div>
                          )}
                        </Fragment>
                      ))}
                      <div>
                        <dt>{t("files.audio")}</dt>
                        <dd>
                          {copy.audio_tracks.length > 0 ? (
                            <ul>
                              {copy.audio_tracks.map((track) => (
                                <li key={track.id}>{audioLabel(track)}</li>
                              ))}
                            </ul>
                          ) : (
                            t("files.none")
                          )}
                        </dd>
                      </div>
                      <div>
                        <dt>{t("files.subtitles")}</dt>
                        <dd>
                          {copy.subtitle_tracks.length > 0 ? (
                            <ul>
                              {copy.subtitle_tracks.map((track) => (
                                <li key={track.id}>{subtitleLabel(track)}</li>
                              ))}
                            </ul>
                          ) : (
                            t("files.none")
                          )}
                        </dd>
                      </div>
                      <div>
                        <dt>{distinct > 1 ? t("files.totalSize") : t("files.size")}</dt>
                        <dd>{size(bytes)}</dd>
                      </div>
                      {previewsOf(copy.id) && (
                        <div>
                          <dt>{t("files.previews")}</dt>
                          <dd className="cf-previews">
                            <CopyPreviews work={work} state={previewsOf(copy.id)!} />
                          </dd>
                        </div>
                      )}
                    </dl>
                  </details>
                </li>
              );
            })}
          </ul>
        </details>
      </section>
    </Announcer>
  );

  function previewsOf(copy: string): CopyPreviewsView | undefined {
    return previews.data?.items.find((p) => p.copy === copy);
  }
}

type CopyPreviewsView = components["schemas"]["CopyPreviewsView"];

/** Why a copy's seek previews couldn't be made, as Activity → Tasks says it, but going on from "Couldn't be made:". */
function previewsReason(reason: string): string {
  switch (reason) {
    case "unreadable":
      return t("work:files.reasons.unreadable");
    case "refused":
      return t("work:files.reasons.refused");
    case "answer_unreadable":
      return t("work:files.reasons.answerUnreadable");
    case "transcoder_refused":
      return t("work:files.reasons.transcoderRefused");
    default:
      return t("work:files.reasons.other");
  }
}

/** While a copy's seek previews are being made or wait in line, how often it asks how they're going. */
const PREVIEWS_AGAIN_MS = 2_000;
/** How long what came of Try again is "just now". */
const JUST_NOW_MS = 15 * 60_000;

/** Each copy's seek previews, for administrators (DESIGN.md#hero-and-banner). */
function copyPreviewsQuery(work: string) {
  return {
    queryKey: ["work", work, "previews"],
    queryFn: () => call(api.GET("/api/v1/works/{id}/previews", { params: { path: { id: work } } })),
    refetchInterval: (query: { state: { data?: { items: CopyPreviewsView[] } } }) =>
      query.state.data?.items.some((p) => p.state === "making" || p.state === "waiting") ? PREVIEWS_AGAIN_MS : false,
  };
}

/**
 * A copy's seek previews in a line: made, being made and how far, in line,
 * couldn't be made with Try again, off for its library, waiting for its
 * folder, or none for a copy that can't have them. Try again keeps it
 * marked until it ends, and says what came of it.
 */
function CopyPreviews({ work, state: p }: { work: string; state: CopyPreviewsView }) {
  const { t } = useTranslation("work");
  const say = useSay();
  const client = useQueryClient();
  // Asked here: what comes of it is said when it ends.
  const asked = useRef(false);
  const readAgain = () => void client.invalidateQueries({ queryKey: ["work", work, "previews"] });
  const retry = useRetryPreviews(p.file, `${p.state} ${p.ended ?? ""}`, {
    onSuccess: () => {
      asked.current = true;
      say(t("files.previewsTryingSaid"));
      readAgain();
    },
    onError: (error) => {
      say(error.message);
      readAgain();
    },
  });
  const ended = p.state === "made" || p.state === "failed";
  useEffect(() => {
    if (!ended || !asked.current) return;
    asked.current = false;
    say(
      p.state === "made"
        ? t("files.previewsMadeSaid")
        : p.same_way
          ? t("files.previewsAgainSaid")
          : t("files.previewsAgainOtherSaid"),
    );
  }, [ended, p.state, p.same_way, say, t]);
  const justNow = p.ended ? Date.now() - new Date(p.ended).getTime() < JUST_NOW_MS : false;
  const pct = p.progress != null && (
    <>
      {" · "}
      <span className="num">{percent(p.progress)}</span>
    </>
  );
  const why = p.reason ? previewsReason(p.reason) : "";
  const tryAgain = (
    <Button
      kind="quiet"
      className="cf-retry"
      aria-label={t("files.previewsTryAgainLabel")}
      busy={retry.isPending && t("files.previewsTrying")}
      onClick={(event) => {
        // Focus goes to the copy, as the button gives way to how it's going.
        event.currentTarget.closest("details")?.querySelector("summary")?.focus();
        retry.retry();
      }}
    >
      {t("files.previewsTryAgain")}
    </Button>
  );
  const sheets =
    p.sheets != null
      ? {
          sheets: t("files.previewsSheets", { count: p.sheets, shown: count(p.sheets) }),
          size: size(p.bytes ?? 0),
        }
      : null;
  switch (p.state) {
    case "none":
      return (
        <>
          <Icon name="minus" />
          <span>
            {p.several_files
              ? t("files.previewsSeveralFiles")
              : p.strm
                ? t("files.previewsStrm")
                : t("files.previewsRemote")}
          </span>
        </>
      );
    case "off":
      return (
        <span>
          <Trans
            t={t}
            i18nKey="files.previewsOff"
            values={{ name: p.library?.name ?? "" }}
            components={{ change: <Link className="tap-line" to={`/settings/libraries/${p.library?.id ?? ""}`} /> }}
          />
        </span>
      );
    case "offline":
      return <span>{t("files.previewsOffline")}</span>;
    case "made":
      return p.tried_again && justNow ? (
        <>
          <Icon name="check" className="cf-made" />
          <span>{t("files.previewsMadeAgain", sheets ?? { sheets: "", size: "" })}</span>
        </>
      ) : (
        <span>{t("files.previewsMade", sheets ?? { sheets: "", size: "" })}</span>
      );
    case "making":
      return (
        <>
          <Spinner />
          <span>
            {p.tried_again
              ? t("files.previewsMakingAgain")
              : p.opened
                ? t("files.previewsOpened")
                : t("files.previewsMaking")}
            {pct}
          </span>
        </>
      );
    case "waiting":
      return p.tried_again ? (
        <>
          <Spinner />
          <span>{t("files.previewsTrying")}</span>
        </>
      ) : (
        <>
          <Icon name="clock" />
          <span>{t("files.previewsWaiting")}</span>
        </>
      );
    case "later":
      return (
        <>
          <Icon name="clock" />
          <span>{t("files.previewsLater")}</span>
        </>
      );
    case "no_transcoder":
      return <span>{t("files.previewsNoTranscoder")}</span>;
    case "failed":
      return (
        <>
          <span>
            {p.tried_again && p.ended
              ? t(
                  justNow
                    ? p.same_way
                      ? "files.previewsFailedAgainSame"
                      : "files.previewsFailedAgain"
                    : p.same_way
                      ? "files.previewsFailedSame"
                      : "files.previewsFailedOther",
                  { why },
                )
              : t("files.previewsFailed", { why })}
            {retry.error && <> {retry.error.message}</>}
          </span>
          {tryAgain}
        </>
      );
  }
}

/* ---- More ---- */

/** What marking it does, under More's item. */
function markNote(work: WorkDetail): string {
  if (!work.watched) return work.resume ? t("work:mark.takesOff") : t("work:mark.showsSeen");
  const held = work.held;
  const length = held?.duration_ms ?? work.duration_ms;
  if (held && length) return t("work:mark.backToResume", { left: timeLeft(held.position_ms, length) });
  return t("work:mark.notSeenAgain");
}

export function MoreMenu(props: {
  work: WorkDetail;
  admin: boolean;
  onDone: (flash: Flash) => void;
  onMarked: (note: Note | null) => void;
  /**
   * In place of a film's Mark as watched: a show's Mark all as watched,
   * given what closes the menu and puts focus back on More.
   */
  watchItem?: (close: () => void) => ReactNode;
}) {
  const { work, onDone, onMarked } = props;
  const { t } = useTranslation("work");
  const [open, setOpen] = useState(false);
  const [dialog, setDialog] = useState<WorkDialog | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const client = useQueryClient();
  const mark = useMutation({
    mutationFn: ({ body }: { body: WatchedChange; undoing: boolean }) => markWatched(work.id, body),
    onSuccess: (state: WatchedState, { undoing }) => {
      noteMark(client, work.id, state);
      if (undoing) {
        onMarked({ text: t("mark.undone") });
        // The Undo pressed has gone: back to More.
        trigger.current?.focus();
        return;
      }
      const undo = { watched: state.was_watched, restore: state.undo };
      onMarked({
        text: state.watched ? t("mark.watched") : t("mark.unwatched"),
        undo: () => mark.mutate({ body: undo, undoing: true }),
      });
    },
    onError: (error) => {
      onMarked(null);
      onDone({ tone: "problem", title: error.message });
    },
  });
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/works/{id}/scan", { params: { path: { id: work.id } } })),
    onSuccess: () => onDone({ tone: "good", title: t("more.scanning") }),
    onError: (error) => onDone({ tone: "problem", title: error.message }),
  });
  const openDialog = (which: WorkDialog) => {
    setOpen(false);
    setDialog(which);
  };
  const close = () => {
    setDialog(null);
    // Back to More once the dialog has closed: its item has gone with the menu.
    setTimeout(() => trigger.current?.focus(), 0);
  };
  // Play next and Add to queue, while something plays where Play goes: films and episodes only.
  const target = useQueueTarget();
  const queueable = target && (work.kind === "movie" || work.kind === "episode") && work.available;
  const lists = useWorkListItems({ work, admin: props.admin, trigger, menuOpen: open });
  // Its files that can't play, a show's episodes' too, read once More opens: an administrator may forget them.
  const unplayable = useUnplayable(work.id, props.admin && open);
  const cantPlay = unplayable.missing + unplayable.offline;
  const [forgetting, setForgetting] = useState(false);
  useFocusNearby(forgetting, trigger);
  return (
    <div className="more-group">
      <MenuButton
        open={open}
        onOpenChange={setOpen}
        trigger={trigger}
        buttonClassName="sheet-secondary"
        button={
          <>
            <Icon name="more" />
            {t("more.title")}
          </>
        }
        label={t("more.for", { title: work.title })}
        title={t("more.title")}
        menuClassName="more-menu"
      >
        {queueable && (
          <QueueMenuItems
            target={target}
            work={work.id}
            title={work.title}
            onPick={() => {
              setOpen(false);
              trigger.current?.focus();
            }}
            onAdded={(added) =>
              onMarked({
                text: added.message,
                undo: () =>
                  void added.undo().then(
                    (said) => {
                      onMarked({ text: said });
                      trigger.current?.focus();
                    },
                    (error: Error) => onDone({ tone: "problem", title: error.message }),
                  ),
              })
            }
            onProblem={(message) => onDone({ tone: "problem", title: message })}
          />
        )}
        {props.watchItem ? (
          props.watchItem(() => {
            setOpen(false);
            trigger.current?.focus();
          })
        ) : (
          <BareButton
            disabled={mark.isPending}
            onClick={() => {
              setOpen(false);
              trigger.current?.focus();
              mark.mutate({ body: { watched: !work.watched }, undoing: false });
            }}
          >
            <Icon name={work.watched ? "minus" : "check"} />
            <span>
              {work.watched ? t("more.markUnwatched") : t("more.markWatched")}
              <small>{markNote(work)}</small>
            </span>
          </BareButton>
        )}
        {work.kind === "show" && work.following != null && (
          <Follow
            id={work.id}
            following={work.following}
            notify={onMarked}
            close={() => {
              setOpen(false);
              trigger.current?.focus();
            }}
          />
        )}
        {lists.items(() => setOpen(false))}
        {props.admin && (
          <>
            <p className="menu-head">{t("more.forAdmins")}</p>
            <WorkManageItems
              work={work}
              ids={work.ids}
              onOpen={openDialog}
              scanning={scan.isPending}
              onScan={() => {
                setOpen(false);
                scan.mutate();
              }}
            />
            {cantPlay > 0 && (
              <button
                type="button"
                onClick={() => {
                  setOpen(false);
                  setForgetting(true);
                }}
              >
                <Icon name="erase" />
                <span>
                  {t("more.forget")}
                  <small>{t("forget.files", { count: cantPlay, shown: count(cantPlay) })}</small>
                </span>
              </button>
            )}
          </>
        )}
      </MenuButton>
      {lists.pickers}
      <WorkManageDialog work={work} which={dialog} onClose={close} onDone={onDone} />
      {forgetting && (
        <ForgetFiles
          work={work.id}
          title={work.title}
          onClose={() => setForgetting(false)}
          onDone={(said) => {
            setForgetting(false);
            onDone({ tone: "good", title: said });
          }}
        />
      )}
    </div>
  );
}
