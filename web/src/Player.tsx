// The player (specs/web.md#the-player; DESIGN.md#the-players-controls), kept
// to what the server decides: it asks to play with the browser's profile,
// plays the address it's given (the file in `<video>`, or HLS, through
// hls.js where the browser doesn't play HLS itself), and reports where it
// is and what it measures. The quality is the server's too
// (specs/playback.md#quality): the menu lists what the copy offers, and in
// Automatic a report's answer may name another quality. Either way the next
// stream is made ready beside the one playing, which plays on until the new
// one can take over from where it got to. Audio and subtitles are the
// server's choice too (specs/playback.md#subtitles): the menu lists the
// copy's tracks, a pick is a new stream as a quality is, and text comes
// beside the stream as WebVTT, shown by the browser in the person's style
// and timing. A copy of several parts played as it is plays its files one
// after the other, in one timeline (specs/playback.md#streams); streamed,
// the server joins them.
//
// Drawn on night over the whole window, with controls that hide while it
// plays; left while it plays, it carries on small in a corner (player/layer).
//
// Here is what's asked, what plays, and what the controls, keys and remotes
// do; each part that stands alone is in player/: the request (ask.ts), the
// video and its reports (Playing.tsx), the codecs refused (refused.ts).
import { useTranslation } from "react-i18next";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties } from "react";
import { useLocation, useNavigate } from "react-router";
import { Failure, isAdmin, noAnswer, workQuery, type Me, type WorkDetail } from "./api";
import { refreshWatchState } from "./watchState";
import { audioLabel, clock, timeLeft } from "./format";
import { asSaid, i18n, sentence, t, worded, type Sentence } from "./i18n";
import { joinedAt, outputAt, playsParts } from "./parts";
import { Details, SettingsPanel, TracksPanel, type PanelName } from "./player/panels";
import { chose, firstAsk, play, type Ask } from "./player/ask";
import { modeWords, playsAs } from "./player/playbackWords";
import { EndedCard, ErrorCard, ResumeCard, StartingCard } from "./player/cards";
import { CastButton, CastPanel } from "./player/CastPanel";
import type { Failed } from "./player/failures";
import { Help } from "./player/Help";
import { PIcon } from "./player/icons";
import { commandFor, type Command } from "./player/keys";
import { inIntro, SkipIntro, UpNext, useMarkers, useNextUp, useSkipAlone, useUpNext } from "./player/markers";
import { QueuePanel } from "./player/QueuePanel";
import { useMedia, type Handle } from "./player/media";
import { localPause, localSeek, playingHere } from "./player/attachment";
import type { Receiver } from "./player/synchronized";
import { useMediaSession, type SessionActions } from "./player/mediaSession";
import { MiniBar } from "./player/MiniBar";
import { useMoving } from "./player/moving";
import { Playing, type StopNote } from "./player/Playing";
import { useHiding } from "./player/hiding";
import { NotLoaded } from "./player/notLoaded";
import { usePip } from "./player/pip";
import { loadStyle, saveStyle, SPEEDS, speedLabel, type SubtitleStyle } from "./player/prefs";
import { useFullScreen, useVolume } from "./player/hooks";
import { problemOf, visible } from "./player/problems";
import { refuse, type Refused } from "./player/refused";
import { SeekBar } from "./player/SeekBar";
import {
  closePlayer,
  discardReceiver,
  forgetSession,
  notePlaying,
  noteSession,
  openAddress,
  watchingHere,
  type Opened,
} from "./player/store";
import { playUnpressed, skipThen } from "./player/unpressed";
import {
  browserCodes,
  obey,
  reportState,
  useRemote,
  wordedName,
  type PlayerCommand,
  type TargetState,
} from "./remote/socket";
import { useAutoplay } from "./queue/Autoplay";
import {
  change as queueChange,
  entryLabel,
  entryName,
  entryNames,
  entryPictures,
  queueKey,
  queueQuery,
  upcoming,
  type Entry,
} from "./queue/data";
import { QIcon } from "./queue/icons";
import { onTv } from "./shell/tv";
import { qualityLabel, type QualityName } from "./quality";
import { readPressed } from "./queries";
import type { components } from "./schema";
import { announce, dialogUnsaved } from "./ui/backOut";
import { keptBy, playEnded } from "./downloads/collector";
import { givenName, thisDeviceQuery } from "./downloads/data";
import { comesAfter } from "./downloads/inTurn";
import { downloadedPath, keptFor, useAway } from "./downloads/playHere";
import { answerWithin, within } from "./offline/keep";
import { reachable } from "./offline/reach";
import { subtitleLabel } from "./subtitles";
import { episodeCode } from "./shows/episodes";
import "./player/player.css";
import { BareButton, matches, namesInTitle, NamesLine, usePageTitle } from "./ui";
import { giveBack, modalOpen } from "./ui/modal";

type Decision = components["schemas"]["Decision"];
type Change = components["schemas"]["QualityChange"];

/** A stream that fails is asked for again this many times, then the failure shown. */
const RETRIES = 2;
/** A notice in the corner shows this long. */
const NOTICE_FOR_MS = 6_000;
/** A queue kept from earlier is said this long, with Show it and Clear it. */
const KEPT_FOR_MS = 15_000;

/** Why Automatic stepped down, in words. */
function loweredFor(reason: string): string {
  const key = `player:ui.loweredFor.${reason}`;
  return i18n.exists(key) ? t(key as `player:ui.loweredFor.${"network" | "device"}`) : reason;
}

/** How playing ended: played to the end, ended by the server, or failing too often. */
interface Ended {
  at: number;
  why: "end" | "gone" | "failing";
  /** Ended by an administrator in Activity: who, and what they said. */
  stop?: StopNote;
}

/** Whether the pointer is coarse (a finger), where a tap shows the controls rather than pausing. */
function coarse(): boolean {
  return matches("(pointer: coarse)");
}

const idleSubscription = () => () => {};
const noGroup = () => false;

export function PlayerPage(props: {
  receiver?: Receiver;
  staged?: boolean;
  work: string;
  opened: Opened | null;
  /** A list started since with this work, playing already: it plays on, and the list's rest follows it. */
  list?: Opened;
  /** Small in a corner, while the person browses. */
  mini: boolean;
  /** Leaves the player, which plays on in a corner. */
  onLeave: () => void;
  /** Stops it and closes the player. */
  onClose: () => void;
  /** It plays on a device now: as Stop does, and `said` is read out. */
  onMoved: (said: Sentence) => void;
  /** Brings the small player back over the window. */
  onExpand: (title?: string) => void;
}) {
  const { t } = useTranslation(["common", "player", "queue"]);
  const { work, mini, list, receiver, staged } = props;
  const groupPaused = useSyncExternalStore(receiver?.subscribe ?? idleSubscription, receiver?.paused ?? noGroup);
  const location = useLocation();
  const navigate = useNavigate();
  // What the page chose counts for the first request only: a reload, or
  // coming Back here, asks again where to start.
  const [opened] = useState(() => props.opened);
  useEffect(() => {
    if (location.pathname !== `/play/${work}`) return;
    const chosen = list ?? opened;
    if (chosen && Object.keys(chosen).some((key) => key !== "title")) {
      navigate(location.pathname + location.search + location.hash, {
        replace: true,
        state: chosen.title ? { title: chosen.title } : null,
      });
    }
    // Once, as the player opens, and as each list starts with what it plays.
  }, [list]);
  const client = useQueryClient();
  const me = client.getQueryData<Me>(["me"]);
  const admin = isAdmin(me);
  // The work, for its title, picture, place and copies' tracks: as its page has it.
  const info = useQuery({
    ...workQuery(work),
    retry: false,
    // The place as it is now, not as a page had it before this played.
    refetchOnMount: "always",
  });
  const title = opened?.title ?? info.data?.title ?? null;
  // An episode's title line: its show, then "S5 E4 · Missiles" under it.
  const place = info.data?.show;
  const episodeLine =
    place && info.data
      ? place.season != null
        ? `${episodeCode(place.season, place.number, place.also_numbers)} · ${info.data.title}`
        : info.data.title
      : null;
  // The window's title, while the player covers it: what plays, as its heading has it.
  usePageTitle(place ? [place.title, episodeLine] : title, !mini);

  const [decision, setDecision] = useState<Decision | null>(null);
  // A stream being made ready to take over from `decision`.
  const [next, setNext] = useState<Decision | null>(null);
  const [error, setError] = useState<Error | null>(null);
  // Worded as it's drawn, so a change of language redraws it.
  const [notice, setNotice] = useState<Sentence | null>(null);
  // Up next's count from a queue this device left earlier, picked up as this played: said once.
  const [kept, setKept] = useState<number | null>(null);
  const [ended, setEnded] = useState<Ended | null>(null);
  // Asked where to start, with the place: when the player opened without being told.
  const [prompt, setPrompt] = useState<{ at: number; length: number | null } | null>(null);
  // The next request: what the page chose, else held until it's known whether to ask.
  const [ask, setAsk] = useState<Ask | null>(() => (receiver || chose(opened) ? firstAsk(opened) : null));
  // What last put the rest of a list in Up next: the opening, or a list started since.
  const followed = useRef<Opened | null>(null);
  // The audio the person chose, of the copy it's in: asked for again while that copy plays.
  const audioPicked = useRef<{ track: number; copy: string } | undefined>(
    opened && typeof opened.audio === "number" && typeof opened.copy === "string"
      ? { track: opened.audio, copy: opened.copy }
      : undefined,
  );
  // Streams that failed since the person last asked to play.
  const failures = useRef(0);
  // Codecs this browser failed to decode in this work: left out of the
  // profile asked with from then on, so the server converts them.
  const refused = useRef<Refused>({ work, audio: [], video: [], guessed: [], guessedFrom: 0 });
  if (refused.current.work !== work) {
    refused.current = { work, audio: [], video: [], guessed: [], guessedFrom: 0 };
  }
  // Where the stream playing now is, in ms; and where the next one takes over.
  const position = useRef<() => number>(() => 0);
  const [handoff, setHandoff] = useState<number | null>(null);
  // The stream playing replaced another outright (a retry): it carries on muted where sound is refused.
  const [replaced, setReplaced] = useState(false);
  // The session the queue played on its own (the next episode), if one did.
  const [autoplayed, setAutoplayed] = useState<string | null>(null);
  // The session of the stream playing, which has the queue.
  const holds = useRef<string | null>(null);
  // A change of stream under way: others wait for it, and the menus show it.
  const changing = useRef(false);
  // Binding a synchronized replacement retires its predecessor on
  // the server before the new video can fire canplay.
  const retired = useRef(false);
  const superseded = (id: string) => {
    if (!receiver) return false;
    if (holds.current !== id || !receiver.active) return true;
    if (changing.current) retired.current = true;
    return changing.current;
  };
  const [busy, setBusyState] = useState(false);
  const setBusy = (on: boolean) => {
    changing.current = on;
    setBusyState(on);
  };
  // The subtitles the person picked here (track null: Off) and the copy
  // they're of, once the server took them: asked for again when the same
  // copy plays at another quality, so the same track plays rather than one
  // like it. A track is a copy's own: another copy gets the choice kept.
  const picked = useRef<{ track: number | null; copy: string } | undefined>(undefined);
  // The last subtitles shown, for C to turn back on.
  const lastSubtitles = useRef<number | null>(null);

  // Not told where to start: the place, if there is one, is asked about.
  const finding = ask === null && !prompt && !error;
  // Since Try again was pressed, if it was: an answer from before it isn't what it asks for.
  const askedAt = useRef(0);
  useEffect(() => {
    if (!finding || info.isFetching) return;
    let over = false;
    const notRead = async (failed: Error) => {
      const unreachable = noAnswer(failed);
      // A download of it kept here plays while Bosh can't be reached (downloads/playHere.ts); not from the corner.
      const kept = unreachable && !mini && (await isKept(work));
      if (over) return;
      // Refused or failing, it plays from the server's place, unasked.
      if (!unreachable) return setAsk(firstAsk(opened));
      if (!kept) return setError(failed);
      const at = info.data?.resume?.position_ms;
      void navigate(downloadedPath(work), { replace: true, state: at ? { fromMs: at } : null });
      closePlayer();
    };
    const read = ({ resume, duration_ms }: WorkDetail) => {
      if (over) return;
      // Left for the corner meanwhile: nobody to ask; it plays on from the place.
      if (resume && resume.position_ms > 0 && mini) setAsk({ ...firstAsk(opened), start_ms: resume.position_ms });
      else if (resume && resume.position_ms > 0)
        setPrompt({ at: resume.position_ms, length: resume.duration_ms ?? duration_ms ?? null });
      else setAsk(firstAsk(opened));
    };
    // Only as fetched now.
    if (info.isFetchedAfterMount && info.status === "success" && info.dataUpdatedAt >= askedAt.current) read(info.data);
    // The page's own read waits for a connection: opened, the player says at once that there's none.
    else if (info.isPaused) readPressed(client, { ...workQuery(work), staleTime: 0, retry: false }).then(read, notRead);
    else if (info.error) void notRead(info.error);
    return () => {
      over = true;
    };
  }, [
    finding,
    mini,
    info.isFetching,
    info.isPaused,
    info.isFetchedAfterMount,
    info.status,
    info.data,
    info.dataUpdatedAt,
  ]);

  // The stream the controls drive, and its state.
  const [handle, setHandle] = useState<Handle | null>(null);
  // Of a copy of several parts played as it is, the part playing.
  const [part, setPart] = useState<{ index: number; of: number } | null>(null);
  const media = useMedia(handle);

  // The store knows what plays, so opening this work again with the same choice plays on.
  useEffect(() => {
    if (decision && !staged)
      notePlaying(work, {
        copy: decision.copy,
        audio: decision.audio ?? null,
        subtitles: decision.subtitles?.track ?? null,
      });
  }, [work, decision, staged]);

  // The request for the ask in hand, so an effect run again for the same
  // ask (React's StrictMode, as the dev server runs it) takes its answer
  // rather than asking twice: a second session would end the first (#415).
  const asked = useRef<{ work: string; ask: Ask; answer: Promise<Decision> } | null>(null);
  useEffect(() => {
    if (!ask || (receiver && !receiver.active)) return;
    // A prepare plan may have changed to pause while the player loaded.
    if (receiver?.plan.mode === "pause" && watchingHere()) return receiver.fail();
    let cancelled = false;
    if (!ask.beside) {
      setDecision(null);
      setNext(null);
      setError(null);
      setEnded(null);
      setHandoff(null);
      setHandle(null);
      setPart(null);
    }
    const same = asked.current?.work === work && asked.current.ask === ask ? asked.current.answer : null;
    const answer = same ?? play(work, ask, refused.current, receiver);
    asked.current = { work, ask, answer };
    answer.then(
      (decided) => {
        if (cancelled || (receiver && !receiver.active)) return;
        if (receiver && !decided.seekable) {
          receiver.fail(decided.session);
          return;
        }
        // Kept only as shown: subtitles left out aren't asked for again.
        if (ask.subtitles !== undefined)
          picked.current =
            (decided.subtitles?.track ?? null) === ask.subtitles
              ? { track: ask.subtitles, copy: decided.copy }
              : undefined;
        if (ask.audioPicked && typeof ask.audio === "number" && decided.audio === ask.audio)
          audioPicked.current = { track: ask.audio, copy: decided.copy };
        if (ask.beside) setNext(decided);
        else {
          setBusy(false);
          // Taken from the queue, it starts as a first stream does. One
          // the queue played on its own waits for a press rather than play
          // on muted where sound is refused: nobody may be there to turn
          // it on.
          setReplaced(!!ask.replaces && !ask.entry);
          // Played again after a failure, it still does.
          setAutoplayed((was) => (ask.autoplayed || (!!ask.replaces && ask.replaces === was) ? decided.session : null));
          setDecision(decided);
          // A queue this device left earlier, picked up: said once.
          if (decided.queue_kept) setKept(decided.queue_kept);
        }
      },
      (failed: Error) => {
        if (cancelled) return;
        setBusy(false);
        if (receiver && (!ask.beside || retired.current)) {
          if (receiver.active) announce(failed.message);
          receiver.fail(ask.replaces);
          return;
        }
        // The one playing plays on.
        if (ask.beside) setNotice(sentence((t) => t("player:ui.cantChange", { why: failed.message })));
        else {
          setError(failed);
          // None in place of the one that failed: that play is over.
          if (ask.replaces) void playEnded(me);
        }
      },
    );
    return () => {
      cancelled = true;
    };
  }, [work, ask]);

  // Again: the audio the person chose stays, with its copy. Played again
  // from its end, a copy the page asked for stays too, as the one that
  // played to the end; after a failure, any copy may play, as the one
  // that failed may be the trouble. The subtitles kept as chosen are
  // found on whichever plays.
  const again = (position: number, replaces?: string, copy?: string | null) => {
    const named = copy && typeof opened?.copy === "string" ? { copy } : {};
    const audio = audioPicked.current ? { copy: audioPicked.current.copy, audio: audioPicked.current.track } : {};
    setAsk({ start_ms: position, replaces, ...named, ...audio });
  };
  /** The copy that played to its end; null when playing ended in a failure. */
  const endedOn = useRef<string | null>(null);
  const failed = (position: number, d: Decision, why?: Failed) => {
    // A browser's own failure sends no stop to answer.
    const stopped = () => {
      setDecision(null);
      setNext(null);
      setHandle(null);
      void playEnded(me);
    };
    if (receiver && why?.notLoaded !== undefined) return receiver.fail(d.session);
    if (why?.notLoaded !== undefined) {
      setError(new NotLoaded(why.notLoaded, position, d.copy));
      stopped();
      return;
    }
    const copy = info.data?.copies.find((c) => c.id === d.copy);
    // A codec left out changes what's sent next, so it isn't the same
    // failure again and doesn't count: the server gets to AAC and H.264
    // however many it converted to on the way. A video codec is left out
    // once, and an audio codec once between two of them, so this ends.
    if (!(why?.decode && refuse(refused.current, d, why, copy, position, sourceAt(d, position)))) failures.current += 1;
    if (failures.current > RETRIES) {
      if (receiver) return receiver.fail(d.session);
      endedOn.current = null;
      setEnded({ at: position, why: "failing" });
      stopped();
    } else {
      again(position, d.session);
    }
  };
  /** The file `d` plays at `at`, of a copy of several parts: the one playing. */
  const sourceAt = (d: Decision, at: number) =>
    // Of files played one after the other, the player knows which.
    (part && playsParts(d) ? d.parts[part.index] : joinedAt(d.parts, at))?.source ?? null;
  /**
   * Plays at another quality, or with other audio or subtitles, from where
   * it is, the new stream made ready beside this one. False when it can't
   * now: another change is under way.
   */
  const change = (to: { quality?: QualityName; subtitles?: number | null; audio?: number }): boolean => {
    if (!decision || changing.current || staged) return false;
    retired.current = false;
    setBusy(true);
    setNotice(null);
    // The same copy: a quality or tracks change the stream, not what's played.
    const kept = picked.current?.copy === decision.copy ? { subtitles: picked.current.track } : {};
    const audio = audioPicked.current?.copy === decision.copy ? { audio: audioPicked.current.track } : {};
    const chosenAudio = to.audio === undefined ? {} : { audioPicked: true };
    setAsk({
      start_ms: position.current(),
      replaces: decision.session,
      ...kept,
      ...audio,
      ...to,
      ...chosenAudio,
      copy: decision.copy,
      beside: true,
    });
    return true;
  };
  const changeTo = (quality: QualityName) => change({ quality });
  const changeSubtitles = (subtitles: number | null) => change({ subtitles });

  /** Automatic stepped: play again at `auto`, which carries the step on. */
  const [lastStep, setLastStep] = useState<Sentence | null>(null);
  const stepped = (step: Change) => {
    if (!decision || changing.current) return;
    changeTo("auto");
    const { offered } = decision.quality;
    const at = clock(position.current());
    const reason = step.reason;
    if (reason) {
      setNotice(sentence((t) => t("player:ui.lowered", { label: qualityLabel(step.quality, offered) })));
      setLastStep(
        sentence((t) =>
          t("player:ui.downTo", { label: qualityLabel(step.quality, offered), at, why: loweredFor(reason) }),
        ),
      );
    } else {
      setLastStep(sentence((t) => t("player:ui.upTo", { label: qualityLabel(step.quality, offered), at })));
    }
  };

  /** The next stream is ready: it takes over from where this one got to. */
  const ready = () => {
    if (!next) return;
    setHandoff(position.current());
    setDecision(next);
    holds.current = next.session;
    setNext(null);
    setBusy(false);
  };

  /** The next stream didn't get ready: it's asked for again, at the quality it was asked at, replacing this one outright. */
  const notReady = () => {
    if (!decision || !ask) return;
    setNext(null);
    setAsk({
      ...ask,
      start_ms: position.current(),
      replaces: receiver && next ? next.session : decision.session,
      beside: false,
    });
  };

  // ---- What the person sets ----
  const { volume, setVolume, setVolumeNow } = useVolume(staged, receiver);
  const [rate, setRate] = useState(1);
  const [style, setStyleState] = useState<SubtitleStyle>(loadStyle);
  const [offset, setOffset] = useState(0);
  // What a stream that takes over starts with.
  const prefs = useRef({ level: volume.level, muted: volume.muted, rate });
  prefs.current = { level: volume.level, muted: volume.muted, rate };
  const setStyle = (to: SubtitleStyle) => {
    setStyleState(to);
    saveStyle(to);
  };
  useEffect(() => {
    if (!handle) return;
    handle.video.volume = volume.level / 100;
    handle.video.muted = volume.muted || volume.level === 0;
    if (receiver) return;
    handle.video.defaultPlaybackRate = rate;
    handle.video.playbackRate = rate;
  }, [handle, volume, rate]);

  // ---- Said aloud, and shown in the corner ----
  const [said, setSaid] = useState({ text: "", n: 0 });
  const say = (text: string) => setSaid((before) => ({ text, n: before.n + 1 }));
  useEffect(() => {
    if (!notice) return;
    const gone = setTimeout(() => setNotice(null), NOTICE_FOR_MS);
    return () => clearTimeout(gone);
  }, [notice]);
  useEffect(() => {
    if (kept === null) return;
    const gone = setTimeout(() => setKept(null), KEPT_FOR_MS);
    return () => clearTimeout(gone);
  }, [kept]);

  // ---- Panels, details and help ----
  const [panel, setPanel] = useState<{ name: PanelName; view: string } | null>(null);
  const [details, setDetails] = useState(false);
  const [help, setHelp] = useState(false);
  // The queue's panel, and what opened it, for focus to go back to.
  const [queueOpen, setQueueOpen] = useState(false);
  const queueButton = useRef<HTMLButtonElement>(null);
  const queueFrom = useRef<HTMLElement | null>(null);
  const castButton = useRef<HTMLButtonElement>(null);
  const tracksButton = useRef<HTMLButtonElement>(null);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const playButton = useRef<HTMLButtonElement>(null);
  const root = useRef<HTMLElement>(null);
  // The seek bar and buttons, which subtitles keep clear of while they show.
  const bottom = useRef<HTMLDivElement>(null);
  const buttons = { tracks: tracksButton, settings: settingsButton, cast: castButton };
  const panelButton = (name: PanelName) => buttons[name].current;
  const closePanel = (focus = true) => {
    if (!panel) return;
    if (focus) giveBack([panelButton(panel.name)], { preventScroll: true });
    setPanel(null);
  };
  const closeAll = () => {
    setPanel(null);
    setDetails(false);
    setHelp(false);
    setQueueOpen(false);
  };
  const togglePanel = (name: PanelName) => {
    if (panel?.name === name) return closePanel();
    setDetails(false);
    setQueueOpen(false);
    setPanel({ name, view: "main" });
  };
  // One panel at a time: the queue, the menus and How it plays close each other.
  const openQueue = (from?: HTMLElement | null) => {
    closeAll();
    queueFrom.current = from ?? queueButton.current;
    setQueueOpen(true);
  };
  const closeQueue = (focus = true) => {
    if (focus) giveBack([queueFrom.current, queueButton.current], { preventScroll: true });
    setQueueOpen(false);
  };
  // How it plays opens from Settings or from the badge, and gives focus
  // back to the one it opened from.
  const modeButton = useRef<HTMLButtonElement>(null);
  const detailsFrom = useRef(settingsButton);
  const closeDetails = () => {
    giveBack([detailsFrom.current.current, settingsButton.current], { preventScroll: true });
    setDetails(false);
  };

  // ---- The work's timeline: its intro, credits and chapters, and the seek bar's pictures once made ----
  const mine = useRemote().own?.queue;
  const session = receiver?.plan.attached
    ? receiver.plan.session
    : receiver
      ? !staged && mine?.session === receiver.plan.session
        ? mine.session
        : null
      : (decision?.session ?? null);
  holds.current = decision?.session ?? null;
  const shared = (action: Parameters<Receiver["control"]>[0]) => {
    void receiver?.control(action).catch((error: Error) => setNotice(asSaid(error.message)));
  };
  const small = useRef(mini);
  small.current = mini;
  const stop = () => {
    if (!receiver) return props.onClose();
    if (!receiver.active) return discardReceiver(receiver);
    void receiver.control({ action: "stop" }).catch((error: Error) => {
      if (gone.current) return;
      if (noAnswer(error) || (error instanceof Failure && (error.status === 404 || error.status === 410))) {
        // The old group can disappear while its replacement prepares.
        // Release only this ticket, including an unanswered play request.
        if (noAnswer(error)) receiver.abandon();
        discardReceiver(receiver);
        return;
      }
      if (small.current) announce(error.message);
      setNotice(asSaid(error.message));
    });
  };
  const length = decision?.duration_ms ?? info.data?.duration_ms ?? media.length ?? 0;
  const markers = useMarkers(decision, length);
  const live = !!decision && !ended && !error;

  // ---- The queue (specs/playback.md#the-queue): the session's, on the server ----
  // A list shuffled, or in another order than its own: the rest of it in Up
  // next, once, in its order. While another stream is made ready the queue
  // is that one's already, so it waits for it to take over; sent just before
  // one was asked for, it can find the queue gone on, and follows it there.
  const starts = list ?? opened;
  const [wentOn, setWentOn] = useState(0);
  useEffect(() => {
    if (!session || !live || busy || !starts?.then || followed.current === starts) return;
    followed.current = starts;
    queueChange.follow(session, starts.then).then(
      () => void client.invalidateQueries({ queryKey: queueKey(session) }),
      (failed: Error) => {
        const moved = changing.current || holds.current !== session;
        // A session without its queue any more: an administrator is told they can't add to it.
        if (moved && failed instanceof Failure && [403, 404].includes(failed.status)) {
          // Unless another list has started since.
          if (followed.current !== starts) return;
          followed.current = null;
          setWentOn((n) => n + 1);
        } else setNotice(asSaid(failed.message));
      },
    );
  }, [session, live, busy, starts, wentOn]);
  // A title's More adds to this session's queue while it plays.
  useEffect(() => {
    if (!session) return;
    noteSession(live ? session : null);
    return () => forgetSession(session);
  }, [session, live]);
  const queue = useQuery({ ...queueQuery(session ?? ""), enabled: !!session, retry: false });
  // A change from anywhere (another device, a title's More, a remote) moves its version.
  useEffect(() => {
    if (session && mine?.session === session && queue.data && mine.version !== queue.data.version) void queue.refetch();
  }, [session, mine?.session, mine?.version]);
  const { nextUp, heardNext } = useNextUp(queue, markers, length);
  // Someone pressed a key or tapped since the last report: autoplay counts its titles in a row afresh.
  const touched = useRef(false);
  const autoplay = useAutoplay();
  const showing = queue.data?.now?.kind === "episode" ? (queue.data.now.show ?? null) : null;
  const coming = nextUp ? { entry: nextUp.entry, fromSource: nextUp.from_source } : upcoming(queue.data);
  const away = useAway();
  /** Whether a download of a title is kept here: no, where the browser's storage doesn't say in time. */
  const isKept = async (title: string) => {
    const kept = me && (await within(keptBy(me), answerWithin));
    return !!kept && !!keptFor(kept, title);
  };
  // The entry autoplay is asking Bosh about before it plays: any other play, or leaving, drops the ask.
  const asking = useRef<Entry | null>(null);
  useEffect(() => () => void (asking.current = null), []);
  // Small in a corner, it doesn't take the page over for a download.
  useEffect(() => {
    const entry = asking.current;
    if (!mini || !entry) return;
    asking.current = null;
    streamEntry(entry, true);
  }, [mini]);
  /** Plays a queue's entry in place of this one: the queue carries on; Back goes where this was opened from. */
  const playEntry = (entry: Entry, autoplayed = false) => {
    if (receiver) return;
    if (autoplayed && asking.current?.id === entry.id) return;
    asking.current = null;
    if (!autoplayed || !decision || mini) return streamEntry(entry, autoplayed);
    // Autoplay plays a download of the next kept here away from home, or when Bosh can't be reached (downloads/playHere.ts).
    asking.current = entry;
    const downloadPlays = async () => {
      if (!(await isKept(entry.work))) return false;
      // Asked only where it could stream, and afresh: what the pages last found is from before the player opened.
      return away || navigator.onLine === false || !(await reachable());
    };
    void downloadPlays().then((plays) => {
      if (asking.current !== entry) return;
      asking.current = null;
      if (!plays) return streamEntry(entry, true);
      // Where its stream would start, as the server said when it was named.
      const told = nextSaid.current.get(entry.work);
      void navigate(downloadedPath(entry.work), { replace: true, state: comesAfter(info.data, entry, told) });
      closePlayer();
    });
  };
  const streamEntry = (entry: Entry, autoplayed: boolean) => {
    if (!decision) return;
    if (!autoplayed) touched.current = true;
    const next: Opened = {
      title: entryLabel(entry),
      resume: true,
      replaces: decision.session,
      entry: entry.id,
      ...(autoplayed ? { autoplayed: true } : {}),
    };
    const whole = () => void navigate(`/play/${entry.work}`, { replace: true, state: next });
    if (autoplayed || dialogUnsaved()) playUnpressed(entry.work, next, whole);
    else whole();
  };
  const upCount = queue.data?.next.length ?? (mine?.session === session ? mine.count : 0);
  // This browser, as the server names a device that added to a queue (the name given it, else
  // its browser and system): its own additions aren't labeled.
  const thisDevice = useQuery({ ...thisDeviceQuery(), refetchInterval: false, staleTime: 60_000 });
  const ownDevice = givenName(thisDevice.data) ?? wordedName(browserCodes());
  const goNext = () =>
    receiver ? shared({ action: "next" }) : coming ? playEntry(coming.entry) : say(t("queue:upNextCard.nothingNext"));
  // Where a kept one got to is asked as it's named, near the end, so that it needn't wait for Bosh at its turn.
  const nextWork = nextUp?.entry.work;
  const nextSaid = useRef(new Map<string, WorkDetail>());
  useEffect(() => {
    if (!nextWork) return;
    void isKept(nextWork).then((kept) => {
      if (!kept) return;
      const ask = client.fetchQuery({ ...workQuery(nextWork), staleTime: 0 });
      void ask.then((work) => nextSaid.current.set(nextWork, work)).catch(() => undefined);
    });
  }, [nextWork]);
  // Counted once the video says where it is: from the 0 before, the count would be over at once.
  const upNext = useUpNext(nextUp, media.time, live && media.known, autoplay.on, (entry) => playEntry(entry, true));
  // Played to its end while counting: what's next plays now.
  const wasCounting = useRef(false);
  if (live) wasCounting.current = upNext.counting;
  useEffect(() => {
    if (ended?.why === "end" && nextUp && wasCounting.current) playEntry(nextUp.entry, true);
  }, [ended]);

  // ---- Moving to a device, chosen here or in the cast menu ----
  const [idle, setIdle] = useState(false);
  const cast = useMoving({
    work,
    title,
    mini,
    panel: panel?.name === "cast",
    shown: !receiver && live && !mini && !idle,
    handle,
    // A stream being made ready has the queue already, and the tracks just picked.
    what: () =>
      !receiver && live
        ? {
            session: (next ?? decision).session,
            at: Math.round(position.current()),
            copy: decision.copy,
            audio: (busy ? ask?.audio : undefined) ?? audioPlaying,
            subtitles: busy && ask?.subtitles !== undefined ? ask.subtitles : (decision.subtitles?.track ?? null),
          }
        : null,
    onStart: closeAll,
    onMoved: props.onMoved,
    onAgain: again,
    onNotReady: notReady,
    onProblem: setNotice,
    say,
    onExpand: () => props.onExpand(title ?? undefined),
  });

  // ---- What's shown over the picture ----
  const firstStream = handoff === null && !replaced;
  const muted = () => {
    setVolumeNow((v) => ({ ...v, muted: true }));
    setNotice(sentence((t) => t(firstStream ? "player:ui.soundOffToStart" : "player:ui.soundTurnedOff")));
  };
  useEffect(() => {
    if (decision?.seekable && handle && !staged)
      return playingHere(handle, decision.session, decision.copy, () => changing.current, muted);
  }, [decision, handle, staged]);
  let card = null;
  if (prompt) {
    card = (
      <ResumeCard
        title={title}
        at={prompt.at}
        length={prompt.length}
        onResume={() => {
          setPrompt(null);
          setAsk({ ...firstAsk(opened), start_ms: prompt.at });
        }}
        onStartOver={() => {
          setPrompt(null);
          setAsk({ ...firstAsk(opened), start_ms: 0 });
        }}
      />
    );
  } else if (ended && ended.why !== "end") {
    card = (
      <EndedCard
        why={ended.why}
        stop={ended.stop}
        title={title}
        at={ended.at}
        onAgain={() => {
          failures.current = 0;
          again(ended.at, undefined, endedOn.current);
        }}
        onBack={stop}
      />
    );
  } else if (ended) {
    const after = coming?.entry;
    card = (
      <EndedCard
        why="end"
        title={title}
        at={ended.at}
        next={after ? { label: entryName(after, showing), onPlay: () => playEntry(after) } : undefined}
        onAgain={() => {
          failures.current = 0;
          again(0, undefined, endedOn.current);
        }}
        onBack={stop}
      />
    );
  } else if (error && problemOf(error).kind === "nothing-here" && info.isFetching && !info.isFetchedAfterMount) {
    // Nothing there to play, while the work is read again: whether it's
    // gone or only the copy asked for is known once that's answered, so
    // neither the server's words nor Nothing here shows before (#192).
    card = <StartingCard title={title} waiting="answer" onBack={stop} />;
  } else if (error) {
    card = (
      <ErrorCard
        problem={visible(
          problemOf(error),
          !!info.data && !(info.error instanceof Failure && info.error.status === 404),
          error,
        )}
        title={title}
        admin={admin}
        owner={me?.server?.owner}
        onRetry={() => {
          failures.current = 0;
          if (error instanceof NotLoaded) again(error.at, undefined, error.copy);
          else if (ask) setAsk({ ...ask });
          else {
            // Not asked to play yet: its place is found out again first.
            askedAt.current = Date.now();
            setError(null);
            if (!info.isPaused) void info.refetch();
          }
        }}
        onBack={stop}
      />
    );
  } else if (!decision) {
    card = (
      <StartingCard
        title={title}
        waiting="answer"
        onBack={stop}
        notice={receiver && notice ? worded(notice) : undefined}
      />
    );
  } else card = cast.card;
  // A stream's first picture not come while playing is asked for: it's
  // said, and only pausing does anything meanwhile. A file played as it is
  // shows the browser's own wait.
  const starting = !card && !!decision && decision.method !== "direct" && firstStream && !media.loaded && !media.paused;
  if (starting)
    card = (
      <StartingCard
        title={title}
        notice={receiver && notice ? worded(notice) : undefined}
        waiting={playsAs(decision) === "transcode" ? "conversion" : "stream"}
        onPause={() => toggle()}
        onBack={stop}
      />
    );
  const blocked = card !== null || !decision;
  /** Neither playing nor starting: Play and Pause have nothing to act on. */
  const nothingPlays = !handle || (blocked && !starting);

  // ---- The controls hide while it plays ----
  const mayHide = !mini && !panel && !details && !help && !queueOpen && !blocked;
  const { hovering, dragging, poke } = useHiding(mayHide, media.paused, setIdle);

  // ---- Doing what's asked ----
  const toggle = () => {
    if (receiver) return shared({ action: receiver.paused() ? "resume" : "pause" });
    if (cast.play()) return;
    if (nothingPlays) return;
    const { video } = handle;
    localPause(video, !video.paused);
    if (video.paused) void video.play()?.catch(() => undefined);
    else video.pause();
  };
  // A list started with what plays here plays it on, paused or not.
  useEffect(() => {
    if (!list) return;
    touched.current = true;
    if (!blocked) void handle?.video.play()?.catch(() => undefined);
  }, [list]);
  const seekTo = (ms: number, announce = false) => {
    if (!handle || !decision?.seekable || blocked) return;
    const to = Math.max(0, length > 0 ? Math.min(ms, length - 1000) : ms);
    if (receiver) shared({ action: "seek", position_ms: Math.round(to) });
    else {
      localSeek(decision.session);
      handle.seek(to);
      media.refresh();
    }
    if (announce) say(clock(to));
  };
  const seekFrom = () => {
    const at = handle?.position() ?? media.time;
    return receiver ? receiver.seekFrom(at) : at;
  };
  const seekBy = (ms: number) => handle && seekTo(seekFrom() + ms, true);
  const changeVolume = (by: number) => {
    const level = Math.max(0, Math.min(100, volume.level + by));
    setVolume({ level, muted: false });
    say(level ? t("player:ui.volumeAt", { level }) : t("player:ui.muted"));
  };
  const toggleMute = () => {
    const muted = !(volume.muted || volume.level === 0);
    setVolume({ level: !muted && volume.level === 0 ? 50 : volume.level, muted });
    say(muted ? t("player:ui.muted") : t("player:ui.soundOn"));
  };
  const changeRate = (to: number) => {
    if (receiver) return;
    setRate(to);
    say(t("player:ui.speedSaid", { speed: speedLabel(to) }));
  };
  const stepRate = (by: number) => {
    const at = SPEEDS.indexOf(rate as (typeof SPEEDS)[number]);
    changeRate(SPEEDS[Math.max(0, Math.min(SPEEDS.length - 1, (at < 0 ? 2 : at) + by))]!);
  };
  const fullScreen = useFullScreen();
  const toggleFullScreen = () => {
    if (document.fullscreenElement) void document.exitFullscreen?.()?.catch(() => undefined);
    else if (root.current?.requestFullscreen) void root.current.requestFullscreen().catch(() => undefined);
    // Safari on iPhone: the video alone goes full screen.
    else
      (
        handle?.video as (HTMLVideoElement & { webkitEnterFullscreen?: () => void }) | undefined
      )?.webkitEnterFullscreen?.();
  };
  const { pip, pipHeight, pipSize, pipOffered, togglePip } = usePip(handle, style);
  const toggleSubtitles = () => {
    if (!decision) return;
    if (decision.subtitles) {
      const was = decision.subtitles.track;
      if (!changeSubtitles(null)) return;
      lastSubtitles.current = was;
      say(t("player:ui.subtitlesOff"));
      return;
    }
    const textTracks = decision.subtitle_tracks ?? [];
    const track =
      textTracks.find((t) => t.id === lastSubtitles.current) ??
      textTracks.find((t) => !t.picture && !t.forced) ??
      textTracks[0];
    if (!track) {
      say(t("player:ui.noSubtitles"));
      return;
    }
    if (changeSubtitles(track.id)) say(t("player:ui.subtitlesSaid", { track: subtitleLabel(track) }));
  };
  const run = (command: Command) => {
    // A tenth of the way, where the length is known.
    if (typeof command === "object") return length > 0 ? seekTo((length * command.jump) / 10, true) : undefined;
    const commands: Record<Exclude<Command, object>, () => void> = {
      toggle,
      back10: () => seekBy(-10_000),
      forward10: () => seekBy(10_000),
      back5: () => seekBy(-5_000),
      forward5: () => seekBy(5_000),
      louder: () => changeVolume(5),
      quieter: () => changeVolume(-5),
      fullScreen: toggleFullScreen,
      mute: toggleMute,
      subtitles: toggleSubtitles,
      next: goNext,
      previous: () => (receiver ? shared({ action: "seek", position_ms: 0 }) : say(t("player:ui.nothingBefore"))),
      slower: () => stepRate(-1),
      faster: () => stepRate(1),
      help: () => {
        // Focus in a panel goes to what opened it first, for the keys to give it back to.
        const from = panel ? panelButton(panel.name) : queueOpen ? queueFrom.current : null;
        if (document.activeElement?.closest(".p-panel, .p-queue")) from?.focus({ preventScroll: true });
        setPanel(null);
        setQueueOpen(false);
        setHelp(true);
      },
      queue: () => (!receiver || session) && (queueOpen ? closeQueue() : openQueue()),
      skipIntro: () => skipIntro(),
    };
    commands[command]();
  };

  // ---- Keys, while the player covers the window ----
  const onKey = useRef<(event: KeyboardEvent) => void>(() => {});
  onKey.current = (event) => {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || modalOpen()) return;
    const target = event.target instanceof Element ? event.target : null;
    if (event.key === "Escape") {
      if (help) setHelp(false);
      else if (panel && panel.view !== "main") setPanel({ ...panel, view: "main" });
      else if (panel) closePanel();
      else if (queueOpen) closeQueue();
      else if (details) closeDetails();
      else if (document.fullscreenElement) return;
      else props.onLeave();
      event.preventDefault();
      return;
    }
    if (help) {
      if (event.key === "?") {
        setHelp(false);
        event.preventDefault();
      }
      return;
    }
    poke();
    // Any key but Q, which only shows the queue, counts against Still watching?
    if (event.key !== "q" && event.key !== "Q" && event.key !== "Shift") touched.current = true;
    const command = commandFor(event.key, {
      inField: !!target?.matches("input, select, textarea"),
      onButton: !!target?.matches("button, a"),
      inPanel: !!panel || queueOpen,
    });
    if (command === null) return;
    if (
      blocked &&
      command !== "fullScreen" &&
      command !== "help" &&
      command !== "queue" &&
      !(starting && command === "toggle")
    )
      return;
    if (command === "queue" && !decision) return;
    // Outside an intro (or where it can't be skipped), S is left alone.
    if (command === "skipIntro" && !canSkip) return;
    event.preventDefault();
    run(command);
  };
  useEffect(() => {
    if (mini) return;
    const listener = (event: KeyboardEvent) => onKey.current(event);
    document.addEventListener("keydown", listener);
    return () => document.removeEventListener("keydown", listener);
  }, [mini]);

  // ---- The system's media controls (the Media Session API) ----
  const gone = useRef(false);
  useEffect(() => {
    gone.current = false;
    return () => void (gone.current = true);
  }, []);
  const sessionActions: SessionActions = {
    seekbackward: () => seekBy(-10_000),
    seekforward: () => seekBy(10_000),
    ...(receiver
      ? {
          play: () => shared({ action: "resume" }),
          pause: () => shared({ action: "pause" }),
          nexttrack: goNext,
          previoustrack: () => run("previous"),
          stop,
        }
      : {
          play: () => !blocked && void handle?.video.play()?.catch(() => undefined),
          pause: () => (!blocked || starting) && (cast.pause(), handle?.video.pause()),
          // Autoplay may have started it meanwhile, in a player of its own: that's opened instead.
          nexttrack: () =>
            !blocked &&
            coming &&
            skipThen(() => {
              const other = gone.current ? openAddress("film") : null;
              if (other) void navigate(other);
              else playEntry(coming.entry);
            }),
        }),
  };
  const artwork = info.data?.backdrop?.address ?? info.data?.poster?.address ?? null;
  useMediaSession({ title, artwork, handle, actions: sessionActions, seekTo, staged });

  // ---- Leaving, and the small player ----
  // Only what plays, or is starting, carries on small: anything else closes.
  const keepable = !prompt && !error && !ended;
  useEffect(() => {
    if (!mini || staged) return;
    closeAll();
    setIdle(false);
    // The bars went from under the pointer: nothing says it left them.
    hovering.current = false;
    dragging.current = false;
    if (document.fullscreenElement) void document.exitFullscreen?.()?.catch(() => undefined);
    if (!keepable) props.onClose();
  }, [mini, keepable]);
  // Over the window again, the focus goes to Play, unless a card holds it. How it plays, still open, has it back.
  useEffect(() => {
    if (mini || card || !decision) return;
    const open = details ? document.querySelector<HTMLElement>("#p-details button") : null;
    (open ?? playButton.current)?.focus({ preventScroll: true });
  }, [mini, card === null, decision === null]);

  const copy = info.data?.copies.find((c) => c.id === decision?.copy);
  // The menus and the remote need the same labels through every media event.
  // The formatters use the current language, so a change of words counts too.
  const audioTracks = useMemo(
    () => (copy?.audio_tracks ?? []).map((track) => ({ id: track.id, label: audioLabel(track) })),
    [copy?.audio_tracks, t],
  );
  const audioPlaying = decision?.audio ?? copy?.audio ?? null;
  const audioTrack = copy?.audio_tracks.find((t) => t.id === audioPlaying);
  const subtitleTracks = useMemo(
    () => (decision?.subtitle_tracks ?? []).map((track) => ({ id: track.id, label: subtitleLabel(track) })),
    [decision?.subtitle_tracks, t],
  );
  // How it plays now: of several parts, the one playing says what it is and, joined, what it sends.
  const playsAt = media.known ? media.time : (decision?.start_ms ?? 0);
  const plays = decision && { ...decision, output: outputAt(decision, playsAt) };
  const source = decision && sourceAt(decision, playsAt);
  const playing = [decision, next].filter((d): d is Decision => d !== null);
  const paused = receiver ? groupPaused : media.paused;
  const playLabel = paused ? t("player:ui.play") : t("player:ui.pause");
  const share = length > 0 ? Math.min(100, (media.time / length) * 100) : 0;
  const quiet = volume.muted || volume.level === 0;
  const frames = handle?.video.getVideoPlaybackQuality?.();
  const intro = live ? inIntro(markers, media.time) : null;
  // Skip intro shows by itself for its first 8 seconds, then only with the
  // controls, or while the mouse is over it or it has the focus
  // (specs/web.md#the-player). Keyed by the work, not the session: a new
  // stream of it (another quality or track, or one asked again after a
  // failure) is the same intro: while one is awaited, or hasn't said where
  // it is, the count is kept. Ended, it's over.
  const skipAlone = useSkipAlone(
    intro ? `${work}:${intro.start_ms}` : null,
    !blocked && !mini && !pip,
    ended !== null || (live && handle !== null),
  );
  const [skipFocused, setSkipFocused] = useState(false);
  const showSkip = intro !== null && (skipAlone || !idle || skipFocused);
  // A stream that can't seek can't skip it.
  const canSkip = intro !== null && !!decision?.seekable && !blocked;
  /** Skip intro, by its pill or S: to the intro's end, and said; pressed, the pill gives the focus to Play as it goes. */
  const skipIntro = (fromPill = false) => {
    if (!intro || !canSkip) return;
    seekTo(intro.end_ms);
    say(t("player:ui.introSkipped"));
    if (fromPill) playButton.current?.focus();
  };
  // On a TV the remote's arrows seek, so Skip intro (while it shows by
  // itself) and Up next take the focus as they come (OK presses them), from
  // Play or from nowhere, and give it back to Play as they go; Skip intro
  // is then reached with the controls.
  const offered = mini || card ? null : intro && skipAlone ? "intro" : upNext.card ? "upnext" : null;
  useEffect(() => {
    if (staged || !onTv()) return;
    const active = document.activeElement;
    const idle = active === null || active === document.body || active === playButton.current;
    if (offered && idle) {
      document
        .querySelector<HTMLElement>(offered === "intro" ? ".p-skip-intro" : ".p-upnext .p-action")
        ?.focus({ preventScroll: true });
    } else if (
      !offered &&
      !mini &&
      (active === null || active === document.body || active?.classList.contains("p-skip-intro"))
    ) {
      playButton.current?.focus({ preventScroll: true });
    }
  }, [offered]);

  // ---- A remote's commands, and what it's told (specs/api.md#remote-control) ----
  const told = useRef<(command: PlayerCommand) => boolean>(() => false);
  told.current = (command) => {
    // A remote's command counts as a touch, for Still watching?
    touched.current = true;
    switch (command.type) {
      case "pause":
        if (nothingPlays) return false;
        sessionActions.pause?.();
        return true;
      case "resume":
        if (!handle || blocked) return false;
        sessionActions.play?.();
        return true;
      case "seek":
        if (!handle || !decision?.seekable || blocked) return false;
        seekTo(command.position_ms, true);
        return true;
      case "volume": {
        const level = typeof command.level === "number" ? Math.max(0, Math.min(100, command.level)) : volume.level;
        setVolume({ level, muted: command.muted ?? (typeof command.level === "number" ? false : volume.muted) });
        return true;
      }
      case "tracks": {
        const audio = typeof command.audio === "number" ? { audio: command.audio } : {};
        const subtitles = command.subtitles !== undefined ? { subtitles: command.subtitles ?? null } : {};
        if (!("audio" in audio) && !("subtitles" in subtitles)) return false;
        // Both at once, in one new stream.
        const was = decision?.subtitles?.track ?? null;
        if (!change({ ...audio, ...subtitles })) return false;
        if ("subtitles" in subtitles && subtitles.subtitles === null && was !== null) lastSubtitles.current = was;
        return true;
      }
      case "stop":
        stop();
        return true;
      // The web player doesn't say it takes these.
      case "next":
      case "previous":
        return false;
    }
  };
  useEffect(() => (staged ? undefined : obey((command) => told.current(command))), [staged]);
  // Ended, failed or asking where to start, nothing plays; the stream
  // that played to its end stays behind its card.
  const remoteState: TargetState =
    ended || error || prompt
      ? { playing: "idle", volume: { level: volume.level, muted: volume.muted } }
      : decision
        ? {
            playing: paused ? "paused" : media.paused || media.waiting ? "buffering" : "playing",
            work,
            title: title ?? null,
            position_ms: Math.round(media.time),
            duration_ms: length > 0 ? Math.round(length) : null,
            volume: { level: volume.level, muted: volume.muted },
            audio: audioPlaying,
            subtitles: decision.subtitles?.track ?? null,
            audio_tracks: audioTracks,
            subtitle_tracks: subtitleTracks,
          }
        : { playing: "starting", work, title: title ?? null, volume: { level: volume.level, muted: volume.muted } };
  useEffect(() => {
    if (!staged) reportState(remoteState);
  });
  // Closed: nothing plays here.
  useEffect(() => (staged ? undefined : () => reportState({ playing: "idle" })), [staged]);

  return (
    <section
      ref={root}
      hidden={staged}
      className={[
        "player",
        mini && "mini",
        paused && "is-paused",
        blocked && "is-blocked",
        idle && !mini && "p-idle",
        pipSize !== null && "p-in-pip",
      ]
        .filter(Boolean)
        .join(" ")}
      style={pipSize === null ? undefined : ({ "--p-cue-size": `${pipSize}px` } as CSSProperties)}
      role={mini ? undefined : "main"}
      aria-labelledby="p-title"
      data-sub-size={style.size}
      data-sub-color={style.color}
      data-sub-back={style.back}
      onPointerMove={() => !mini && poke()}
      onPointerDown={() => (touched.current = true)}
    >
      <div
        className="p-frame"
        onClick={() => {
          if (mini) props.onExpand(title ?? undefined);
          else if (panel || details || queueOpen) {
            closePanel(false);
            setDetails(false);
            setQueueOpen(false);
          } else if (coarse()) {
            if (idle) poke();
            else setIdle(true);
          } else toggle();
        }}
      >
        {playing.map((d) => {
          const active = d === decision;
          return (
            <Playing
              key={d.session}
              receiver={receiver}
              decision={d}
              active={active}
              handoff={active ? handoff : null}
              position={position}
              prefs={prefs}
              offset={offset}
              controls={bottom}
              pip={pipHeight}
              lifted={!idle && !mini && !blocked}
              poster={artwork}
              onActive={setHandle}
              onStopped={(kept) => {
                if (kept) void refreshWatchState(client, work);
                // Not of a stream another took over from.
                if (holds.current === d.session || failures.current > RETRIES) void playEnded(me);
              }}
              onPart={(index) => setPart(index !== null && d.parts.length > 1 ? { index, of: d.parts.length } : null)}
              onEnded={(at, why, stop) => {
                if (receiver) {
                  if (active && !superseded(d.session)) {
                    announce(stop?.message || t("player:cards.endedOnServer"));
                    receiver.fail(d.session);
                  }
                  return;
                }
                if (why === "gone" && cast.ended(d.session, at, !!stop)) return;
                if (why === "gone") void playEnded(me);
                endedOn.current = d.copy;
                setEnded({ at, why, stop });
              }}
              onRecovered={(played) => {
                failures.current = 0;
                // It plays without them, there: guessed right.
                if (active && played && position.current() >= refused.current.guessedFrom) refused.current.guessed = [];
              }}
              onFailed={(at, why) => {
                if (active && superseded(d.session)) return;
                if (!cast.failing(active, at)) {
                  if (active) failed(at, d, why);
                  else notReady();
                }
              }}
              onChange={stepped}
              onNext={(said, at) => !receiver && active && (cast.heard(), heardNext(said, at))}
              touched={touched}
              onReady={ready}
              waitsForPress={active && d.session === autoplayed}
              onMuted={muted}
            />
          );
        })}
        {!decision &&
          (artwork ? (
            <img alt="" src={artwork} />
          ) : (
            <span className="p-noframe" aria-hidden="true">
              <PIcon name="movie" />
              <span>{title}</span>
            </span>
          ))}
        {pip && (
          <p className="p-pip-note">
            <PIcon name="pip" />
            {t("player:ui.inPip")}
          </p>
        )}
      </div>
      {!mini && (
        <>
          <div className="p-scrim" aria-hidden="true" />
          {(media.waiting || cast.waiting) && !card && (
            <div className="p-spinner" aria-hidden="true">
              <svg viewBox="0 0 48 48">
                <circle cx="24" cy="24" r="20" />
              </svg>
            </div>
          )}
          <div
            className="p-top"
            onPointerEnter={() => (hovering.current = true)}
            onPointerLeave={() => (hovering.current = false)}
          >
            <button
              type="button"
              className="p-button"
              aria-label={t("player:ui.leaveKeeps")}
              title={t("player:ui.leave")}
              onClick={props.onLeave}
            >
              <PIcon name="minimize" />
            </button>
            <div className="p-titles">
              <h1 id="p-title">
                <NamesLine
                  text={place?.title ?? title ?? t("player:ui.playing")}
                  names={place ? [place.title] : namesInTitle(title)}
                />
              </h1>
              {episodeLine && (
                <p className="p-episode">
                  <NamesLine text={episodeLine} names={[info.data?.title]} />
                </p>
              )}
              {part && <p>{t("player:ui.part", { n: part.index + 1, of: part.of })}</p>}
            </div>
            {live &&
              !receiver &&
              !cast.card &&
              (cast.devices.length > 0 ||
                cast.groups.length > 0 ||
                cast.joinable.length > 0 ||
                panel?.name === "cast") && (
                <CastButton ref={castButton} open={panel?.name === "cast"} onClick={() => togglePanel("cast")} />
              )}
            <button
              type="button"
              className="p-button p-help-button"
              aria-label={t("player:help.title")}
              title={t("player:ui.withKey", { what: t("player:help.title"), key: "?" })}
              onClick={() => run("help")}
            >
              <PIcon name="keyboard" />
            </button>
            <button
              type="button"
              className="p-button"
              aria-label={t("player:ui.stopClose")}
              title={t("player:ui.stopCloseShort")}
              onClick={stop}
            >
              <PIcon name="close" />
            </button>
          </div>
          <div className="p-center">
            <button
              type="button"
              className="p-button p-skip-step"
              aria-label={t("player:ui.back10")}
              title={t("player:ui.withKey", { what: t("player:ui.back10"), key: "J" })}
              onClick={() => seekBy(-10_000)}
            >
              <PIcon name="back10" />
            </button>
            <button type="button" className="p-button p-big" aria-label={playLabel} tabIndex={-1} onClick={toggle}>
              <PIcon name={paused ? "play" : "pause"} />
            </button>
            <button
              type="button"
              className="p-button p-skip-step"
              aria-label={t("player:ui.forward10")}
              title={t("player:ui.withKey", { what: t("player:ui.forward10"), key: "L" })}
              onClick={() => seekBy(10_000)}
            >
              <PIcon name="fwd10" />
            </button>
          </div>
          <div className="p-cornered">
            <div className="p-notice" role="status" hidden={!notice}>
              {notice && worded(notice)}
            </div>
            {/* In the intro it stays in the page, faded out as the bars are while it doesn't show. */}
            {intro && (
              <SkipIntro
                shown={showSkip}
                onSkip={() => skipIntro(true)}
                onHover={(over) => (hovering.current = over)}
                onFocused={setSkipFocused}
              />
            )}
            {kept !== null && (
              <div className="p-notice p-kept" role="status">
                <p>
                  <QIcon name="queue" className="p-icon" />
                  <span>{t("queue:kept", { count: kept })}</span>
                </p>
                <span className="p-kept-actions">
                  <button
                    type="button"
                    className="p-link"
                    onClick={(event) => {
                      setKept(null);
                      openQueue(event.currentTarget.closest(".player")?.querySelector<HTMLElement>(".p-qbtn") ?? null);
                    }}
                  >
                    {t("queue:showIt")}
                  </button>
                  <button
                    type="button"
                    className="p-link"
                    onClick={() => {
                      const count = kept;
                      setKept(null);
                      playButton.current?.focus();
                      if (!session) return;
                      queueChange.clear(session).then(
                        (answer) => {
                          client.setQueryData(queueQuery(answer.session).queryKey, answer);
                          setNotice(sentence((t) => t("queue:keptCleared", { count })));
                        },
                        (failed: Error) => setNotice(asSaid(failed.message)),
                      );
                    }}
                  >
                    {t("queue:clearIt")}
                  </button>
                </span>
              </div>
            )}
            {upNext.pill && nextUp && (
              <button type="button" className="p-pill" onClick={() => playEntry(nextUp.entry)}>
                <PIcon name="next" />
                <span>
                  <NamesLine
                    text={t("queue:next", { title: entryName(nextUp.entry, showing) })}
                    names={entryNames(nextUp.entry)}
                    wraps
                  />
                </span>
              </button>
            )}
            {upNext.card && nextUp && (
              <UpNext
                title={entryName(nextUp.entry, showing)}
                names={entryNames(nextUp.entry)}
                picture={entryPictures(nextUp.entry)[0]}
                from={
                  nextUp.from_source && queue.data?.source
                    ? t("queue:upNextCard.inSource", { name: queue.data.source.title })
                    : t("queue:upNextCard.inQueue")
                }
                left={upNext.left}
                seconds={upNext.seconds}
                paused={paused}
                counting={upNext.counting}
                asking={upNext.asking}
                onPlay={() => playEntry(nextUp.entry)}
                onStay={() => {
                  touched.current = true;
                  asking.current = null;
                  upNext.stay();
                  if (upNext.counting) say(t("queue:upNextCard.staying"));
                  setTimeout(() => document.querySelector<HTMLElement>(".p-cornered .p-pill")?.focus(), 0);
                }}
                onQueue={() => openQueue(queueButton.current)}
              />
            )}
          </div>
          <div
            ref={bottom}
            className="p-bottom"
            onPointerEnter={() => (hovering.current = true)}
            onPointerLeave={() => (hovering.current = false)}
          >
            <SeekBar
              time={media.time}
              length={length}
              loadedTo={media.loadedTo}
              markers={markers}
              seekable={!!decision?.seekable && !blocked}
              onSeek={(ms) => seekTo(ms)}
              seekFrom={receiver ? seekFrom : undefined}
              onDragging={(on) => {
                dragging.current = on;
                if (!on) poke();
              }}
            />
            <div className="p-controls">
              <div className="p-group">
                <button
                  ref={playButton}
                  type="button"
                  className="p-button p-play"
                  aria-label={playLabel}
                  title={t("player:ui.withKey", { what: playLabel, key: "K" })}
                  onClick={toggle}
                >
                  <PIcon name={paused ? "play" : "pause"} />
                </button>
                <button
                  type="button"
                  className="p-button p-step"
                  aria-label={t("player:ui.back10")}
                  title={t("player:ui.withKey", { what: t("player:ui.back10"), key: "J" })}
                  onClick={() => seekBy(-10_000)}
                >
                  <PIcon name="back10" />
                </button>
                <button
                  type="button"
                  className="p-button p-step"
                  aria-label={t("player:ui.forward10")}
                  title={t("player:ui.withKey", { what: t("player:ui.forward10"), key: "L" })}
                  onClick={() => seekBy(10_000)}
                >
                  <PIcon name="fwd10" />
                </button>
                {(coming || (receiver && !session)) && (
                  <button
                    type="button"
                    className="p-button"
                    aria-label={
                      coming ? t("queue:next", { title: entryName(coming.entry, showing) }) : t("player:ui.next")
                    }
                    title={t("player:ui.withKey", { what: t("player:ui.next"), key: "N" })}
                    onClick={goNext}
                  >
                    <PIcon name="next" />
                  </button>
                )}
                <div className="p-volume" data-quiet={quiet || undefined}>
                  <button
                    type="button"
                    className="p-button"
                    aria-label={quiet ? t("player:ui.unmute") : t("player:ui.mute")}
                    title={t("player:ui.withKey", {
                      what: quiet ? t("player:ui.unmute") : t("player:ui.mute"),
                      key: "M",
                    })}
                    onClick={toggleMute}
                  >
                    <PIcon name={quiet ? "muted" : "volume"} />
                  </button>
                  <input
                    type="range"
                    min={0}
                    max={100}
                    step={5}
                    value={quiet ? 0 : volume.level}
                    aria-label={t("player:ui.volume")}
                    aria-valuetext={quiet ? t("player:ui.muted") : t("player:ui.percent", { level: volume.level })}
                    onChange={(event) => {
                      const level = Number(event.target.value);
                      setVolume({ level, muted: level === 0 });
                    }}
                  />
                </div>
                <p className="p-time-inline">
                  <span>{clock(media.time)}</span> / <span>{clock(length)}</span>
                </p>
              </div>
              <div className="p-group">
                {plays && modeWords(plays) && (
                  <button
                    ref={modeButton}
                    type="button"
                    className="p-mode"
                    aria-label={t("player:mode.label", { mode: modeWords(plays) })}
                    title={t("player:panels.howItPlays")}
                    aria-expanded={details}
                    aria-controls="p-details"
                    onClick={() => {
                      setPanel(null);
                      detailsFrom.current = modeButton;
                      if (details) closeDetails();
                      else setDetails(true);
                    }}
                  >
                    <span>{modeWords(plays)}</span>
                  </button>
                )}
                <BareButton
                  ref={tracksButton}
                  className="p-button"
                  aria-label={t("player:panels.tracks")}
                  title={t("player:panels.tracks")}
                  aria-expanded={panel?.name === "tracks"}
                  aria-controls="p-tracks"
                  disabled={!decision}
                  onClick={() => togglePanel("tracks")}
                >
                  <PIcon name="subtitles" />
                </BareButton>
                <BareButton
                  ref={settingsButton}
                  className="p-button"
                  aria-label={receiver ? t("player:panels.settings") : t("player:ui.settingsLabel")}
                  title={t("player:panels.settings")}
                  aria-expanded={panel?.name === "settings"}
                  aria-controls="p-settings"
                  disabled={!decision}
                  onClick={() => togglePanel("settings")}
                >
                  <PIcon name="gear" />
                </BareButton>
                <BareButton
                  ref={queueButton}
                  className="p-button p-qbtn"
                  aria-label={upCount ? t("queue:buttonCount", { count: upCount }) : t("queue:button")}
                  title={t("player:ui.withKey", { what: t("queue:button"), key: "Q" })}
                  aria-expanded={queueOpen}
                  aria-controls="p-queue"
                  disabled={!decision || (!!receiver && !session)}
                  onClick={() => (queueOpen ? closeQueue() : openQueue())}
                >
                  <QIcon name="queue" className="p-icon" />
                  {upCount > 0 && (
                    <span className="p-qcount" aria-hidden="true">
                      {upCount}
                    </span>
                  )}
                </BareButton>
                {pipOffered && (
                  <button
                    type="button"
                    className="p-button p-pip"
                    aria-label={t("player:ui.pip")}
                    aria-pressed={pip}
                    title={t("player:ui.pip")}
                    onClick={togglePip}
                  >
                    <PIcon name="pip" />
                  </button>
                )}
                <button
                  type="button"
                  className="p-button"
                  aria-label={fullScreen ? t("player:ui.exitFullScreen") : t("player:ui.fullScreen")}
                  title={t("player:ui.withKey", {
                    what: fullScreen ? t("player:ui.exitFullScreen") : t("player:ui.fullScreen"),
                    key: "F",
                  })}
                  onClick={toggleFullScreen}
                >
                  <PIcon name={fullScreen ? "unfull" : "full"} />
                </button>
              </div>
            </div>
          </div>
          {panel?.name === "cast" && (
            <CastPanel
              title={title ? t("player:cast.panelTitle", { title }) : t("player:cast.panelTitleUnnamed")}
              hint={t("player:cast.hint")}
              devices={cast.devices}
              synchronized={cast}
              onChoose={(target) => {
                if (!target) closePanel();
                cast.choose(target);
              }}
              onClose={() => closePanel()}
            />
          )}
          {panel?.name === "tracks" && decision && (
            <TracksPanel
              view={panel.view}
              onView={(view) => setPanel({ name: "tracks", view })}
              onClose={() => closePanel()}
              audio={audioTracks}
              audioPlaying={audioPlaying}
              onAudio={(track) => {
                if (change({ audio: track }))
                  say(
                    t("player:ui.audioSaid", { track: audioTracks.find((each) => each.id === track)?.label ?? track }),
                  );
              }}
              subtitles={subtitleTracks}
              subtitlesShown={decision.subtitles?.track ?? null}
              onSubtitles={(track) => {
                const was = decision.subtitles?.track;
                if (!changeSubtitles(track)) return;
                if (was !== undefined) lastSubtitles.current = was;
                say(
                  track === null
                    ? t("player:ui.subtitlesOff")
                    : t("player:ui.subtitlesSaid", {
                        track: subtitleTracks.find((each) => each.id === track)?.label ?? track,
                      }),
                );
              }}
              changing={busy || next !== null}
              style={style}
              onStyle={setStyle}
              timing={decision.subtitles?.delivery === "beside"}
              offset={offset}
              onOffset={(seconds) => {
                setOffset(seconds);
                if (seconds === 0) say(t("player:ui.timingBack"));
              }}
            />
          )}
          {panel?.name === "settings" && decision && (
            <SettingsPanel
              view={panel.view}
              onView={(view) => setPanel({ name: "settings", view })}
              onClose={() => closePanel()}
              decision={decision}
              copy={copy}
              changing={busy || next !== null}
              onQuality={(quality) => {
                if (!changeTo(quality)) return;
                say(
                  t("player:ui.qualitySaid", {
                    quality:
                      quality === "original"
                        ? t("quality.original")
                        : quality === "auto"
                          ? t("quality.auto")
                          : qualityLabel(quality, decision.quality.offered),
                  }),
                );
              }}
              rate={rate}
              onRate={receiver ? undefined : changeRate}
              chapters={markers.chapters}
              time={media.time}
              onChapter={(chapter) => {
                seekTo(chapter.start_ms + 500);
                say(t("player:ui.chapterSaid", { at: clock(chapter.start_ms), chapter: chapter.name }));
                closePanel();
              }}
              onDetails={() => {
                setPanel(null);
                detailsFrom.current = settingsButton;
                setDetails(true);
              }}
            />
          )}
          {details && plays && (
            <Details
              decision={plays}
              copy={copy}
              picture={source?.video ?? copy}
              audio={
                audioTrack && (!source || source.audio)
                  ? audioLabel({
                      ...audioTrack,
                      language: source?.audio?.language ?? audioTrack.language,
                      channels: source?.audio?.channels ?? audioTrack.channels,
                    })
                  : null
              }
              subtitles={subtitleTracks.find((t) => t.id === decision.subtitles?.track)?.label ?? null}
              lastStep={lastStep && worded(lastStep)}
              loadedAhead={media.loadedTo === null ? null : media.loadedTo - media.time}
              waiting={media.waiting}
              frames={frames ? { total: frames.totalVideoFrames, dropped: frames.droppedVideoFrames } : null}
              onClose={closeDetails}
            />
          )}
          {queueOpen && decision && (
            <QueuePanel
              queue={queue.data}
              problem={queue.error ? queue.error.message : null}
              nowLine={length > 0 ? timeLeft(media.time, length) : null}
              ownDevice={ownDevice}
              onPlay={receiver ? undefined : (entry) => playEntry(entry)}
              onClose={() => closeQueue()}
              say={say}
              onProblem={(message) => setNotice(asSaid(message))}
            />
          )}
          {help && <Help speed={!receiver} onClose={() => setHelp(false)} />}
          {card}
        </>
      )}
      {mini && !staged && (
        <MiniBar
          title={title}
          line={receiver ? notice : cast.line}
          paused={paused}
          waits={!cast.card && nothingPlays}
          share={share}
          onExpand={() => props.onExpand(title ?? undefined)}
          onToggle={toggle}
          onClose={stop}
        />
      )}
      <p className="sr-only" aria-live="polite">
        <span key={said.n}>{said.text}</span>
      </p>
    </section>
  );
}
