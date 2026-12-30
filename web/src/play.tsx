// Play, one button everywhere a title has one (DESIGN.md#hero-and-banner):
// the verb alone ("Play", "Resume"), split with its ▾ holding the other ways
// to play it just this time (From the start), and the place hanging from
// it: a bar and the time left. Play goes where the casting and
// remote control menu says (specs/web.md#casting-and-remote-control): this
// browser, or another player of the account, named on the button. A work
// none of whose copies can be reached says so beneath, and that nothing has
// been removed, with Try again, which says when it's the server that can't
// be reached (mockups/web/states.js, the unavailable notice): trouble, not a
// problem, with the offline icon, and who can bring it back. Where this
// device keeps a download of it, Play plays that when Bosh can't be reached or away from home, and says so ("Play ·
// downloaded"); the ▾ offers the other (downloads/playHere.ts).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createContext, Fragment, use, useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Trans, useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { type CopyInfo, isAdmin, type Me, type Failure, noAnswer, workQuery } from "./api";
import { readPressed } from "./queries";
import { folderOf, useFolders, type Folder } from "./folders";
import { timeLeft, when } from "./format";
import { PlayMark, share } from "./browse";
import { sizeWords } from "./downloads/data";
import type { Turn } from "./downloads/inTurn";
import type { Kept } from "./downloads/kept";
import { downloadedPath, playsFrom, useAway, useKeptHere, useReachable, type PlaysFrom } from "./downloads/playHere";
import { readAhead } from "./player/ahead";
import { closePlayer } from "./player/store";
import { CastPin } from "./remote/CastPin";
import { asSaid, sentence, worded, type Sentence } from "./i18n";
import { nothingToStop } from "./live/cast";
import { CastLines, playsThere, type PlaysThere } from "./playsThere";
import {
  destinationSession,
  destinationCommand,
  deviceCount,
  selected,
  selectionName,
  useGroups,
  useSessions,
  type Destination,
  type Selection,
} from "./remote/groups";
import { takingUp } from "./askedAs";
import { away, awayName, playsOn, Refused, beginLaunch, sendCommand, stoppedFirst, useRemote } from "./remote/socket";
import { useFocusNearby } from "./focusNearby";
import { ForgetFiles, useUnplayable } from "./forgetFiles";
import { Button, Icon, Menu, Notice } from "./ui";

/** What the player is asked to play: from where, which copy, which audio and subtitles (null: none). */
export interface PlayChoice {
  title: string;
  /** Left out, the resume point. */
  start_ms?: number;
  /** Resume was chosen: the player plays from the place without asking. */
  resume?: boolean;
  copy?: string;
  audio?: number;
  subtitles?: number | null;
  /** The show it's played from, whose next episode follows it. */
  from?: { kind: "show"; id: string };
}

/** The copy and tracks a page chose. */
type Tracks = Pick<PlayChoice, "copy" | "audio" | "subtitles">;

/** What became of Play, and of a pause or a Stop from the page, said while `to` is still where Play goes. */
interface Said {
  to: string;
  words: Sentence | null;
  /** Read out, and not seen: ever, or while the line under Play (playsThere.tsx) says it. */
  seen?: "never" | "elsewhere";
  session?: { id: string; work: string; title: string; name: string };
  owner?: ReturnType<typeof beginLaunch>;
}

/** The address and state that open the player on `work`: its stream, or the download kept here. */
export function usePlay(work: string) {
  const navigate = useNavigate();
  return (choice: PlayChoice, downloaded = false, plays = work, turn?: Turn) => {
    // One plays at a time: what streams stops first, rather than drawing small over the download.
    if (downloaded) closePlayer();
    return downloaded
      ? navigate(downloadedPath(plays), {
          state: {
            fromStart: choice.start_ms === 0,
            ...(choice.start_ms ? { fromMs: choice.start_ms } : {}),
            ...(turn ? { turn } : {}),
            back: true,
          } satisfies DownloadedChoice,
        })
      : navigate(`/play/${plays}`, { state: choice });
  };
}

/** What the player of a download is asked. */
export interface DownloadedChoice {
  /** From the start, else from where it got to. */
  fromStart?: boolean;
  /**
   * Where the server last said it got to, as the page showed it: played
   * from there where that's later than where it got to on this device.
   */
  fromMs?: number;
  /** Come to after another title, or by its show's Play: from the start where that place is an old rewatch's. */
  turn?: Turn;
  /** Opened from a page here: leaving goes back there, else to the work's page. */
  back?: boolean;
}

/**
 * Play where Play goes (specs/web.md#cast): to the player chosen in the
 * cast menu, else here; `here` plays here whatever is chosen. Gives the
 * start, the chosen player's name, and what became of Play sent there
 * (with an AirPlay device's PIN), to draw beside whatever started it.
 */
export function usePlayWhere(props: {
  work: string;
  title: string;
  /**
   * The show whose page Play is on, or whose card: it plays on through it.
   * Named by nobody, an episode keeps what it was last played from, else
   * the server plays it from its show (specs/playback.md#the-queue).
   */
  show?: string;
  available: boolean;
  choice?: Tracks;
  /** The page has a line for each device it plays on (`CastLines`), which says it in place of what became of Play. */
  lines?: boolean;
  /** Says why when it can't play: for a start with no Unavailable notice beside it. */
  sayWhy?: boolean;
  /**
   * Plays a download kept here while Bosh can't be reached or away from
   * home (`away`, as the server says): Play on a work's page, which says
   * so. `resumeMs`: where the page says it got to. `inTurn`: it's a show's
   * Play, which passes by an old rewatch's place.
   */
  downloads?: { away: boolean; resumeMs?: number; inTurn?: boolean };
}) {
  // Drawn again as the language changes: what's said is worded as it's drawn.
  useTranslation("player");
  const client = useQueryClient();
  const play = usePlay(props.work);
  const remote = useRemote();
  const on = playsOn(remote);
  // The player chosen, while it isn't open: Play waits for it, not here.
  const missing = awayName(remote);
  const why = away(remote);
  const where = remote.group ? selectionName(remote.group) : (on?.name ?? missing);
  // A download kept here plays here when Bosh can't be reached or away from home; casting always streams.
  const kept = useKeptHere(props.work);
  const reachable = useReachable();
  const downloads = props.downloads;
  const from = downloads ? playsFrom({ kept: !!kept, casting: !!where, reachable, away: downloads.away }) : "stream";
  // What became of Play sent to another player, said while it's still
  // where Play goes.
  // Worded as it's drawn, so a change of language redraws it.
  const [said, say] = useState<Said>({ to: "", words: null });
  const to = remote.group ? "group-" + remote.groupPick : (on?.id ?? missing ?? "");
  const setSaid = (words: Sentence | null, seen?: Said["seen"]) => say({ to, words, seen });
  // Where it plays now, the device Play goes to among them.
  const { sessions } = useSessions(remote.self);
  const plays = playsThere(props.work, remote, sessions);
  const destination = remote.group || on ? destinationSession(sessions, remote) : undefined;
  const there = plays.find(({ target }) => target.id === (destination?.id ?? on?.id)) ?? null;
  // Once it no longer plays there, that it does isn't said.
  const announced = sessions.find((s) => s.id === said.session?.id && s.work === said.session.work);
  const isThere = said.session ? !!announced : !!there;
  useEffect(() => {
    if (isThere) return () => say((was) => (was.seen === "elsewhere" ? { to: "", words: null } : was));
  }, [isThere]);
  /** Has a device that plays it pause, go on or stop; `done` is said once it has, or why it hasn't. */
  const tell = (target: Destination, type: "pause" | "resume" | "stop", done: Sentence) => {
    setSaid(null);
    const said = () => setSaid(done, "never");
    destinationCommand(client, target, type).then(said, (failed: Error) =>
      type === "stop" && nothingToStop(failed) ? said() : setSaid(asSaid(failed.message)),
    );
  };
  /** Pauses it on the device Play goes to, or has it go on there. */
  const toggle = ({ target, paused }: PlaysThere) => {
    const words = { title: props.title, name: target.name };
    tell(
      target,
      paused ? "resume" : "pause",
      sentence((t) => (paused ? t("player:play.playingOn", words) : t("player:play.pausedOn", words))),
    );
  };
  const stop = (target: Destination) =>
    tell(
      target,
      "stop",
      sentence((t) => t("player:play.stoppedOn", { name: target.name })),
    );
  // An AirPlay device that wants a PIN first: Play is sent again once
  // paired.
  const [pairing, setPairing] = useState<{
    id: string;
    name: string;
    again: () => void;
  } | null>(null);
  /**
   * Plays from `start_ms` (left out: the place) where Play goes, or `here`;
   * `way` plays the stream or the download kept here, whichever Play
   * doesn't (the stream then here); `work` is what plays, where that's
   * known only once Play is pressed (a show's next episode).
   */
  const start = (start_ms?: number, here = false, way: PlaysFrom = from, work = props.work, shortcut?: Selection) => {
    if (!shortcut && way === "downloaded" && kept) {
      setSaid(null);
      const at = start_ms ?? downloads?.resumeMs;
      // With no place on the page, whether one kept here is passed by is as the last check-in said.
      const turn = at === undefined && downloads?.inTurn ? { finished: false } : undefined;
      play({ title: props.title, ...(at === undefined ? {} : { start_ms: at }) }, true, props.work, turn);
      return;
    }
    if (way !== from) here = true;
    if (!props.available) {
      if (props.sayWhy) {
        // Said afresh each press, so it's read out again; why, from its
        // copies as read in the last 30 seconds (offline unless they say
        // so).
        setSaid(null);
        const saidWhy = (why: ReturnType<typeof whyNot>) =>
          setSaid(
            sentence(
              (t) =>
                `${t("player:unavailable.title")} ${why === "missing" ? t("player:unavailable.missing") : t("player:unavailable.inAFolder")}`,
            ),
          );
        void readPressed(client, { ...workQuery(props.work), staleTime: 30_000 }).then(
          (detail) => saidWhy(whyNot(detail.copies)),
          (error: Error) => (noAnswer(error) ? setSaid(asSaid(error.message)) : saidWhy("offline")),
        );
      }
      return;
    }
    const choice = props.choice ?? {};
    const follows = props.show === undefined ? {} : { from: { kind: "show" as const, id: props.show } };
    const group = shortcut ?? (!here ? remote.group : undefined);
    if (group) {
      const name = selectionName(group);
      const title = props.title;
      const round = takingUp();
      const owner = beginLaunch(group);
      say({ to, owner, words: sentence((t) => t("player:play.startingOn", { title, name })) });
      const settle = (next?: Said) =>
        say((was) => (was.owner !== owner ? was : owner.latest() && next ? next : { to: "", words: null }));
      void import("./remote/startGroup")
        .then((m) => {
          if (round !== takingUp() || !owner.selected()) return;
          return m.startGroup(client, group, { work, start_ms, ...follows }, { owner });
        })
        .then(
          (live) =>
            settle(
              live && round === takingUp()
                ? { to, owner, words: null, seen: "elsewhere", session: { id: live.id, work, title, name } }
                : undefined,
            ),
          (failed: Error) => settle(round === takingUp() ? { to, owner, words: asSaid(failed.message) } : undefined),
        )
        .finally(owner.finish);
      return;
    }
    if (why && !here) {
      // As the remote was: worded again from it as it's drawn.
      const was = remote;
      setSaid(sentence(() => away(was) ?? ""));
      return;
    }
    if (on && !here) {
      const target = on;
      const title = props.title;
      setSaid(sentence((t) => t("player:play.startingOn", { title, name: target.name })));
      sendCommand(target.id, {
        type: "play",
        work,
        title: props.title,
        ...(start_ms === undefined ? {} : { start_ms }),
        ...(choice.copy ? { copy: choice.copy } : {}),
        ...(typeof choice.audio === "number" ? { audio: choice.audio } : {}),
        ...(choice.subtitles === undefined ? {} : { subtitles: choice.subtitles }),
        ...follows,
      }).then(
        () =>
          setSaid(
            sentence((t) => t("player:play.playingOn", { title, name: target.name })),
            "elsewhere",
          ),
        (failed: Error) => {
          if (failed instanceof Refused && failed.code === "pairing_needed") {
            setSaid(null);
            setPairing({
              id: target.id,
              name: target.name,
              again: () => start(start_ms, here, way, work),
            });
            return;
          }
          // Stopped by them, it didn't fail.
          if (stoppedFirst(failed)) return setSaid(null);
          setSaid(sentence((t) => t("player:play.cantPlayOn", { name: target.name, why: failed.message })));
        },
      );
      return;
    }
    setSaid(null);
    const place = start_ms === undefined ? { resume: true } : { start_ms };
    play({ title: props.title, ...choice, ...place, ...follows }, false, work);
  };
  const words =
    said.to === to &&
    (!said.owner || said.owner.latest()) &&
    (announced && said.session
      ? sentence((t) =>
          t(announced.mode === "pause" ? "player:play.pausedOn" : "player:play.playingOn", {
            title: said.session!.title,
            name: said.session!.name,
          }),
        )
      : said.words);
  const heard = said.seen === "never" || (said.seen === "elsewhere" && isThere && !!props.lines);
  const status = (
    <>
      <p role="status" className={heard ? "sr-only" : "mt-2 text-sm text-muted empty:hidden"}>
        {words ? worded(words) : ""}
      </p>
      {pairing && pairing.id === to && (
        <CastPin
          target={pairing}
          onPaired={() => {
            setPairing(null);
            pairing.again();
          }}
          onCancel={() => setPairing(null)}
        />
      )}
    </>
  );
  return { start, where, status, plays, there, toggle, stop, kept, from, reachable };
}

/**
 * Reads ahead what Play plays from `start_ms` (left out: the place), when
 * it plays here (specs/playback.md#reading-ahead).
 */
function useAhead(props: { work: string; available: boolean; choice?: Tracks }, where: string | null | undefined) {
  return (start_ms?: number) => {
    if (!props.available || where) return;
    const { copy, audio, subtitles } = props.choice ?? {};
    readAhead({ work: props.work, start_ms, copy, audio, subtitles });
  };
}

/** Where a row of actions has what's under them drawn (where it plays, and why Play can't play): null until the row is drawn; with none, it's under Play. */
const BelowActions = createContext<HTMLElement | null | undefined>(undefined);

/** A row's actions, then where its title plays and why its Play can't: under them all, so the note's width leaves them side by side. */
export function WhyBelow({ children }: { children: ReactNode }) {
  const [below, setBelow] = useState<HTMLElement | null>(null);
  return (
    <>
      <BelowActions value={below}>{children}</BelowActions>
      <div ref={setBelow} className="below-actions" />
    </>
  );
}

export function PlayButton(props: {
  work: string;
  title: string;
  /** The show whose page it's on. */
  show?: string;
  resume?: { position_ms: number; duration_ms?: number | null } | null;
  /** Whether a copy plays now; else Play says why and stays focusable. */
  available: boolean;
  /** On art (the hero, a banner) or on paper. */
  onArt?: boolean;
  /** What the page chose to play: copy, audio, subtitles. */
  choice?: Tracks;
  /** A show's episode, named after the verb: "Resume S5 E4". */
  code?: string;
  /**
   * A line under the place, in place of its time left: a show's episode
   * and its time, "“Missiles” · 14 min left" (DESIGN.md#hero-and-banner).
   */
  note?: ReactNode;
  /** A show's Play: `work` is come to in turn, not chosen itself. */
  inTurn?: boolean;
  /** What an administrator's Forget takes when it can't play: a show, for its next episode's Play; else the work. */
  forgets?: { work: string; title: string };
}) {
  const { t } = useTranslation("player");
  const [open, setOpen] = useState(false);
  const main = useRef<HTMLButtonElement>(null);
  const more = useRef<HTMLButtonElement>(null);
  const away = useAway();
  const { start, where, status, there, toggle, stop, kept, from, reachable, ...now } = usePlayWhere({
    ...props,
    lines: true,
    downloads: { away, resumeMs: props.resume?.position_ms, inTurn: props.inTurn },
  });
  const { available: groups } = useGroups(props.available, open);
  const downloaded = from === "downloaded";
  // Playable: a copy on the server, or the download Play plays; the ▾ also offers a download kept here.
  const plays = props.available || downloaded;
  const opens = plays || !!kept;
  const resume = props.resume;
  const place = share(resume);
  // Played here, the start of what Play plays is read ahead as the page
  // opens, and what the button pointed at plays as it is: it starts sooner.
  const ahead = useAhead({ ...props, available: props.available && !downloaded }, where);
  const resumes = !!resume;
  const { copy, audio, subtitles } = props.choice ?? {};
  useEffect(
    () => ahead(resumes ? undefined : 0),
    [props.work, props.available, downloaded, where, copy, audio, subtitles, resumes],
  );
  const verb = props.code
    ? t("play.verbCode", {
        verb: resume ? t("play.resume") : t("play.play"),
        code: props.code,
      })
    : resume
      ? t("play.resume")
      : t("play.play");
  // The device Play goes to plays it already: Play is its pause, never a restart.
  const pauses = there?.target.can.includes("pause") ? there : null;
  const does = pauses && (pauses.paused ? t("play.continue") : t("play.pause"));
  const label = downloaded
    ? t("play.verbDownloaded", { verb })
    : where
      ? t("play.verbOn", { verb: does ?? verb, where: pauses?.target.name ?? where })
      : verb;
  const below = use(BelowActions);
  const why = !plays && (
    <Unavailable work={props.work} forgets={props.forgets ?? { work: props.work, title: props.title }} />
  );
  const under = (now.plays.length > 0 || why) && (
    <>
      <CastLines
        there={now.plays}
        code={props.code}
        onStop={(target) => {
          // Its button goes with it.
          main.current?.focus();
          stop(target);
        }}
      />
      {why}
    </>
  );
  return (
    <div className={props.onArt ? "play-group on-art" : "play-group"}>
      <span className="split-play" data-alternatives={where || kept || groups.length ? "" : undefined}>
        <button
          ref={main}
          type="button"
          className="action"
          data-page-start=""
          aria-disabled={(!plays && !pauses) || undefined}
          aria-describedby={plays ? undefined : `${props.work}-unavailable`}
          // Resume plays from the place; Play from the start (a download, from where it got to here).
          onClick={() => (pauses ? toggle(pauses) : start(resume || downloaded ? undefined : 0))}
          onPointerEnter={() => ahead(resume ? undefined : 0)}
          onFocus={() => ahead(resume ? undefined : 0)}
        >
          <PlayMark pause={!!pauses && !pauses.paused} />
          {label}
        </button>
        <button
          ref={more}
          type="button"
          className="action play-where"
          data-page-start=""
          aria-label={t("play.moreWays")}
          title={t("play.moreWays")}
          aria-expanded={open}
          aria-disabled={!opens || undefined}
          onClick={() => opens && setOpen(!open)}
        >
          <Icon name="down" />
        </button>
      </span>
      <Menu
        label={t("play.moreWays")}
        title={t("play.moreWays")}
        open={open}
        onClose={() => setOpen(false)}
        trigger={more}
        className="more-menu"
      >
        <p className="menu-head">{t("play.justThisTime")}</p>
        {/* No copy the server can reach: the download kept here alone. */}
        {plays && (
          <button
            type="button"
            onPointerEnter={() => ahead(0)}
            onFocus={() => ahead(0)}
            onClick={() => {
              setOpen(false);
              start(0);
            }}
          >
            <Icon name="restart" />
            <span className="min-w-0 wrap-anywhere">
              {t("play.fromStart")}
              <small>
                {downloaded ? t("play.downloadedHere") : where ? t("play.onWhere", { where }) : t("play.hereInBrowser")}
              </small>
            </span>
          </button>
        )}
        {open &&
          groups.map((group) => (
            <button
              type="button"
              key={group.id}
              onClick={() => {
                setOpen(false);
                more.current?.focus();
                start(resume ? undefined : 0, false, "stream", props.work, selected(group));
              }}
            >
              <Icon name="screens" />
              <span className="min-w-0 wrap-anywhere">
                {t("play.verbOn", { verb, where: group.name })}
                <small>{deviceCount(group.members.length)}</small>
              </span>
            </button>
          ))}
        {/* Stream only while Bosh can be reached, and a copy there plays. */}
        {kept && (!downloaded || (reachable && props.available)) && (
          <OtherWay
            kept={kept}
            downloaded={downloaded}
            verb={resume ? t("play.resume") : t("play.play")}
            onChoose={() => {
              setOpen(false);
              // The download from where it got to here; the stream as Play would.
              start(downloaded && !resume ? 0 : undefined, false, downloaded ? "stream" : "downloaded");
            }}
          />
        )}
        {(resume || where) && plays && !downloaded && (
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              start(resume ? undefined : 0, true);
            }}
          >
            <Icon name="right" />
            <span>
              {t("play.verbHere", { verb })}
              <small>{t("play.inBrowser")}</small>
            </span>
          </button>
        )}
      </Menu>
      {resume && place !== null && resume.duration_ms ? (
        <p className="play-place">
          <progress max={1} value={place} aria-label={t("play.progress")} />
          {!props.note && <span>{timeLeft(resume.position_ms, resume.duration_ms)}</span>}
        </p>
      ) : null}
      {props.note && <p className="play-note">{props.note}</p>}
      {status}
      {under && (below === undefined ? under : below && createPortal(under, below))}
    </div>
  );
}

/**
 * The ▾'s other way to play, where a download is kept here: the download
 * where Play streams ("Play the downloaded copy", "Downloaded · 720p"), the stream where
 * Play plays the download.
 */
function OtherWay(props: { kept: Kept; downloaded: boolean; verb: string; onChoose: () => void }) {
  const { t } = useTranslation("player");
  return (
    <button type="button" onClick={props.onChoose}>
      <Icon name={props.downloaded ? "online" : "downloaded"} />
      <span>
        {props.downloaded ? t("play.stream") : t("play.playDownloaded", { verb: props.verb })}
        <small>
          {props.downloaded ? t("play.fromServer") : t("play.downloadedSize", { size: sizeWords(props.kept.size) })}
        </small>
      </span>
    </button>
  );
}

/**
 * TV layout gives From the start its own button after Play
 * (DESIGN.md#hero-and-banner, shell/tv.css).
 */
export function FromTheStart(props: {
  work: string;
  title: string;
  /** The show whose page it's on. */
  show?: string;
  label: string;
  available: boolean;
  choice?: Tracks;
}) {
  const { t } = useTranslation("player");
  const { start, where, status } = usePlayWhere({ ...props, lines: true });
  const ahead = useAhead(props, where);
  return (
    <>
      <button
        type="button"
        className="sheet-secondary tv-start"
        aria-label={props.label}
        aria-disabled={!props.available || undefined}
        onClick={() => start(0)}
        onPointerEnter={() => ahead(0)}
        onFocus={() => ahead(0)}
      >
        <Icon name="restart" />
        {t("play.fromStart")}
      </button>
      <div className="tv-start-status">{status}</div>
    </>
  );
}

/** The folders that a work's files `pick` takes are in, each once. */
function foldersOf(
  copies: readonly CopyInfo[],
  folders: readonly Folder[],
  pick: (file: NonNullable<CopyInfo["files"]>[number], folder: Folder) => boolean,
): Folder[] {
  const found = new Map<string, Folder>();
  for (const copy of copies) {
    for (const file of copy.files ?? []) {
      const folder = folderOf(file.path, folders);
      if (folder && pick(file, folder)) found.set(folder.id, folder);
    }
  }
  return [...found.values()];
}

/** The folders out of reach that a work's copies are in, each once. */
export function offlineFolders(copies: readonly CopyInfo[], folders: readonly Folder[]): Folder[] {
  return foldersOf(copies, folders, (file, folder) => !file.available && !folder.reachable);
}

/** The folders that a work's missing files were in, each once. */
export function missingFolders(copies: readonly CopyInfo[], folders: readonly Folder[]): Folder[] {
  return foldersOf(copies, folders, (file) => file.unavailable === "missing");
}

/**
 * Why none of a work's copies plays: `missing` when each one's files are
 * missing (it won't play when a folder is back), else `offline` (one may
 * play when its folder is back; any missing besides are `mixed`).
 */
export function whyNot(copies: readonly CopyInfo[]): "missing" | "offline" | "mixed" {
  const unplayable = copies.filter((c) => !c.available);
  const missing = unplayable.filter((c) => c.unavailable === "missing").length;
  if (missing > 0 && missing === unplayable.length) return "missing";
  return missing > 0 ? "mixed" : "offline";
}

/** "/volume1/media/Movies, which the server hasn't been able to reach since today at 9:41 PM" */
function OutOfReach({ folder }: { folder: Folder }) {
  const { t } = useTranslation("player");
  const root = <span className="font-mono break-all">{folder.root}</span>;
  return folder.offline_since ? (
    <Trans
      t={t}
      i18nKey="unavailable.unreachableSince"
      values={{ when: when(folder.offline_since) }}
      components={{ root }}
    />
  ) : (
    <Trans t={t} i18nKey="unavailable.unreachable" components={{ root }} />
  );
}

/**
 * Why Play does nothing: no copy can be reached. Its files are missing (a
 * scan found them gone, and holds them while so many are missing at once),
 * or in a folder that's offline; either way nothing has been removed, and
 * Try again asks the server again. An administrator is also told which
 * folder, and since when it's been offline, matching the copies' files to
 * the library's folders, with the way to them in Settings, and can forget
 * the files if they're gone for good.
 */
function Unavailable({ work, forgets }: { work: string; forgets: { work: string; title: string } }) {
  const { t } = useTranslation(["player", "common", "work"]);
  const client = useQueryClient();
  const me = client.getQueryData<Me>(["me"]);
  const admin = isAdmin(me);
  // The work's page has its copies already, and isn't asked again for
  // them; elsewhere they're asked for.
  const detail = useQuery({ ...workQuery(work), staleTime: 30_000 });
  // Which folder is offline now, not a minute ago.
  const folders = useFolders(admin, true);
  const copies = detail.data?.copies ?? [];
  const why = whyNot(copies);
  const offline = admin ? offlineFolders(copies, folders) : [];
  const missing = admin ? missingFolders(copies, folders) : [];
  const [trying, setTrying] = useState(false);
  // Asked again and still unavailable (else this is gone), or not answered, in the words that say so.
  const [tried, setTried] = useState<"still" | Sentence | null>(null);
  const [forgetting, setForgetting] = useState(false);
  useFocusNearby(forgetting);
  const [forgot, setForgot] = useState("");
  // Offered only once there's something to forget: a stack's missing disc
  // beside one that's there isn't.
  const unplayable = useUnplayable(forgets.work, admin);
  const retry = async () => {
    setTrying(true);
    setTried(null);
    const query = workQuery(work);
    try {
      await Promise.all([
        readPressed(client, { ...query, staleTime: 0 }),
        // What else is read of it: how many of its files can't play.
        client.refetchQueries({
          queryKey: query.queryKey,
          predicate: (q) => q.queryKey.length > query.queryKey.length,
        }),
        client.refetchQueries({ queryKey: ["home"] }),
        // Whether its folders are back.
        ...(admin ? [client.refetchQueries({ queryKey: ["settings", "library"] })] : []),
      ]);
      setTried("still");
    } catch (error) {
      // Refused, as when it's gone or they're signed out: the page hears of it by its own read.
      if (!noAnswer(error) && (error as Failure).status < 500)
        await client.refetchQueries({ queryKey: query.queryKey, exact: true });
      // Nothing is known of its folder.
      setTried(asSaid((error as Error).message));
    } finally {
      setTrying(false);
    }
  };
  const folderWords =
    why === "missing" ? (
      missing.length === 1 ? (
        <Trans
          t={t}
          i18nKey="unavailable.missingFrom"
          components={{ root: <span className="font-mono break-all">{missing[0]!.root}</span> }}
        />
      ) : (
        t("unavailable.missing")
      )
    ) : offline.length === 0 ? (
      t("unavailable.inAFolder")
    ) : offline.length === 1 ? (
      <Trans t={t} i18nKey="unavailable.inFolder" components={{ folder: <OutOfReach folder={offline[0]!} /> }} />
    ) : (
      <>
        {t("unavailable.inFolders")}{" "}
        {offline.map((folder, i) => (
          <Fragment key={folder.id}>
            {i > 0 && (i === offline.length - 1 ? t("andLast") : t("common:list.separator"))}
            <span className="font-mono break-all">{folder.root}</span>
            {folder.offline_since && ` ${t("unavailable.since", { when: when(folder.offline_since) })}`}
          </Fragment>
        ))}
        .
      </>
    );
  const nothingRemoved =
    why === "missing"
      ? t("unavailable.nothingRemovedMissing")
      : offline.length > 1
        ? t("unavailable.nothingRemovedFolders")
        : t("unavailable.nothingRemovedFolder");
  const stillWords =
    why === "missing"
      ? t("unavailable.stillMissing")
      : offline.length > 1
        ? t("unavailable.stillFolders")
        : t("unavailable.stillFolder");
  return (
    <Notice
      tone="trouble"
      icon="offline"
      live={false}
      className="mt-3 max-w-[40rem]"
      title={t("unavailable.title")}
      action={
        <span className="flex flex-wrap items-center gap-3">
          <Button kind="secondary" icon="refresh" busy={trying && t("unavailable.trying")} onClick={() => void retry()}>
            {t("unavailable.tryAgain")}
          </Button>
          {unplayable.missing + unplayable.offline > 0 && (
            <Button kind="quiet-danger" onClick={() => setForgetting(true)}>
              {t("work:forget.open")}
            </Button>
          )}
          {admin && (
            <Link to="/settings/libraries">
              {offline.length + missing.length === 1 ? t("unavailable.seeLocation") : t("unavailable.seeLocations")}
            </Link>
          )}
        </span>
      }
    >
      <p id={`${work}-unavailable`}>
        {folderWords} {why === "mixed" && `${t("unavailable.othersMissing")} `}
        {/* Who can bring it back: an administrator is shown where, above. */}
        {!admin &&
          `${me?.server?.owner ? t("unavailable.whoBringsNamed", { owner: me.server.owner }) : t("unavailable.whoBrings")} `}
        {nothingRemoved}
      </p>
      <p role="status" className="text-sm">
        {forgot || (tried === "still" ? stillWords : tried ? worded(tried) : "")}
      </p>
      {forgetting && (
        <ForgetFiles
          work={forgets.work}
          title={forgets.title}
          onClose={() => setForgetting(false)}
          onDone={(said) => {
            setForgetting(false);
            setForgot(said);
          }}
        />
      )}
    </Notice>
  );
}
