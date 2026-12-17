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
import { SearchBack } from "./SearchBack";
import { PartOf } from "./boxSets/BoxSets";
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import {
  Fragment,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, useLocation, useNavigate, useOutletContext, useParams } from "react-router";
import { InCollections, useWorkListItems } from "./collections/WorkItems";
import { caseless } from "./caseless";
import { api, call, type CopyInfo, Failure, isAdmin, type Me, type WorkDetail, workQuery } from "./api";
import type { components } from "./schema";
import { folderOf, useFolders, type Folder } from "./folders";
import { useWaiting } from "./waiting";
import {
  andList,
  audioLabel,
  count,
  date,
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
import { Announcer, useSay } from "./settings/common";
import { i18n, locale, t } from "./i18n";
import { NothingHere } from "./nothingHere";
import { FromTheStart, PlayButton } from "./play";
import { QueueMenuItems, useQueueTarget } from "./queue/QueueMenuItems";
import { useSetCurrentLibrary } from "./shell";
import { languageName } from "./names";
import { subtitleLabel } from "./subtitles";
import { Picture } from "./browse";
import { wideWidths } from "./pictures";
import {
  announce,
  Button,
  controlClass,
  Dialog,
  DialogCancel,
  DialogFoot,
  Field,
  fieldsOf,
  Icon,
  MenuButton,
  Notice,
  Problem,
  Skeleton,
  Spinner,
  Stale,
  UndoNote,
  useClamped,
  useMediaQuery,
  usePageTitle,
  PHONE,
  type Note,
  type NoticeTone,
} from "./ui";
import { markWatched, refreshWatchState, type WatchedChange, type WatchedState } from "./watchState";
import { episodePath } from "./shows/episodes";
import { ShowPage } from "./shows/ShowPage";
import { ListButton, RatingButton } from "./myList/actions";
import { libraryHome } from "./libraryHome";
import { FilmDownload } from "./downloads/Control";
import { loadAhead } from "./ahead";
import { drawnLogo, TitleBox } from "./titleLogo";
import "./work.css";

type Credit = components["schemas"]["CreditInfo"];
type Candidate = components["schemas"]["CandidateInfo"];
type WorkFields = components["schemas"]["WorkFields"];
type FieldInfo = components["schemas"]["FieldInfo"];
type ArtworkKind = components["schemas"]["ArtworkKind"];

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

/** The profile signed in, as the shell has it. */
export function useMe(): Me | undefined {
  return useOutletContext<Me | undefined>();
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
  const facts = [
    work.year,
    work.duration_ms ? duration(work.duration_ms) : null,
    work.original_title && work.original_title !== work.title ? work.original_title : null,
    admin && waiting ? (work.kind === "show" ? t("namedFromFolder") : t("namedFromFile")) : null,
  ].filter((fact) => fact != null);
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
  const wide = !useMediaQuery(PHONE);
  const actions = (
    <>
      {flash && (
        <Notice tone={flash.tone} alert={flash.tone === "problem"} title={flash.title} className="page-flash" />
      )}
      <ActionRow hero={wide}>
        <PlayButton work={work.id} title={work.title} resume={work.resume} available={work.available} choice={choice} />
        {work.resume && (
          <FromTheStart
            work={work.id}
            title={work.title}
            label={t("fromStartOf", { title: work.title })}
            available={work.available}
            choice={choice}
          />
        )}
        <RowBreak />
        {work.listable && <ListButton work={work} onProblem={(title) => setFlash({ tone: "problem", title })} />}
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
  return (
    <article className="title">
      <WorkHero
        work={work}
        wide={wide}
        facts={
          <p className="sheet-facts">
            {facts.map((fact, i) => (
              <span key={i}>{fact}</span>
            ))}
            {work.content_rating && (
              <span className="sheet-rating" aria-label={t("rated", { rating: work.content_rating })}>
                {work.content_rating}
              </span>
            )}
            {work.genres.length > 0 && <span>{work.genres.join(t("common:list.separator"))}</span>}
            {work.watched && <span className="watched-mark">{t("watched")}</span>}
          </p>
        }
        actions={actions}
      />
      <div className="film-sheet">
        <div className="sheet-main">
          {unidentified && known !== undefined && <Unmatched work={work} waiting={waiting} />}
          {((!wide && work.summary) || directors.length > 0) && (
            <section className="sheet-story" aria-label={t("synopsis")}>
              {!wide && work.summary && (
                <p className="story" dir="auto">
                  {work.summary}
                </p>
              )}
              {directors.length > 0 && (
                <p className="sheet-byline">
                  {t("directedBy")}{" "}
                  {directors.map((d, i) => (
                    <span key={d.person}>
                      {i > 0 && (i === directors.length - 1 ? t("andLast") : t("common:list.separator"))}
                      <Link
                        className="byline-link"
                        to={`/people/${d.person}`}
                        state={{ from: { href: `/works/${work.id}`, label: work.title } }}
                      >
                        {d.name}
                      </Link>
                    </span>
                  ))}
                </p>
              )}
            </section>
          )}
        </div>
        {/* After the story, as a screen reader reads it: beside the byline, or last on a phone. */}
        {work.date && (
          <dl className="side-facts">
            <dt>{t("released")}</dt>
            <dd>{longDate(work.date)}</dd>
          </dl>
        )}
      </div>
      {work.kind === "movie" && <PartOf work={work.id} />}
      <Credits work={work} />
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
            components={{ page: <Link className="underline underline-offset-2" to="/settings/libraries/match" /> }}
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

/** Each person once, in the order first credited. */
export function uniqueBy(credits: Credit[]): Credit[] {
  const seen = new Set<string>();
  return credits.filter((c) => !seen.has(c.person) && seen.add(c.person));
}

type Lead = Pick<WorkDetail, "title" | "backdrop" | "poster" | "logo" | "logo_tone" | "library">;

/** A work's logo's laid-out width on its page (DESIGN.md#title-logos). */
const leadLogoSizes = "(max-width: 680px) 72vw, 420px";

/**
 * The hero a work's page leads with (DESIGN.md#title-logos): its backdrop
 * with night over its left (on a phone, on top fading into a night band),
 * or without one its poster blurred, and on that night its logo or title
 * and `facts`; on a wide screen the story, three lines with More. Then
 * `actions`, always here (on a phone drawn on the page under the night),
 * so a dialog they opened lives through a turn of the phone. No poster.
 */
export function WorkHero({
  work,
  wide,
  facts,
  actions,
}: {
  work: Lead & { summary?: string | null };
  wide: boolean;
  facts: ReactNode;
  actions: ReactNode;
}) {
  const [failed, setFailed] = useState<string>();
  const art = work.backdrop && work.backdrop.address !== failed ? work.backdrop : null;
  const poster = work.poster;
  return (
    <div className={art ? "film-banner lead has-art" : poster ? "film-banner lead" : "film-banner lead plain"}>
      <div className="lead-frame">
        {art ? (
          <Picture
            key={art.address}
            className="lead-art"
            src={art.address}
            width={art.width}
            height={art.height}
            widths={wideWidths}
            sizes="100vw"
            eager
            onError={() => setFailed(art.address)}
          />
        ) : poster ? (
          // Blurred away, so its smallest copy does.
          <img
            className="lead-blur"
            src={`${poster.address}${poster.address.includes("?") ? "&" : "?"}width=240`}
            alt=""
          />
        ) : null}
      </div>
      <SearchBack art>{work.library && <BackLink library={work.library} />}</SearchBack>
      <div className={wide ? "lead-copy dark-island" : "lead-copy"}>
        <div className={wide ? "sheet-info" : "sheet-info dark-island"}>
          <TitleBox as="h1" title={work.title} logo={drawnLogo(work)} sizes={leadLogoSizes} />
          {facts}
        </div>
        {wide && work.summary && <LeadStory summary={work.summary} />}
        {actions}
      </div>
    </div>
  );
}

/** The story in the hero: three lines, and More when the clamp hides some. */
function LeadStory({ summary }: { summary: string }) {
  const { t } = useTranslation("work");
  const [open, setOpen] = useState(false);
  const story = useRef<HTMLParagraphElement>(null);
  const clamped = useClamped(story, open, summary);
  const id = useId();
  return (
    <div className={open ? "lead-story open" : "lead-story"}>
      <p ref={story} id={id} className="story" dir="auto">
        {summary}
      </p>
      {(clamped || open) && (
        <button
          type="button"
          className="link-button lead-more"
          aria-controls={id}
          aria-expanded={open}
          // Named apart from the actions' More.
          aria-label={open ? t("story.less") : t("story.more")}
          onClick={() => setOpen(!open)}
        >
          {open ? t("story.lessShort") : t("story.moreShort")}
        </button>
      )}
    </div>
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
        if (next.matches(".play-line, .work-note, .next-note")) break;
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
    <div ref={row} className={split ? "sheet-actions two-rows" : "sheet-actions"}>
      {children}
    </div>
  );
}

/** Where the action row breaks when its quiet actions take a row of their own. */
export function RowBreak() {
  return <span className="row-break" aria-hidden="true" />;
}

function BackLink({ library }: { library: NonNullable<WorkDetail["library"]> }) {
  return (
    <Link className="back on-art" to={libraryHome(library)}>
      <Icon name="left" />
      {library.name}
    </Link>
  );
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
 * Offline copies in the playback line: "4K offline", "4K, 1080p and 720p
 * offline", "another copy offline"; with their editions where they differ.
 */
function offlineList(copies: CopyInfo[], editions: boolean): string | null {
  if (copies.length === 0) return null;
  if (copies.some((c) => resolution(c.width, c.height) === null)) {
    return t("work:copies.othersOffline", { count: copies.length });
  }
  // Two copies named alike are named once.
  const names = [...new Set(copies.map((c) => copyName(c, editions)))];
  return t("work:copies.offline", { copies: andList(names) });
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
      ...(copy.available ? [] : [{ text: t("work:copies.unreachable"), off: true }]),
    ];
  }
  const audio = copy.audio_tracks.find((track) => track.id === copy.audio) ?? copy.audio_tracks[0];
  const range = copy.dynamic_range ? rangeName(copy.dynamic_range) : t("work:notYetRead");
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
              <b className="off">{t("work:copies.offlineMark")}</b>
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
      ? t("plays.everyCopyOffline")
      : !copy.available
        ? [t("plays.offline"), others].filter(Boolean).join("; ")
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
        {(copy.audio_tracks.length > 0 || copy.subtitle_tracks.length > 0) && (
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

/** What an administrator's action did, said on the page. */
export interface Flash {
  tone: NoticeTone;
  title: string;
}

/** The back link a person's page offers, to this work. */
function fromWork(work: Pick<WorkDetail, "id" | "title">) {
  return { from: { href: `/works/${work.id}`, label: work.title } };
}

/* ---- Cast & crew ---- */

/** How many credits a list has before it offers to search them. */
const SEARCH_FROM = 24;

/** A crew role in words: "Director", "Music"; one the client doesn't know, as the server names it. */
export function roleWord(role: string): string {
  const key = `work:crew.${role}`;
  return i18n.exists(key)
    ? t(key as `work:crew.${"director" | "writer" | "producer" | "composer" | "creator"}`)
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
function entries(credits: Credit[]): { cast: Entry[]; crew: Entry[] } {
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

/** A name's initials, for a person without a photo. */
export function initials(name: string): string {
  return name
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => [...word][0])
    .slice(0, 2)
    .join("");
}

export function Credits({ work }: { work: Pick<WorkDetail, "id" | "title" | "credits"> }) {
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
        <h2 id={heading}>{t("credits.title")}</h2>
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
          {t("credits.noMatches")}{" "}
          <button type="button" className="link-button" onClick={() => setFind("")}>
            {t("credits.clearSearch")}
          </button>
        </p>
      )}
    </section>
  );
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
                        {copy.available ? t("files.online") : t("files.offline")}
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
                              {!file.available && ` ${t("files.unreachable")}`}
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

/** Why a copy's seek previews couldn't be made, in plain words, as Activity → Tasks says it. */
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
  const retry = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/libraries/background/{kind}/failed/{file}/retry", {
          params: { path: { kind: "previews", file: p.file } },
        }),
      ),
    onSuccess: () => {
      asked.current = true;
      say(t("files.previewsTryingSaid"));
      void client.invalidateQueries({ queryKey: ["work", work, "previews"] });
    },
    onError: (error) => say(error.message),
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
        retry.mutate();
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
          <span>{p.strm ? t("files.previewsStrm") : t("files.previewsRemote")}</span>
        </>
      );
    case "off":
      return (
        <span>
          <Trans
            t={t}
            i18nKey="files.previewsOff"
            values={{ name: p.library?.name ?? "" }}
            components={{ change: <Link to={`/settings/libraries/${p.library?.id ?? ""}`} /> }}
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
          </span>
          {tryAgain}
        </>
      );
  }
}

/* ---- More ---- */

/** A provider's name as people know it. */
function providerName(provider?: string | null): string {
  if (!provider) return t("work:providers.unknown");
  const key = `work:providers.${provider}`;
  return i18n.exists(key)
    ? t(key as `work:providers.${"tmdb" | "imdb" | "tvdb"}`)
    : provider.toLocaleUpperCase(locale());
}

/** Where a value or a picture came from, in words. */
function sourceName(source: string, provider?: string | null): string {
  if (source === "provider") return providerName(provider);
  const key = `work:sources.${source}`;
  return i18n.exists(key) ? t(key as `work:sources.${"local" | "embedded" | "generated" | "owner"}`) : source;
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

/** A mark answered: the work as it left it, at once, then its place and the lists asked again. */
export function noteMark(client: QueryClient, work: string, state: WatchedState) {
  client.setQueryData<WorkDetail>(["work", work], (was) => was && withMark(was, state));
  void refreshWatchState(client, work);
}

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
  const tmdb = work.ids.find((id) => id.provider === "tmdb")?.value;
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
              {work.watched ? t("more.markUnwatched") : t("more.markWatched")}
              <small>{markNote(work)}</small>
            </span>
          </button>
        )}
        {lists.items(() => setOpen(false))}
        {props.admin && (
          <>
            <p className="menu-head">{t("more.forAdmins")}</p>
            <WorkManageItems
              tmdb={tmdb}
              onOpen={openDialog}
              scanning={scan.isPending}
              onScan={() => {
                setOpen(false);
                scan.mutate();
              }}
            />
          </>
        )}
      </MenuButton>
      {lists.pickers}
      <WorkManageDialog work={work} which={dialog} onClose={close} onDone={onDone} />
    </div>
  );
}

/** What an administrator's Manage item opens: Fix (or Choose) the match, Edit details, Choose artwork. */
export type WorkDialog = "fix" | "edit" | "art";

/**
 * The administrators' items, in More or a card's Manage: Fix (or Choose)
 * the match, Edit details, Choose artwork, and Scan its folder. Without
 * `details`, no Edit details or Choose artwork; without `match`, no match.
 */
export function WorkManageItems({
  tmdb,
  match = true,
  details = true,
  scanning,
  onOpen,
  onScan,
}: {
  tmdb: string | undefined;
  match?: boolean;
  details?: boolean;
  scanning?: boolean;
  onOpen: (which: WorkDialog) => void;
  onScan: () => void;
}) {
  const { t } = useTranslation("work");
  return (
    <>
      {match && (
        <button type="button" onClick={() => onOpen("fix")}>
          <Icon name="match" />
          <span>
            {tmdb ? t("more.fixMatch") : t("more.chooseMatch")}
            <small>{tmdb ? t("more.matchedTo", { id: tmdb }) : t("more.notMatched")}</small>
          </span>
        </button>
      )}
      {details && (
        <>
          <button type="button" onClick={() => onOpen("edit")}>
            <Icon name="pencil" />
            <span>
              {t("edit.title")}
              <small>{t("more.editHint")}</small>
            </span>
          </button>
          <button type="button" onClick={() => onOpen("art")}>
            <Icon name="image" />
            <span>
              {t("art.title")}
              <small>{t("more.artHint")}</small>
            </span>
          </button>
        </>
      )}
      <button type="button" disabled={scanning} onClick={onScan}>
        <Icon name="scan" />
        <span>
          {t("more.scan")}
          <small>{t("more.scanHint")}</small>
        </span>
      </button>
    </>
  );
}

/** The administrators' dialogs from More, or a card's Manage: Fix (or Choose) the match, Edit details, Choose artwork. */
export function WorkManageDialog({
  work,
  which,
  onClose,
  onDone,
}: {
  work: WorkDetail;
  which: WorkDialog | null;
  onClose: () => void;
  onDone: (flash: Flash) => void;
}) {
  const { t } = useTranslation("work");
  const tmdb = work.ids.find((id) => id.provider === "tmdb")?.value;
  const matchWord = tmdb ? t("more.fixMatch") : t("more.chooseMatch");
  return (
    <>
      <Dialog
        open={which === "fix"}
        onClose={onClose}
        title={matchWord}
        className="adm-dialog wide"
        description={
          tmdb ? (
            <Trans
              t={t}
              i18nKey="fix.now"
              components={{
                id: <>{tmdb}</>,
                work: (
                  <strong>
                    {work.year != null ? t("fix.titleYear", { title: work.title, year: work.year }) : work.title}
                  </strong>
                ),
              }}
            />
          ) : (
            t("fix.none")
          )
        }
        actions={<Button onClick={onClose}>{t("fix.cancel")}</Button>}
      >
        {which === "fix" && <FixBody work={work} current={tmdb} onClose={onClose} onDone={onDone} />}
      </Dialog>
      {which === "edit" && <EditDialog work={work} onClose={onClose} />}
      {which === "art" && <ArtworkDialog work={work} onClose={onClose} />}
    </>
  );
}

/** Why a candidate scored as it did, for and against. */
function reasons(candidate: Candidate): [boolean, string][] {
  const why: [boolean, string][] = [
    [candidate.same_title, candidate.same_title ? t("work:fix.titleMatches") : t("work:fix.titleDiffers")],
  ];
  if (candidate.years_off != null) {
    why.push(
      candidate.years_off === 0
        ? [true, t("work:fix.yearMatches", { year: candidate.year })]
        : [false, t("work:fix.yearOff", { count: candidate.years_off })],
    );
  }
  return why;
}

/** A candidate's name: "Tenet (2020)". */
function candidateName(candidate: Candidate): string {
  return candidate.year != null
    ? t("work:fix.titleYear", { title: candidate.title, year: candidate.year })
    : candidate.title;
}

/**
 * Fix the match (DESIGN.md#the-candidate-list): the provider's candidates
 * for its title and year, best first with why, then searching again or
 * entering an id.
 */
function FixBody({
  work,
  current,
  onClose,
  onDone,
}: {
  work: WorkDetail;
  current?: string;
  onClose: () => void;
  onDone: (flash: Flash) => void;
}) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [search, setSearch] = useState<{ title: string; year: number | null }>({
    title: work.title,
    year: work.year ?? null,
  });
  const [asked, setAsked] = useState<"list" | "id" | null>(null);
  const library = work.library?.id;
  // A show's candidates are shows, and TheTVDB knows them by id too.
  const show = work.kind === "show";
  const candidates = useQuery({
    queryKey: ["candidates", search.title, search.year, library, work.kind],
    queryFn: () =>
      call(
        api.GET("/api/v1/metadata/candidates", {
          params: {
            query: {
              title: search.title,
              ...(search.year != null ? { year: search.year } : {}),
              ...(library ? { library } : {}),
              ...(show ? { kind: "show" } : {}),
            },
          },
        }),
      ),
    // Each search is the provider's answer now.
    staleTime: 0,
    gcTime: 0,
  });
  const match = useMutation({
    mutationFn: (to: { provider: string; id: string; name?: string }) =>
      call(
        api.POST("/api/v1/works/{id}/match", {
          params: { path: { id: work.id } },
          body: { provider: to.provider, id: to.id },
        }),
      ),
    onSuccess: (result, to) => {
      const said = t("fix.matched", {
        name: to.name ?? t("fix.providerId", { provider: providerName(to.provider), id: to.id }),
      });
      onClose();
      // Its details, its place in lists and searches: all of it changes.
      void client.invalidateQueries();
      if (result.merged) {
        navigate(`/works/${result.work}`, { state: { flash: t("fix.merged", { said }) } });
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
          <p className="cand-none">{t("fix.noCandidates")}</p>
        ) : (
          <ol className="cand-list" aria-label={t("fix.candidates")}>
            {list.map((c, i) => {
              const isCurrent = c.provider === "tmdb" && c.id === current;
              const why = reasons(c);
              return (
                <li key={`${c.provider}-${c.id}`} className={isCurrent ? "cand is-current" : "cand"}>
                  <span className="cand-poster">
                    {c.poster ? <img src={c.poster} alt="" loading="lazy" /> : <Icon name={show ? "tv" : "movie"} />}
                  </span>
                  <div>
                    <h3 className="cand-title">
                      {c.title}
                      {c.year != null && <span>{c.year}</span>}
                    </h3>
                    <p className="cand-meta">
                      {t("fix.meta", { provider: providerName(c.provider), id: c.id })}
                      {c.original_title && c.original_title !== c.title && ` · ${c.original_title}`}
                    </p>
                    <p className="cand-score">
                      <span className="score-bar" aria-hidden="true">
                        <span style={{ width: `${c.score}%` }} />
                      </span>
                      <span>
                        {t("fix.score", { score: c.score })}
                        <span className="sr-only"> {t("fix.outOf100")}</span>
                      </span>
                      {i === 0 && !isCurrent && <span className="pill">{t("fix.best")}</span>}
                      {isCurrent && <span className="pill ok">{t("fix.current")}</span>}
                    </p>
                    <ul className="why" aria-label={t("fix.why", { score: c.score })}>
                      {why.map(([good, text]) => (
                        <li key={text} className={good ? "for" : "against"}>
                          <Icon name={good ? "check" : "minus"} />
                          <span className="sr-only">{good ? t("fix.for") : t("fix.against")} </span>
                          {text}
                        </li>
                      ))}
                    </ul>
                  </div>
                  {!isCurrent && (
                    <Button
                      aria-label={t("fix.chooseName", { name: candidateName(c) })}
                      busy={
                        match.isPending && match.variables?.id === c.id && asked === "list" ? t("fix.choosing") : false
                      }
                      disabled={match.isPending}
                      onClick={() => {
                        setAsked("list");
                        match.mutate({ provider: c.provider, id: c.id, name: candidateName(c) });
                      }}
                    >
                      {t("fix.choose")}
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
          <h4>{t("fix.searchAgain")}</h4>
          <div className="row">
            <Field
              label={t("fix.title")}
              name="title"
              defaultValue={search.title}
              autoComplete="off"
              className="grow"
            />
            <Field
              label={t("fix.year")}
              name="year"
              defaultValue={search.year ?? ""}
              inputMode="numeric"
              autoComplete="off"
              required={false}
              className="year"
            />
            <Button type="submit" icon="search">
              {t("fix.search")}
            </Button>
          </div>
        </form>
        <form className="other-way" onSubmit={lookUp} noValidate>
          <h4>{t("fix.enterId")}</h4>
          <div className="row">
            <Field label={t("fix.provider")}>
              {(control) => (
                <select {...control} name="provider" defaultValue="tmdb">
                  <option value="tmdb">{t("providers.tmdb")}</option>
                  <option value="imdb">{t("providers.imdb")}</option>
                  {show && <option value="tvdb">{t("providers.tvdb")}</option>}
                </select>
              )}
            </Field>
            <Field
              label={t("fix.id")}
              name="id"
              autoComplete="off"
              spellCheck={false}
              className="grow"
              hint={t("fix.idHint")}
              error={asked === "id" ? idError : undefined}
            />
            <Button type="submit" busy={match.isPending && asked === "id" ? t("fix.lookingUp") : false}>
              {t("fix.lookUp")}
            </Button>
          </div>
        </form>
      </div>
    </>
  );
}

/** A field's name: "Sort title"; one the client doesn't know, as the server names it. */
function fieldLabel(field: string): string {
  const key = `work:fields.${field}`;
  return i18n.exists(key)
    ? t(
        key as `work:fields.${"title" | "sort_title" | "original_title" | "date" | "content_rating" | "genres" | "tagline" | "summary"}`,
      )
    : field;
}

/** A field's value as its control shows it: genres joined by commas, which `valueOf` splits on, in every language. */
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
  return date(ms, { dateStyle: "medium" });
}

/** What Save does to a field: nothing, back to the value it replaced, or a value of the owner's. */
type FieldChange = null | { revert: true } | { set: unknown };

/** What `text` in the field asks for, against what's saved. */
function changeOf(info: FieldInfo, text: string): FieldChange {
  const shown = valueText(info.value);
  const value = valueOf(info.field, text);
  if (valueText(value) === shown) return null;
  // Back to the value the edit replaced: Use TMDB's, or typed out again.
  if (info.source === "owner" && info.replaced && valueText(value) === valueText(info.replaced.value))
    return { revert: true };
  return { set: value };
}

/**
 * Edit details: a draft of the work's fields, written all at once on
 * Save (DESIGN.md#saving-in-a-dialog). A field changed becomes the owner's
 * and stays through refreshes; the value an edit replaced is kept, and its
 * Use TMDB's puts it back in the form, to go back on Save.
 */
function EditDialog({ work, onClose }: { work: WorkDetail; onClose: () => void }) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const key = ["fields", work.id];
  const fields = useQuery({
    queryKey: key,
    queryFn: () => call(api.GET("/api/v1/works/{id}/fields", { params: { path: { id: work.id } } })),
    staleTime: 0,
  });
  // What's typed in each field, where it differs from what's saved.
  const [draft, setDraft] = useState<Record<string, string>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const form = useRef<HTMLFormElement>(null);
  const loaded = fields.data;
  const textOf = (info: FieldInfo) => draft[info.field] ?? valueText(info.value);
  const changes = (loaded?.fields ?? [])
    .map((info) => [info, changeOf(info, textOf(info))] as const)
    .filter((pair): pair is readonly [FieldInfo, NonNullable<FieldChange>] => pair[1] !== null);
  const provider = loaded?.provider;
  const save = useMutation({
    // What's sent is fixed when Save is pressed; the fields are read-only while it saves.
    mutationFn: (sent: typeof changes) => {
      const set: Record<string, unknown> = {};
      const revert: string[] = [];
      for (const [info, change] of sent) {
        if ("revert" in change) revert.push(info.field);
        else set[info.field] = change.set;
      }
      // Every field in one request, written all or none.
      return call(
        api.PATCH("/api/v1/works/{id}/fields", {
          params: { path: { id: work.id } },
          body: { set, revert } as components["schemas"]["FieldsChange"],
        }),
      );
    },
    onSuccess: (answer: WorkFields, sent) => {
      client.setQueryData(key, answer);
      // Its page, and every card that shows it, with its new title.
      void refreshWatchState(client, work.id);
      const title = valueText(answer.fields.find((f) => f.field === "title")?.value) || work.title;
      const named = andList(sent.map(([info]) => fieldLabel(info.field).toLocaleLowerCase(locale())));
      onClose();
      announce(t("edit.savedFields", { title, fields: named }));
    },
    onError: (error) => {
      if (error instanceof Failure && Object.keys(error.fields).length > 0) {
        setErrors(error.fields);
        requestAnimationFrame(() => form.current?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus());
      }
    },
  });
  const press = () => {
    if (changes.length === 0 || save.isPending || !loaded) return;
    // Checked first: a work keeps a title.
    const title = loaded.fields.find((f) => f.field === "title");
    if (title && !textOf(title).trim()) {
      const from = title.replaced?.source === "provider" ? providerName(provider) : null;
      setErrors({ title: from ? t("edit.needsTitleFrom", { provider: from }) : t("edit.needsTitle") });
      requestAnimationFrame(() => form.current?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus());
      return;
    }
    save.reset();
    save.mutate(changes);
  };
  const type = (field: string, text: string) => {
    setDraft((now) => ({ ...now, [field]: text }));
    setErrors(({ [field]: _, ...rest }) => rest);
  };
  const keepMine = (info: FieldInfo) => {
    setDraft(({ [info.field]: _, ...rest }) => rest);
    setErrors(({ [info.field]: _, ...rest }) => rest);
  };
  const otherProblem = save.error && !(save.error instanceof Failure && Object.keys(save.error.fields).length > 0);
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("edit.title")}
      className="adm-dialog wide"
      description={t("edit.description")}
      closeButton
      editor={{
        dirty: changes.length > 0,
        saving: save.isPending,
        discard: t("edit.discard", { title: work.title }),
      }}
    >
      {fields.error && !loaded ? (
        <Problem error={fields.error} retry={() => void fields.refetch()} />
      ) : !loaded ? (
        <Spinner />
      ) : (
        <form
          ref={form}
          className="meta-form"
          noValidate
          onSubmit={(event) => event.preventDefault()}
          onKeyDown={(event) => {
            // Enter in a one-line field is Save.
            const composing = event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229;
            if (event.key !== "Enter" || !(event.target instanceof HTMLInputElement) || composing) return;
            event.preventDefault();
            press();
          }}
        >
          {loaded.fields.map((info) => (
            <FieldRow
              // A value the server answered with starts the field afresh.
              key={`${info.field}:${JSON.stringify(info.value)}:${info.source}`}
              info={info}
              provider={provider}
              text={textOf(info)}
              change={changeOf(info, textOf(info))}
              error={errors[info.field]}
              saving={save.isPending}
              onType={(text) => type(info.field, text)}
              onUseReplaced={() => info.replaced && type(info.field, valueText(info.replaced.value))}
              onKeepMine={() => keepMine(info)}
            />
          ))}
        </form>
      )}
      {otherProblem && <Problem error={save.error} />}
      <DialogFoot sticky>
        <DialogCancel>{t("cancel")}</DialogCancel>
        <SaveButton changed={changes.length > 0} saving={save.isPending} onSave={press} />
      </DialogFoot>
    </Dialog>
  );
}

/** Save: grayed out but still focusable until something changes; "Saving…" while it works. */
function SaveButton(props: { changed: boolean; saving: boolean; onSave: () => void }) {
  const { t } = useTranslation("work");
  return (
    <Button
      kind="primary"
      aria-disabled={!props.changed || props.saving}
      aria-busy={props.saving || undefined}
      onClick={() => {
        if (props.changed && !props.saving) props.onSave();
      }}
    >
      {props.saving ? (
        <>
          <Spinner />
          {t("saving")}
        </>
      ) : (
        t("save")
      )}
    </Button>
  );
}

function FieldRow(props: {
  info: FieldInfo;
  provider?: string | null;
  text: string;
  change: FieldChange;
  error?: string;
  saving: boolean;
  onType: (text: string) => void;
  onUseReplaced: () => void;
  onKeepMine: () => void;
}) {
  const { info, provider } = props;
  const { t } = useTranslation("work");
  const id = useId();
  const label = fieldLabel(info.field);
  const replaced = info.replaced;
  const from = replaced ? sourceName(replaced.source, provider) : null;
  const goingBack = props.change !== null && "revert" in props.change;
  // Focus follows what it pressed, which goes: to Keep mine, else the field.
  const focusAfter = (selector: string) =>
    requestAnimationFrame(() =>
      (document.querySelector<HTMLElement>(`[id="${id}-source"] ${selector}`) ?? document.getElementById(id))?.focus(),
    );
  const control = {
    id,
    value: props.text,
    "aria-describedby": `${props.error ? `${id}-error ` : ""}${id}-source`,
    "aria-invalid": props.error ? (true as const) : undefined,
    className: controlClass,
    readOnly: props.saving,
    onChange: (event: { target: { value: string } }) => props.onType(event.target.value),
  };
  const useWord =
    replaced?.source === "provider" ? t("edit.useProvider", { provider: providerName(provider) }) : t("edit.goBack");
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {label}
      </label>
      {info.field === "summary" ? (
        <textarea {...control} rows={5} dir="auto" />
      ) : (
        <input {...control} type={info.field === "date" ? "date" : "text"} dir="auto" />
      )}
      {props.error && (
        <span id={`${id}-error`} className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {props.error}
        </span>
      )}
      <p id={`${id}-source`} className={info.source === "owner" && !goingBack ? "source is-override" : "source"}>
        {info.source === "owner" && goingBack && replaced && from ? (
          <>
            <span>
              {replaced.source === "provider"
                ? t("edit.goesBackProvider", {
                    provider: providerName(provider),
                    value: valueText(replaced.value) || t("edit.nothing"),
                  })
                : t("edit.goesBack", { from, value: valueText(replaced.value) || t("edit.nothing") })}
            </span>
            <Button
              kind="quiet"
              disabled={props.saving}
              onClick={() => {
                props.onKeepMine();
                focusAfter("[data-use-replaced]");
              }}
              data-keep-mine
            >
              {t("edit.keepMine")}
            </Button>
          </>
        ) : info.source === "owner" ? (
          <>
            <Icon name="pencil" />
            <span>
              {replaced?.on ? t("edit.yourEditOn", { day: shortDay(replaced.on) }) : t("edit.yourEdit")}
              {replaced &&
                from &&
                ` ${t("edit.replaced", { from, value: valueText(replaced.value) || t("edit.nothing") })}`}
            </span>
            {replaced && (
              <Button
                kind="quiet"
                disabled={props.saving}
                data-use-replaced
                onClick={() => {
                  props.onUseReplaced();
                  focusAfter("[data-keep-mine]");
                }}
              >
                {useWord}
              </Button>
            )}
          </>
        ) : (
          <span>
            {valueText(info.value) ? t("edit.from", { source: sourceName(info.source, provider) }) : t("edit.notSet")}
          </span>
        )}
      </p>
    </div>
  );
}

/** A picture's label: "TMDB · English", "The file · No text". */
function pictureLabel(option: components["schemas"]["ArtworkOptionInfo"], provider: string): string {
  // A choice whose picture the work no longer lists.
  if (option.source === "owner") return t("work:art.yourChoice");
  const from = sourceName(option.source, provider);
  const named = from.charAt(0).toLocaleUpperCase(locale()) + from.slice(1);
  return `${named} · ${option.language ? languageName(option.language) : t("work:art.noText")}`;
}

/** Each kind of picture's tab ("Poster") and its name in a sentence ("poster"). */
const kindWords = {
  poster: ["work:art.poster", "work:art.kinds.poster"],
  backdrop: ["work:art.backdrop", "work:art.kinds.backdrop"],
  logo: ["work:art.logo", "work:art.kinds.logo"],
} as const;

function kindLabel(kind: string): string {
  return t((kindWords[kind as keyof typeof kindWords] ?? kindWords.backdrop)[0]);
}

function kindName(kind: string): string {
  return t((kindWords[kind as keyof typeof kindWords] ?? kindWords.backdrop)[1]);
}

/** The choice of none: the title as text, for a logo. */
const NONE = "none";

/**
 * Choose artwork: the poster, backdrop and logo, each a grid of what the
 * work has, by language where the provider says, with the automatic
 * choice first; a logo also offers none, the title as text. Choices are a
 * draft, written together on Save.
 */
function ArtworkDialog({ work, onClose }: { work: WorkDetail; onClose: () => void }) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const art = useQuery({
    queryKey: ["artwork", work.id],
    queryFn: () => call(api.GET("/api/v1/works/{id}/artwork", { params: { path: { id: work.id } } })),
    staleTime: 0,
  });
  const [tab, setTab] = useState("poster");
  // Each kind chosen anew: a picture's id, null for the automatic choice,
  // or none (a logo).
  const [draft, setDraft] = useState<Record<string, string | null>>({});
  const ids = useId();
  const provider = work.ids.find((id) => id.provider === "tmdb") ? "tmdb" : "provider";
  const kinds = art.data?.kinds ?? [];
  const savedOf = (k: ArtworkKind) =>
    k.none ? NONE : k.by_owner ? (k.options.find((o) => o.chosen)?.id ?? null) : null;
  const changed = kinds.filter((k) => k.kind in draft && draft[k.kind] !== savedOf(k));
  const save = useMutation({
    mutationFn: () =>
      call(
        api.PATCH("/api/v1/works/{id}/artwork", {
          params: { path: { id: work.id } },
          body: { choose: Object.fromEntries(changed.map((k) => [k.kind, draft[k.kind] ?? null])) },
        }),
      ),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["artwork", work.id] });
      // Its page, and every card that shows it, with its new poster.
      void refreshWatchState(client, work.id);
      const chose = (k: ArtworkKind) => draft[k.kind];
      // A logo that won't be drawn over art (none, or a dark one) shows the title as text.
      const asText = changed.some(
        (k) => k.kind === "logo" && (chose(k) === NONE || k.options.find((o) => o.id === chose(k))?.tone === "dark"),
      );
      const shown = changed.filter((k) => chose(k) != null && !(k.kind === "logo" && asText)).map((k) => k.kind);
      const auto = changed.filter((k) => chose(k) == null).map((k) => k.kind);
      const words = [t("art.saved")];
      if (shown.length > 0) words.push(t("art.shows", { count: shown.length, pictures: andList(shown.map(kindName)) }));
      if (asText) words.push(t("art.asText"));
      if (auto.length > 0) words.push(t("art.auto", { pictures: andList(auto.map(kindName)) }));
      onClose();
      announce(words.join(" "));
    },
  });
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
    <Dialog
      open
      onClose={onClose}
      title={t("art.title")}
      className="adm-dialog wide"
      description={t("art.description")}
      closeButton
      editor={{
        dirty: changed.length > 0,
        saving: save.isPending,
        discard: t("art.discard", { title: work.title }),
      }}
    >
      {art.error && !art.data ? (
        <Problem error={art.error} retry={() => void art.refetch()} />
      ) : !art.data ? (
        <Spinner />
      ) : (
        <>
          <div className="art-tabs" role="tablist" aria-label={t("art.kind")} onKeyDown={move}>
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
                {kindLabel(k.kind)}
              </button>
            ))}
          </div>
          {kinds.map((k) => (
            <div
              key={k.kind}
              role="tabpanel"
              id={`${ids}-panel-${k.kind}`}
              aria-labelledby={`${ids}-tab-${k.kind}`}
              hidden={tab !== k.kind}
            >
              <ArtGrid
                kind={k}
                title={work.title}
                provider={provider}
                busy={save.isPending}
                chosen={k.kind in draft ? (draft[k.kind] ?? null) : savedOf(k)}
                onChoose={(option) => setDraft((now) => ({ ...now, [k.kind]: option }))}
              />
            </div>
          ))}
        </>
      )}
      {save.error && <Problem error={save.error} />}
      <DialogFoot sticky>
        <DialogCancel>{t("cancel")}</DialogCancel>
        <SaveButton changed={changed.length > 0} saving={save.isPending} onSave={() => save.mutate()} />
      </DialogFoot>
    </Dialog>
  );
}

/** A logo's size and tone, as Choose artwork says it: "Light · 612 × 236". */
function logoWords(option: components["schemas"]["ArtworkOptionInfo"]): string | null {
  const size = option.width && option.height ? `${option.width} × ${option.height}` : null;
  if (option.tone === "dark") return [t("work:art.darkHint"), size].filter(Boolean).join(" · ");
  return [option.tone === "light" ? t("work:art.light") : null, size].filter(Boolean).join(" · ") || null;
}

function ArtGrid({
  kind,
  title,
  provider,
  busy,
  chosen,
  onChoose,
}: {
  kind: ArtworkKind;
  title: string;
  provider: string;
  busy: boolean;
  /** The picture checked in the draft, null for the automatic choice, or none. */
  chosen: string | null;
  onChoose: (option: string | null) => void;
}) {
  const name = useId();
  const { t } = useTranslation("work");
  const poster = kind.kind === "poster";
  return (
    <fieldset className={`art-grid art-${kind.kind}`} disabled={busy}>
      <legend className="sr-only">{kindLabel(kind.kind)}</legend>
      <label className="art-opt">
        <input type="radio" name={name} checked={chosen === null} onChange={() => onChoose(null)} />
        <span className="art-auto">
          <Icon name="refresh" />
        </span>
        <span>
          <strong>{t("art.automatic")}</strong>
          <small>{t("art.automaticHint")}</small>
        </span>
      </label>
      {kind.kind === "logo" ? (
        <LogoOptions kind={kind} name={name} title={title} provider={provider} chosen={chosen} onChoose={onChoose} />
      ) : (
        <>
          {kind.options.map((option) => (
            <label key={option.id} className="art-opt">
              <input
                type="radio"
                name={name}
                checked={chosen === option.id}
                onChange={() => onChoose(option.id)}
                aria-label={`${pictureLabel(option, provider)}${option.width && option.height ? `, ${option.width} × ${option.height}` : ""}`}
              />
              <img src={option.address} alt="" loading="lazy" />
              <span>
                <strong>{pictureLabel(option, provider)}</strong>
                <small>
                  {[
                    option.width && option.height ? `${option.width} × ${option.height}` : null,
                    !kind.by_owner && option.chosen ? t("art.shownNow") : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </small>
              </span>
            </label>
          ))}
          {kind.options.length === 0 && (
            <p className="text-sm text-muted">{poster ? t("art.noPosters") : t("art.noBackdrops")}</p>
          )}
        </>
      )}
    </fieldset>
  );
}

/**
 * Choose artwork's Logo tab (DESIGN.md#title-logos): each logo on night,
 * as it shows over art, with its tone and size (a dark one says the title
 * shows as text over art); then no logo, the title as text.
 */
function LogoOptions({
  kind,
  name,
  title,
  provider,
  chosen,
  onChoose,
}: {
  kind: ArtworkKind;
  name: string;
  title: string;
  provider: string;
  chosen: string | null;
  onChoose: (option: string | null) => void;
}) {
  const { t } = useTranslation("work");
  const shown = (on: boolean) => (!kind.by_owner && on ? t("art.shownNow") : null);
  return (
    <>
      {kind.options.map((option) => {
        const said = logoWords(option);
        const words = [said, shown(option.chosen)].filter(Boolean).join(" · ");
        return (
          <label key={option.id} className="art-opt logo-opt">
            <input
              type="radio"
              name={name}
              checked={chosen === option.id}
              onChange={() => onChoose(option.id)}
              aria-label={[pictureLabel(option, provider), said].filter(Boolean).join(", ")}
            />
            <span className="logo-tile">
              <img
                src={option.address}
                alt=""
                loading="lazy"
                style={
                  option.width && option.height
                    ? ({ "--ratio": `${option.width} / ${option.height}` } as CSSProperties)
                    : undefined
                }
              />
            </span>
            <span>
              <strong>{pictureLabel(option, provider)}</strong>
              {words && <small>{words}</small>}
            </span>
          </label>
        );
      })}
      <label className="art-opt logo-opt">
        <input type="radio" name={name} checked={chosen === NONE} onChange={() => onChoose(NONE)} />
        <span className="logo-tile">
          <bdi className="logo-as-text">{title}</bdi>
        </span>
        <span>
          <strong>{t("art.noLogo")}</strong>
          <small>{t("art.noLogoHint")}</small>
        </span>
      </label>
      {kind.options.length === 0 && <p className="text-sm text-muted">{t("art.noLogos")}</p>}
    </>
  );
}
