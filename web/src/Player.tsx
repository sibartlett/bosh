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
import { useTranslation } from "react-i18next";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useLocation, useNavigate } from "react-router";
import { api, call, Failure, isAdmin, workQuery, type Me, type WorkDetail } from "./api";
import { refreshWatchState } from "./watchState";
import { audioLabel, clock, timeLeft } from "./format";
import { asSaid, i18n, sentence, t, worded, type Sentence } from "./i18n";
import { Measurer } from "./measure";
import { cuesOfPart, joinedAt, outputAt, outputsRead, partAt, playsParts, type Part } from "./parts";
import { Details, SettingsPanel, TracksPanel, type PanelName } from "./player/panels";
import { modeWords, playsAs } from "./player/playbackWords";
import { EndedCard, ErrorCard, ResumeCard, StartingCard } from "./player/cards";
import { Help } from "./player/Help";
import { PIcon } from "./player/icons";
import { commandFor, type Command } from "./player/keys";
import {
  inIntro,
  markersFrom,
  nextFrom,
  SkipIntro,
  UpNext,
  useSkipAlone,
  useUpNext,
  type Markers,
  type Previews,
} from "./player/markers";
import { QueuePanel } from "./player/QueuePanel";
import { CUES_CHANGED, keepCuesClear, redrawCues } from "./player/cueLift";
import { useMedia, type Handle } from "./player/media";
import { loadStyle, pipCueSize, saveStyle, SPEEDS, speedLabel, type SubtitleStyle } from "./player/prefs";
import { useFullScreen, useVolume } from "./player/hooks";
import { askToPlay, problemOf, type Problem } from "./player/problems";
import { SeekBar } from "./player/SeekBar";
import {
  closePlayer,
  forgetSession,
  notePlaying,
  notePosition,
  noteSession,
  openAddress,
  type Opened,
} from "./player/store";
import { playUnpressed } from "./player/unpressed";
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
  entryPictures,
  queueKey,
  queueQuery,
  upcoming,
  type Entry,
  type NextUp,
} from "./queue/data";
import { QIcon } from "./queue/icons";
import { deviceId, deviceProfile, type DeviceProfile } from "./profile";
import { PREVIEWS_EVENT, STOPPED_EVENT, type PreviewsNote, type StoppedNote } from "./shell/events";
import { onTv } from "./shell/tv";
import { qualityLabel, type QualityName } from "./quality";
import type { components } from "./schema";
import { leaveThen } from "./collections/leaving";
import { keptBy } from "./downloads/collector";
import { givenName, thisDeviceQuery } from "./downloads/data";
import { downloadedPath, keptFor, useAway } from "./downloads/playHere";
import type { DownloadedChoice } from "./play";
import { answerWithin, within } from "./offline/keep";
import { reachable } from "./offline/reach";
import { AGAIN_EVERY_MS, addCues, fetchSubtitles, parseCues, subtitleLabel, type Shown } from "./subtitles";
import { episodeCode } from "./shows/episodes";
import "./player/player.css";
import { BareButton, matches, usePageTitle } from "./ui";
import { giveBack } from "./ui/modal";

type Decision = components["schemas"]["Decision"];
type CopyInfo = components["schemas"]["CopyInfo"];
type Change = components["schemas"]["QualityChange"];
type State = components["schemas"]["ReportState"];

/** How often a playing player reports. */
const REPORT_EVERY_MS = 10_000;
/** How often a paused one does, so its session doesn't end. */
const PAUSED_REPORT_EVERY_MS = 30_000;
/** How often what's loaded is looked at, for Automatic. */
const SAMPLE_EVERY_MS = 1_000;
/** A wait for data is reported again this often while it goes on. */
const WAITING_REPORT_EVERY_MS = 2_000;
/** A stream made ready to take over that isn't ready by then isn't waited for. */
const READY_WITHIN_MS = 20_000;
/** A stream that fails is asked for again this many times, then the failure shown. */
const RETRIES = 2;
/** Played this far past where it or a part started, a stream's earlier failures are forgotten. */
const RECOVERED_AFTER_MS = 30_000;
/** Subtitles that fail to come are asked for this many times more. */
const SUBTITLE_RETRIES = 3;
/** The controls hide after this long playing with nothing touched. */
const HIDE_AFTER_MS = 3_000;
/** A notice in the corner shows this long. */
const NOTICE_FOR_MS = 6_000;
/** Up next is kept this much before where a report's answer starts naming it (specs/playback.md#the-queue), give or take where the report was. */
const NEXT_KEPT_MS = 1_000;
/** A queue kept from earlier is said this long, with Show it and Clear it. */
const KEPT_FOR_MS = 15_000;

/** Why Automatic stepped down, in words. */
function loweredFor(reason: string): string {
  const key = `player:ui.loweredFor.${reason}`;
  return i18n.exists(key) ? t(key as `player:ui.loweredFor.${"network" | "device"}`) : reason;
}

/** A play request: from where, replacing which session, at what quality, with which audio and subtitles (null: none), of which copy, and whether to make it ready beside the one playing. */
interface Ask {
  start_ms?: number;
  replaces?: string;
  quality?: QualityName;
  audio?: number;
  /** The audio is the person's pick here, kept once the server takes it. */
  audioPicked?: boolean;
  subtitles?: number | null;
  copy?: string;
  beside?: boolean;
  /** The queue's entry it plays, autoplayed or not (specs/playback.md#the-queue). */
  entry?: string;
  autoplayed?: boolean;
  /** Played from a playlist, a collection or a show: the queue carries on with it. */
  from?: NonNullable<Opened["from"]>;
}

/** Whether the page that opened the player chose where to start: else the player asks. */
function chose(opened: Opened | null): boolean {
  return !!opened && (typeof opened.start_ms === "number" || opened.resume === true);
}

/** The first request: what the page chose, or the resume point. */
function firstAsk(opened: Opened | null): Ask {
  if (!opened) return {};
  const ask: Ask = {};
  if (typeof opened.start_ms === "number") ask.start_ms = opened.start_ms;
  if (typeof opened.copy === "string") ask.copy = opened.copy;
  if (typeof opened.audio === "number") ask.audio = opened.audio;
  if (typeof opened.subtitles === "number" || opened.subtitles === null) ask.subtitles = opened.subtitles;
  // Taken from the queue: the session it follows, so the queue carries on.
  if (typeof opened.replaces === "string") ask.replaces = opened.replaces;
  if (typeof opened.entry === "string") ask.entry = opened.entry;
  if (opened.autoplayed === true) ask.autoplayed = true;
  if (opened.from && typeof opened.from.id === "string") ask.from = opened.from;
  return ask;
}

/** How a stream failed: whether a decoder refused what it was sent, and whose track, when the browser says. */
export interface Failed {
  decode: boolean;
  track: "audio" | "video" | null;
  /** How far the stream had been read, in ms, where that's known: what was refused may be ahead of what played. */
  read?: number;
}

/** Codecs this browser failed to decode in a work, by the server's names. */
interface Refused {
  work: string;
  audio: string[];
  video: string[];
  /** Of `audio`, those left out though the browser didn't say whose track it refused. */
  guessed: string[];
  /** Where the furthest of them was, in ms: played past it without them, they're what was refused. */
  guessedFrom: number;
}

/** hls.js's errors for a codec the browser won't take. */
const REFUSED_CODEC: string[] = [
  "bufferAddCodecError",
  "bufferIncompatibleCodecsError",
  "manifestIncompatibleCodecsError",
];

/** The last the server converts to: never left out, or nothing would be left to play. */
const LAST_RESORT = { audio: "aac", video: "h264" } as const;

/** Whether a stream's codec can be left out, for the server to convert to another. */
function canLeaveOut(kind: "audio" | "video", codec: string | null | undefined): codec is string {
  return !!codec && codec !== LAST_RESORT[kind];
}

/** The profile without the codecs this browser failed to decode: the server converts them instead. */
export function withoutRefused(profile: DeviceProfile, refused: { audio: string[]; video: string[] }): DeviceProfile {
  if (!refused.audio.length && !refused.video.length) return profile;
  const kept = (codecs: string[]) => codecs.filter((c) => !refused.audio.includes(c));
  return {
    ...profile,
    audio_decode: kept(profile.audio_decode),
    audio_passthrough: kept(profile.audio_passthrough),
    video: profile.video.filter((v) => !refused.video.includes(v.codec)),
  };
}

/**
 * A browser's error as a failure: a decode error is a decoder refusing what
 * it was sent; so is a source it can't play whose message names a decoder
 * or codec (Chromium's DEMUXER_ERROR_NO_SUPPORTED_STREAMS, or "Unsupported
 * audio object type" for MP3 in fMP4), but not another (a 404, a corrupt file, or Safari's, which says nothing either
 * way). The message (Chromium's "…audio…") says whose, when it does.
 */
export function decodeFailure(error: MediaError | null): Failed {
  const message = error?.message ?? "";
  const decode =
    error?.code === 3 ||
    (error?.code === 4 && /decod|codec|supported_streams|unsupported (audio|video)/i.test(message));
  const track = /audio/i.test(message) ? "audio" : /video/i.test(message) ? "video" : null;
  return { decode, track: decode ? track : null };
}

/**
 * Safari's "can't play this source" (code 4) says nothing, the same for a
 * codec it won't decode as for a source that didn't load. What failed,
 * asked for again, tells them apart: what answers loaded, so its decoder
 * is what refused it.
 */
export function saysNothing(error: MediaError | null): boolean {
  return error?.code === 4 && !error.message;
}

/** A stream that stops this soon after it began to play may have refused a track as it got to it (the picture first, then the sound). */
const JUST_PLAYED_MS = 5_000;

/** How long what failed is waited for, asked again: the player says nothing meanwhile. */
const ANSWERS_WITHIN_MS = 5_000;

/**
 * Whether what failed answers, within 5 s, unless `closed` is aborted
 * first (the player letting it go). A file played as it is is asked with a
 * HEAD request, which neither plays nor starts anything; a stream, by what
 * Safari loaded of its first rendition ([`segmentsOf`]). All of it has to:
 * a segment too slow to come may be what failed. Asked the way the player
 * loaded it, over the network.
 */
export async function answers(src: string, loaded: Loaded | null, closed: AbortSignal): Promise<boolean> {
  const stop = new AbortController();
  const giveUp = () => stop.abort();
  const timer = setTimeout(giveUp, ANSWERS_WITHIN_MS);
  closed.addEventListener("abort", giveUp);
  try {
    if (closed.aborted) return false;
    const files = loaded ? await segmentsOf(src, loaded, stop.signal) : [src];
    // The first that fails settles it.
    await Promise.all(
      files.map(async (file) => {
        const request = new Request(file, { method: "HEAD", credentials: "same-origin", signal: stop.signal });
        const response = await fetch(request);
        if (!response.ok) throw new Error(`it answered ${response.status}`);
      }),
    );
    return files.length > 0;
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
    stop.abort();
    closed.removeEventListener("abort", giveUp);
  }
}

/** A playlist's lines. */
async function playlistLines(url: string, signal: AbortSignal): Promise<string[]> {
  const response = await fetch(new Request(url, { credentials: "same-origin", signal }));
  if (!response.ok) throw new Error(`the playlist answered ${response.status}`);
  return (await response.text()).split(/\r?\n/).map((line) => line.trim());
}

/** What a player had loaded of an HLS stream: from where it starts to how far, in ms, and whether it was reading on. */
export interface Loaded {
  from: number;
  to: number;
  ahead: boolean;
}

/** How far a segment's start may be from where the player had loaded to and still be the next: lengths in a playlist are rounded. */
const BOUNDARY_MS = 100;

/**
 * The files `loaded` takes in of the HLS stream at `master`: its first
 * rendition's, which carries what's copied: the first segment (read for the
 * stream's length), those loaded, and the one after where it was reading
 * on, each after its init section (fMP4; parts joined have one each). None
 * where it starts past the end.
 */
export async function segmentsOf(master: string, loaded: Loaded, signal: AbortSignal): Promise<string[]> {
  let url = master;
  let lines = await playlistLines(url, signal);
  const variant = lines.findIndex((line) => line.startsWith("#EXT-X-STREAM-INF:"));
  if (variant >= 0) {
    const uri = lines.slice(variant + 1).find((line) => line && !line.startsWith("#"));
    if (!uri) return [];
    url = new URL(uri, url).href;
    lines = await playlistLines(url, signal);
  }
  let init: string | null = null;
  const segments: { init: string | null; file: string; start: number; end: number }[] = [];
  let duration = 0;
  for (const line of lines) {
    if (line.startsWith("#EXT-X-MAP:")) {
      const uri = /URI="([^"]+)"/.exec(line)?.[1];
      init = uri ? new URL(uri, url).href : null;
    } else if (line.startsWith("#EXTINF:")) {
      duration = (Number.parseFloat(line.slice("#EXTINF:".length)) || 0) * 1000;
    } else if (line && !line.startsWith("#")) {
      const start = segments.at(-1)?.end ?? 0;
      segments.push({ init, file: new URL(line, url).href, start, end: start + duration });
    }
  }
  const first = segments.findIndex((s) => loaded.from < s.end);
  if (first < 0) return [];
  // Past what it loaded: the one it was reading, which counts too.
  const reached = loaded.ahead ? loaded.to - BOUNDARY_MS : loaded.to;
  const past = segments.findIndex((s, i) => i > first && s.start > reached);
  const read = segments.slice(first, past < 0 ? undefined : past + (loaded.ahead ? 1 : 0));
  if (first > 0) read.unshift(segments[0]!);
  return [...new Set(read.flatMap((s) => (s.init ? [s.init, s.file] : [s.file])))];
}

/** How playing ended: played to the end, ended by the server, or failing too often. */
interface Ended {
  at: number;
  why: "end" | "gone" | "failing";
  /** Ended by an administrator in Activity: who, and what they said. */
  stop?: StopNote;
}

/** An administrator's stop, as the report's refusal or the event stream says it. */
export interface StopNote {
  by: string;
  message: string | null;
}

/** The stop in a refused report's details (`play.stoppedByAdministrator`), if it says one. */
function stopOf(error: unknown): StopNote | undefined {
  const details = (error as { details?: { stopped_by?: unknown; message?: unknown } } | undefined)?.details;
  if (!details || typeof details.stopped_by !== "string") return undefined;
  return { by: details.stopped_by, message: typeof details.message === "string" ? details.message : null };
}

/** Whether the pointer is coarse (a finger), where a tap shows the controls rather than pausing. */
function coarse(): boolean {
  return matches("(pointer: coarse)");
}

export function PlayerPage(props: {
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
  /** Brings the small player back over the window. */
  onExpand: (title?: string) => void;
}) {
  const { t } = useTranslation(["common", "player", "queue"]);
  const { work, mini, list } = props;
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
    queryKey: ["work", work],
    queryFn: () => call(api.GET("/api/v1/works/{id}", { params: { path: { id: work } } })),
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
        ? `${episodeCode(place.season, place.number)} · ${info.data.title}`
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
  const [ask, setAsk] = useState<Ask | null>(() => (chose(opened) ? firstAsk(opened) : null));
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
  useEffect(() => {
    if (ask !== null || prompt || info.isFetching || !info.isFetchedAfterMount) return;
    // Only as fetched now: a failed fetch plays from the server's place, unasked.
    const resume = info.status === "success" ? info.data.resume : null;
    // Left for the corner meanwhile: nobody to ask; it plays on from the place.
    if (resume && resume.position_ms > 0 && mini) setAsk({ ...firstAsk(opened), start_ms: resume.position_ms });
    else if (resume && resume.position_ms > 0)
      setPrompt({ at: resume.position_ms, length: resume.duration_ms ?? info.data?.duration_ms ?? null });
    else setAsk(firstAsk(opened));
  }, [ask, prompt, mini, info.isFetching, info.isFetchedAfterMount, info.status, info.data]);

  // The stream the controls drive, and its state.
  const [handle, setHandle] = useState<Handle | null>(null);
  // Of a copy of several parts played as it is, the part playing.
  const [part, setPart] = useState<{ index: number; of: number } | null>(null);
  const media = useMedia(handle);

  // The store knows what plays, so opening this work again with the same choice plays on.
  useEffect(() => {
    if (decision)
      notePlaying(work, {
        copy: decision.copy,
        audio: decision.audio ?? null,
        subtitles: decision.subtitles?.track ?? null,
      });
  }, [work, decision]);

  // The request for the ask in hand, so an effect run again for the same
  // ask (React's StrictMode, as the dev server runs it) takes its answer
  // rather than asking twice: a second session would end the first (#415).
  const asked = useRef<{ work: string; ask: Ask; answer: Promise<Decision> } | null>(null);
  useEffect(() => {
    if (!ask) return;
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
    const answer =
      same ??
      askToPlay(
        api.POST("/api/v1/play", {
          body: {
            work,
            device: deviceId(),
            profile: withoutRefused(deviceProfile(), refused.current),
            start_ms: ask.start_ms ?? null,
            replaces: ask.replaces ?? null,
            keep_previous: !!ask.beside,
            quality: ask.quality ?? null,
            copy: ask.copy ?? null,
            audio: ask.audio ?? null,
            ...(ask.entry ? { entry: ask.entry } : {}),
            ...(ask.autoplayed ? { autoplayed: true } : {}),
            ...(ask.from
              ? {
                  from: {
                    kind: ask.from.kind,
                    id: ask.from.id,
                    ...(ask.from.at === undefined ? {} : { at: ask.from.at }),
                  },
                }
              : {}),
            // Left out, the subtitles chosen before; null, none.
            ...(ask.subtitles === undefined ? {} : { subtitles: ask.subtitles }),
          },
        }),
      );
    asked.current = { work, ask, answer };
    answer.then(
      (decided) => {
        if (cancelled) return;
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
        // The one playing plays on.
        if (ask.beside) setNotice(sentence((t) => t("player:ui.cantChange", { why: failed.message })));
        else setError(failed);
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
    const copy = info.data?.copies.find((c) => c.id === d.copy);
    // A codec left out changes what's sent next, so it isn't the same
    // failure again and doesn't count: the server gets to AAC and H.264
    // however many it converted to on the way. A video codec is left out
    // once, and an audio codec once between two of them, so this ends.
    if (!(why?.decode && refuse(d, why, copy, position))) failures.current += 1;
    if (failures.current > RETRIES) {
      setDecision(null);
      setNext(null);
      setHandle(null);
      endedOn.current = null;
      setEnded({ at: position, why: "failing" });
    } else {
      again(position, d.session);
    }
  };
  /** The file `d` plays at `at`, of a copy of several parts: the one playing. */
  const sourceAt = (d: Decision, at: number) =>
    // Of files played one after the other, the player knows which.
    (part && playsParts(d) ? d.parts[part.index] : joinedAt(d.parts, at))?.source ?? null;
  /**
   * A decoder refused what `d` sent it at `at`, as it is, copied or
   * converted: that codec is left out of the profile for the rest of the
   * work, and the server converts to another. The track the browser named,
   * else the audio first, then the video; never AAC or H.264, the last the
   * server converts to. Of several parts joined, those read by then, the
   * furthest first: the next is read while this one plays. What the one
   * playing sends too comes last, as it plays there. With the video left
   * out, the audio left out on a guess before it wasn't it, and comes back.
   * Whether there was one to leave out.
   */
  const refuse = (d: Decision, why: Failed, copy: CopyInfo | undefined, at: number): boolean => {
    const r = refused.current;
    const { track } = why;
    const source = d.method === "direct" ? sourceAt(d, at) : null;
    const audioTrack = copy?.audio_tracks.find((t) => t.id === (d.audio ?? copy.audio));
    const sent =
      d.method === "direct"
        ? [{ from: at, output: source ?? { audio: audioTrack, video: { codec: copy?.video_codec } } }]
        : outputsRead(d, at, why.read ?? at);
    const playing = sent.at(-1);
    const candidates = sent.flatMap(({ from, output }) =>
      (["audio", "video"] as const)
        .filter((kind) => !track || kind === track)
        .map((kind) => ({ kind, from, codec: output[kind]?.codec }))
        .filter(({ kind, codec }) => output === playing?.output || codec !== playing?.output[kind]?.codec),
    );
    for (const { kind, from, codec } of candidates) {
      if (!canLeaveOut(kind, codec) || r[kind].includes(codec)) continue;
      if (kind === "audio") {
        if (!track) {
          r.guessedFrom = r.guessed.length ? Math.max(r.guessedFrom, from) : from;
          r.guessed = [...r.guessed, codec];
        }
      } else {
        r.audio = r.audio.filter((c) => !r.guessed.includes(c));
        r.guessed = [];
      }
      r[kind] = [...r[kind], codec];
      return true;
    }
    return false;
  };

  /**
   * Plays at another quality, or with other audio or subtitles, from where
   * it is, the new stream made ready beside this one. False when it can't
   * now: another change is under way.
   */
  const change = (to: { quality?: QualityName; subtitles?: number | null; audio?: number }): boolean => {
    if (!decision || changing.current) return false;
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
      start_ms: position.current(),
      replaces: decision.session,
      quality: ask.quality,
      audio: ask.audio,
      audioPicked: ask.audioPicked,
      subtitles: ask.subtitles,
      copy: ask.copy,
    });
  };

  // ---- What the person sets ----
  const { volume, setVolume, setVolumeNow } = useVolume();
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
  const tracksButton = useRef<HTMLButtonElement>(null);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const playButton = useRef<HTMLButtonElement>(null);
  const root = useRef<HTMLElement>(null);
  // The seek bar and buttons, which subtitles keep clear of while they show.
  const bottom = useRef<HTMLDivElement>(null);
  const panelButton = (name: PanelName) => (name === "tracks" ? tracksButton : settingsButton).current;
  const closePanel = (focus = true) => {
    if (!panel) return;
    if (focus) giveBack([panelButton(panel.name)], { preventScroll: true });
    setPanel(null);
  };
  const togglePanel = (name: PanelName) => {
    if (panel?.name === name) return closePanel();
    setDetails(false);
    setQueueOpen(false);
    setPanel({ name, view: "main" });
  };
  // One panel at a time: the queue, the menus and How it plays close each other.
  const openQueue = (from?: HTMLElement | null) => {
    setPanel(null);
    setDetails(false);
    setHelp(false);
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
  const session = decision?.session ?? null;
  holds.current = session;
  // Seek previews made while it plays, by the session they came for: shown
  // from the seek bar's next look, unannounced.
  const [madeSince, setMadeSince] = useState<{ session: string; previews: Previews } | null>(null);
  useEffect(() => {
    const made = (event: Event) => {
      const note = (event as CustomEvent<PreviewsNote>).detail;
      if (note?.session) setMadeSince({ session: note.session, previews: note.previews });
    };
    globalThis.addEventListener(PREVIEWS_EVENT, made);
    return () => globalThis.removeEventListener(PREVIEWS_EVENT, made);
  }, []);
  const previews = decision?.previews ?? (madeSince && madeSince.session === session ? madeSince.previews : null);
  const length = decision?.duration_ms ?? info.data?.duration_ms ?? media.length ?? 0;
  const markers: Markers = useMemo(
    () =>
      markersFrom(decision?.markers, decision?.chapters, length, previews, (n) =>
        t("player:panels.chapterNumbered", { n }),
      ),
    [decision?.markers, decision?.chapters, length, previews, t],
  );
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
  const mine = useRemote().mine;
  useEffect(() => {
    if (session && mine?.session === session && queue.data && mine.version !== queue.data.version) void queue.refetch();
  }, [session, mine?.session, mine?.version]);
  // Up next as a report's answer names it, from the credits (else 30 seconds before the end).
  const [nextUp, setNextUp] = useState<NextUp | null>(null);
  // A report the server answers without working out what's next (one
  // too soon after the last) leaves it out: Up next stays, counting on and
  // Stay remembered, while it's still near the end and still what's next.
  const keptNext = (was: NextUp | null, at: number): NextUp | null =>
    was &&
    length > 0 &&
    at >= nextFrom(markers, length) - NEXT_KEPT_MS &&
    (queue.data || (queue.isPending && !queue.isError))
      ? was
      : null;
  /**
   * Up next as the queue read here now has it: changed since the server
   * worked it out (Play next, a remove, another device), what's first now
   * takes its place, counting as it did; nothing next, it goes. Passing
   * through another entry, Stay on this one is kept.
   */
  const asQueued = (next: NextUp | null): NextUp | null => {
    if (!next || !queue.data) return next;
    const first = upcoming(queue.data);
    if (!first) return null;
    return first.entry.id === next.entry.id ? next : { ...next, entry: first.entry, from_source: first.fromSource };
  };
  useEffect(() => {
    setNextUp((was) => {
      const now = asQueued(was);
      return now?.entry.id === was?.entry.id ? was : now;
    });
  }, [queue.data]);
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
      // From where the server last said it got to, if that's later than here.
      const fromMs = client.getQueryData<WorkDetail>(workQuery(entry.work).queryKey)?.resume?.position_ms;
      void navigate(downloadedPath(entry.work), {
        replace: true,
        state: { fromMs } satisfies DownloadedChoice,
      });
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
    playUnpressed(entry.work, next, whole, !autoplayed);
  };
  const upCount = queue.data?.next.length ?? (mine?.session === session ? mine.count : 0);
  // This browser, as the server names a device that added to a queue (the name given it, else
  // its browser and system): its own additions aren't labeled.
  const thisDevice = useQuery({ ...thisDeviceQuery(), refetchInterval: false, staleTime: 60_000 });
  const ownDevice = givenName(thisDevice.data) ?? wordedName(browserCodes());
  const goNext = () => (coming ? playEntry(coming.entry) : say(t("queue:upNextCard.nothingNext")));
  // Where a kept one got to is asked as it's named, near the end, so that it needn't wait for Bosh at its turn.
  const nextWork = nextUp?.entry.work;
  useEffect(() => {
    if (!nextWork) return;
    void isKept(nextWork).then((kept) => {
      if (kept) void client.prefetchQuery({ ...workQuery(nextWork), staleTime: 0 });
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

  // ---- What's shown over the picture ----
  const firstStream = handoff === null && !replaced;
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
        onBack={props.onClose}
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
        onBack={props.onClose}
      />
    );
  } else if (error && problemOf(error).kind === "nothing-here" && info.isFetching && !info.isFetchedAfterMount) {
    // Nothing there to play, while the work is read again: whether it's
    // gone or only the copy asked for is known once that's answered, so
    // neither the server's words nor Nothing here shows before (#192).
    card = <StartingCard title={title} waiting="answer" onBack={props.onClose} />;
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
          setAsk(ask ? { ...ask } : firstAsk(opened));
        }}
        onBack={props.onClose}
      />
    );
  } else if (!decision) {
    card = <StartingCard title={title} waiting="answer" onBack={props.onClose} />;
  }
  // A stream's first picture not come while playing is asked for: it's
  // said, and only pausing does anything meanwhile. A file played as it is
  // shows the browser's own wait.
  const starting = !card && !!decision && decision.method !== "direct" && firstStream && !media.loaded && !media.paused;
  // Not focused: Space, pressed to pause meanwhile, mustn't press Back.
  if (starting)
    card = (
      <StartingCard
        title={title}
        waiting={playsAs(decision) === "transcode" ? "conversion" : "stream"}
        focus={false}
        onBack={props.onClose}
      />
    );
  const blocked = card !== null || !decision;

  // ---- The controls hide while it plays ----
  const [idle, setIdle] = useState(false);
  const hovering = useRef(false);
  const dragging = useRef(false);
  const hideTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const canHide = useRef(false);
  canHide.current =
    !mini &&
    !media.paused &&
    !panel &&
    !details &&
    !help &&
    !queueOpen &&
    !blocked &&
    !hovering.current &&
    !dragging.current;
  const poke = () => {
    setIdle(false);
    clearTimeout(hideTimer.current);
    const wait = () => {
      hideTimer.current = setTimeout(() => {
        if (canHide.current) setIdle(true);
        else if (handle && !handle.video.paused) wait();
      }, HIDE_AFTER_MS);
    };
    wait();
  };
  useEffect(() => {
    if (!media.paused) poke();
    else setIdle(false);
  }, [media.paused]);
  useEffect(() => () => clearTimeout(hideTimer.current), []);

  // ---- Doing what's asked ----
  const toggle = () => {
    const video = handle?.video;
    if (!video || (blocked && !starting)) return;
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
    handle.seek(to);
    media.refresh();
    if (announce) say(clock(to));
  };
  const seekBy = (ms: number) => handle && seekTo(handle.position() + ms, true);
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
  const [pip, setPip] = useState(false);
  // The picture-in-picture window's height: subtitles are sized from it
  // there, not from this window, which would fill a small one with them.
  const [pipHeight, setPipHeight] = useState<number | null>(null);
  const pipOffered = typeof document !== "undefined" && document.pictureInPictureEnabled === true;
  useEffect(() => {
    const video = handle?.video;
    if (!video) return;
    let window: PictureInPictureWindow | null = null;
    const resized = () => setPipHeight(window?.height || null);
    const enter = (event: Event) => {
      setPip(true);
      window?.removeEventListener("resize", resized);
      window = (event as PictureInPictureEvent).pictureInPictureWindow ?? null;
      window?.addEventListener("resize", resized);
      resized();
    };
    const leave = () => {
      setPip(false);
      window?.removeEventListener("resize", resized);
      window = null;
      setPipHeight(null);
    };
    video.addEventListener("enterpictureinpicture", enter);
    video.addEventListener("leavepictureinpicture", leave);
    return () => {
      video.removeEventListener("enterpictureinpicture", enter);
      video.removeEventListener("leavepictureinpicture", leave);
      // A new stream takes over in a new video, and the old one's window
      // closes with it, unheard: the player's sizes come back.
      if (window) leave();
    };
  }, [handle]);
  const pipSize = pipHeight === null ? null : pipCueSize(style.size, pipHeight);
  // The subtitle already showing takes its size there, and a style chosen meanwhile, at once.
  useEffect(() => {
    if (pipSize !== null && handle) redrawCues(handle.video);
  }, [handle, pipSize, style]);
  const togglePip = () => {
    if (document.pictureInPictureElement) void document.exitPictureInPicture().catch(() => undefined);
    else void handle?.video.requestPictureInPicture?.().catch(() => undefined);
  };
  const textTracks = decision?.subtitle_tracks ?? [];
  const toggleSubtitles = () => {
    if (!decision) return;
    if (decision.subtitles) {
      const was = decision.subtitles.track;
      if (!changeSubtitles(null)) return;
      lastSubtitles.current = was;
      say(t("player:ui.subtitlesOff"));
      return;
    }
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
      previous: () => say(t("player:ui.nothingBefore")),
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
      queue: () => (queueOpen ? closeQueue() : openQueue()),
      skipIntro: () => skipIntro(),
    };
    commands[command]();
  };

  // ---- Keys, while the player covers the window ----
  const onKey = useRef<(event: KeyboardEvent) => void>(() => {});
  onKey.current = (event) => {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest("dialog")) return;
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
  const sessionActions = useRef<Partial<Record<MediaSessionAction, () => void>>>({});
  const seekToRef = useRef(seekTo);
  seekToRef.current = seekTo;
  sessionActions.current = {
    play: () => !blocked && void handle?.video.play()?.catch(() => undefined),
    pause: () => (!blocked || starting) && handle?.video.pause(),
    seekbackward: () => seekBy(-10_000),
    seekforward: () => seekBy(10_000),
    // Small, it opens whole over a page that may ask before it's left.
    // Autoplay may have started it meanwhile, in a player of its own: that's opened instead.
    nexttrack: () =>
      !blocked &&
      coming &&
      leaveThen(() => {
        const other = gone.current ? openAddress("film") : null;
        if (other) void navigate(other);
        else playEntry(coming.entry);
      }),
  };
  const artwork = info.data?.backdrop?.address ?? info.data?.poster?.address ?? null;
  useEffect(() => {
    const session = globalThis.navigator?.mediaSession;
    if (!session) return;
    try {
      if (typeof MediaMetadata !== "undefined")
        session.metadata = new MediaMetadata({
          title: title ?? "",
          artwork: artwork ? [{ src: new URL(artwork, globalThis.location.origin).href }] : [],
        });
    } catch {
      // A browser that refuses the picture keeps what it had.
    }
    const actions: MediaSessionAction[] = ["play", "pause", "seekbackward", "seekforward", "nexttrack"];
    for (const action of actions) {
      try {
        session.setActionHandler(action, () => sessionActions.current[action]?.());
      } catch {
        // An action the browser doesn't have.
      }
    }
    try {
      session.setActionHandler("seekto", (details) => {
        if (typeof details.seekTime === "number") seekToRef.current(details.seekTime * 1000);
      });
    } catch {
      // An action the browser doesn't have.
    }
    return () => {
      for (const action of [...actions, "seekto" as const]) {
        try {
          session.setActionHandler(action, null);
        } catch {
          // As above.
        }
      }
      session.metadata = null;
    };
  }, [title, artwork, handle]);

  // ---- Leaving, and the small player ----
  // Only what plays, or is starting, carries on small: anything else closes.
  const keepable = !prompt && !error && !ended;
  useEffect(() => {
    if (!mini) return;
    setPanel(null);
    setDetails(false);
    setHelp(false);
    setQueueOpen(false);
    setIdle(false);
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
  const audioTracks = (copy?.audio_tracks ?? []).map((t) => ({ id: t.id, label: audioLabel(t) }));
  const audioPlaying = decision?.audio ?? copy?.audio ?? null;
  const audioTrack = copy?.audio_tracks.find((t) => t.id === audioPlaying);
  const subtitleTracks = textTracks.map((t) => ({ id: t.id, label: subtitleLabel(t) }));
  // How it plays now: of several parts, the one playing says what it is and, joined, what it sends.
  const playsAt = media.known ? media.time : (decision?.start_ms ?? 0);
  const plays = decision && { ...decision, output: outputAt(decision, playsAt) };
  const source = decision && sourceAt(decision, playsAt);
  const playing = [decision, next].filter((d): d is Decision => d !== null);
  const paused = media.paused;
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
    if (!onTv()) return;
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
        if (!handle || (blocked && !starting)) return false;
        handle.video.pause();
        return true;
      case "resume":
        if (!handle || blocked) return false;
        void handle.video.play()?.catch(() => undefined);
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
        props.onClose();
        return true;
      // The web player doesn't say it takes these.
      case "next":
      case "previous":
        return false;
    }
  };
  useEffect(() => obey((command) => told.current(command)), []);
  // Ended, failed or asking where to start, nothing plays; the stream
  // that played to its end stays behind its card.
  const remoteState: TargetState =
    ended || error || prompt
      ? { playing: "idle", volume: { level: volume.level, muted: volume.muted } }
      : decision
        ? {
            playing: paused ? "paused" : media.waiting ? "buffering" : "playing",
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
  useEffect(() => reportState(remoteState));
  // Closed: nothing plays here.
  useEffect(() => () => reportState({ playing: "idle" }), []);

  return (
    <section
      ref={root}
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
              decision={d}
              active={active}
              handoff={active ? handoff : null}
              position={position}
              prefs={prefs}
              offset={offset}
              controls={bottom}
              lifted={!idle && !mini && !blocked}
              poster={artwork}
              onActive={setHandle}
              onStopped={() => void refreshWatchState(client, work)}
              onPart={(index) => setPart(index !== null && d.parts.length > 1 ? { index, of: d.parts.length } : null)}
              onEnded={(at, why, stop) => {
                endedOn.current = d.copy;
                setEnded({ at, why, stop });
              }}
              onRecovered={(played) => {
                failures.current = 0;
                // It plays without them, there: guessed right.
                if (active && played && position.current() >= refused.current.guessedFrom) refused.current.guessed = [];
              }}
              onFailed={(at, why) => (active ? failed(at, d, why) : notReady())}
              onChange={stepped}
              onNext={(said, at) => active && setNextUp((was) => asQueued(said ?? keptNext(was, at)))}
              touched={touched}
              onReady={ready}
              waitsForPress={active && d.session === autoplayed}
              onMuted={() => {
                setVolumeNow((v) => ({ ...v, muted: true }));
                setNotice(sentence((t) => t(firstStream ? "player:ui.soundOffToStart" : "player:ui.soundTurnedOff")));
              }}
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
          {media.waiting && !card && (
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
              <h1 id="p-title">{place?.title ?? title ?? t("player:ui.playing")}</h1>
              {episodeLine && <p className="p-episode">{episodeLine}</p>}
              {part && <p>{t("player:ui.part", { n: part.index + 1, of: part.of })}</p>}
            </div>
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
              onClick={props.onClose}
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
                {t("queue:next", { title: entryName(nextUp.entry, showing) })}
              </button>
            )}
            {upNext.card && nextUp && (
              <UpNext
                title={entryName(nextUp.entry, showing)}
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
                {coming && (
                  <button
                    type="button"
                    className="p-button"
                    aria-label={t("queue:next", { title: entryName(coming.entry, showing) })}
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
                  aria-label={t("player:ui.settingsLabel")}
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
                  disabled={!decision}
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
              onRate={changeRate}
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
              onPlay={(entry) => playEntry(entry)}
              onClose={() => closeQueue()}
              say={say}
              onProblem={(message) => setNotice(asSaid(message))}
            />
          )}
          {help && <Help onClose={() => setHelp(false)} />}
          {card}
        </>
      )}
      {mini && (
        <div className="p-mini-bar">
          <button type="button" className="p-mini-open" onClick={() => props.onExpand(title ?? undefined)}>
            <span className="sr-only">{t("player:ui.openThe")} </span>
            <strong>{title ?? t("player:ui.playing")}</strong>
          </button>
          <button type="button" className="p-button" aria-label={playLabel} onClick={toggle}>
            <PIcon name={paused ? "play" : "pause"} />
          </button>
          <button
            type="button"
            className="p-button p-mini-expand"
            aria-label={t("player:ui.open")}
            title={t("player:ui.open")}
            onClick={() => props.onExpand(title ?? undefined)}
          >
            <PIcon name="expand" />
          </button>
          <button
            type="button"
            className="p-button"
            aria-label={t("player:ui.stopClose")}
            title={t("player:ui.stopCloseShort")}
            onClick={props.onClose}
          >
            <PIcon name="close" />
          </button>
          <span className="p-mini-progress" aria-hidden="true">
            <span style={{ width: `${share}%` } as CSSProperties} />
          </span>
        </div>
      )}
      <p className="sr-only" aria-live="polite">
        <span key={said.n}>{said.text}</span>
      </p>
    </section>
  );
}

/**
 * Subtitles beside the stream, as cues of one text track of `video`'s:
 * fetched again while the server is still reading them, the cues read
 * since added as they come, moved by the person's timing (`offset`, in
 * seconds). Not before `ready`: hls.js clears the video's text tracks as
 * it attaches.
 */
function useBesideSubtitles(
  video: { current: HTMLVideoElement | null },
  url: string | null,
  ready: boolean,
  part: Part | null,
  offset: number,
) {
  // A part of several, played as it is: its own cues, at its own times.
  const partStart = part?.start_ms ?? null;
  const partLength = part?.duration_ms ?? null;
  const offsetNow = useRef(offset);
  offsetNow.current = offset;
  // The cues shown, by their times in the file, to move when the timing does.
  const showing = useRef<Shown<VTTCue> | null>(null);
  useEffect(() => {
    const media = video.current;
    if (!url || !ready || !media || typeof media.addTextTrack !== "function" || typeof VTTCue === "undefined") return;
    const track = media.addTextTrack("subtitles", t("player:panels.subtitles"));
    track.mode = "showing";
    const shown: Shown<VTTCue> = new Map();
    showing.current = shown;
    const abort = new AbortController();
    let failures = 0;
    let again: ReturnType<typeof setTimeout> | undefined;
    const load = () => {
      fetchSubtitles(url, abort.signal).then(
        ({ text, complete }) => {
          if (abort.signal.aborted) return;
          failures = 0;
          const cues = parseCues(text);
          const own = partStart === null ? cues : cuesOfPart(cues, { start_ms: partStart, duration_ms: partLength });
          addCues(track, shown, own, (cue) => {
            const by = offsetNow.current;
            return new VTTCue(Math.max(0, cue.start + by), Math.max(0, cue.end + by), cue.text);
          });
          // Placed clear of the controls before they show, not as they do.
          media.dispatchEvent(new Event(CUES_CHANGED));
          if (!complete) again = setTimeout(load, AGAIN_EVERY_MS);
        },
        () => {
          if (abort.signal.aborted) return;
          failures += 1;
          if (failures <= SUBTITLE_RETRIES) again = setTimeout(load, AGAIN_EVERY_MS);
        },
      );
    };
    load();
    return () => {
      abort.abort();
      clearTimeout(again);
      showing.current = null;
      track.mode = "disabled";
    };
  }, [video, url, ready, partStart, partLength]);
  // The timing moved: every cue shown moves with it, from its time in the file.
  useEffect(() => {
    for (const [key, together] of showing.current ?? []) {
      const [start = 0, end = 0] = key.split(" ").map(Number);
      for (const { cue } of together) {
        cue.startTime = Math.max(0, start + offset);
        cue.endTime = Math.max(0, end + offset);
      }
    }
    video.current?.dispatchEvent(new Event(CUES_CHANGED));
  }, [video, offset]);
}

/** Seconds loaded past the playhead's, where it ends; `null` when the browser can't say. */
function bufferedEnd(video: HTMLVideoElement): number | null {
  const ranges = video.buffered;
  for (let i = 0; i < ranges.length; i++) {
    if (ranges.start(i) <= video.currentTime + 0.5 && ranges.end(i) >= video.currentTime) return ranges.end(i);
  }
  return ranges.length ? video.currentTime : null;
}

/**
 * The video, and its reports to the server while it plays. One being made
 * ready to take over (`active` false) loads, silent and out of sight,
 * says when it can play, and reports nothing until it takes over.
 */
function Playing(props: {
  decision: Decision;
  active: boolean;
  /** Where to take over from, in ms, once active. */
  handoff: number | null;
  /** Set, while active, to where it is. */
  position: { current: () => number };
  /** The volume and speed it takes on as it becomes the one playing. */
  prefs: { current: { level: number; muted: boolean; rate: number } };
  /** The subtitles' timing, in seconds. */
  offset: number;
  /** The seek bar and buttons, which subtitles keep clear of… */
  controls: { current: HTMLElement | null };
  /** …while they show. */
  lifted: boolean;
  /** The work's picture, until the video's first comes. */
  poster: string | null;
  /** It's the one playing now: what the controls drive. */
  onActive: (handle: Handle) => void;
  /** Refresh the saved position once the final report is accepted. */
  onStopped: () => void;
  /** The part of several that plays, played as it is; null for a stream of one. */
  onPart: (index: number | null) => void;
  /** Played to its end, or ended by the server. */
  onEnded: (position: number, why: "end" | "gone", stop?: StopNote) => void;
  onFailed: (position: number, why?: Failed) => void;
  /** It has got far enough that earlier failures don't count, said again in each part; `played` there, not sought. */
  onRecovered: (played: boolean) => void;
  /** Automatic stepped. */
  onChange: (change: Change) => void;
  /** What a report's answer says plays next, and where the report was. */
  onNext: (next: NextUp | null, at: number) => void;
  /** Someone touched the player since the last report: said in the next, and forgotten. */
  touched: { current: boolean };
  /** Made ready beside the one playing, it can play now. */
  onReady: () => void;
  /** Where the browser won't play it with sound, it waits for a press rather than play muted. */
  waitsForPress: boolean;
  /** The browser wouldn't play it with sound: it plays muted. */
  onMuted: () => void;
}) {
  const { t } = useTranslation(["common", "player"]);
  const { decision, active } = props;
  const ref = useRef<HTMLVideoElement>(null);
  // hls.js has attached and read the playlist: text tracks added now stay.
  const [tracksReady, setTracksReady] = useState(false);
  // A copy of several parts played as it is: the part playing.
  const list = playsParts(decision);
  const [part, setPart] = useState(() => (list ? partAt(decision.parts, decision.start_ms).index : 0));
  useBesideSubtitles(
    ref,
    decision.subtitles?.delivery === "beside" ? (decision.subtitles.url ?? null) : null,
    tracksReady,
    list ? (decision.parts[part] ?? null) : null,
    props.offset,
  );
  // Subtitles rise above the controls while they show, and go back down as they hide.
  useEffect(() => {
    const video = ref.current;
    if (!video || !active) return;
    return keepCuesClear(video, props.controls.current, props.lifted);
  }, [active, props.lifted, props.controls, tracksReady]);
  // Moves the playhead to a time in the copy, in ms: into another part where it's there.
  const seekTo = useRef<(ms: number, own?: boolean) => void>(() => {});
  // Where it is, in ms, as the stream's own effect works it out.
  const where = useRef<() => number>(() => decision.start_ms);
  // The latest callbacks and props, so a new render doesn't start the video again.
  const on = useRef(props);
  on.current = props;

  useEffect(() => {
    if (active) on.current.onPart(list ? part : null);
  }, [active, part]);

  useEffect(() => {
    const video = ref.current;
    if (!video) return;
    const url = new URL(decision.url, globalThis.location.origin).href;
    const start = decision.start_ms / 1000;
    const measurer = new Measurer();
    let gone = false;
    // Until it plays, the position is where it starts, not 0.
    let started = false;
    // Of several parts played as it is, the one in the video, whose start is added to its time.
    const parts = playsParts(decision) ? decision.parts : null;
    let current = parts ? partAt(parts, decision.start_ms).index : 0;
    // Where in a part just opened it goes once its file is read, in ms: its time until then.
    let pending: number | null = null;
    let opened = 0;
    // A seek made before the stream could take one (its file not read
    // yet), in ms: it starts there instead, once read.
    let early: number | null = null;
    // Sought by the person, before or since it played, by any control.
    let sought = false;
    // Where the player itself put it last: where it starts, or takes over.
    let placed = decision.start_ms;
    // The furthest it had played, in ms, for the same reason as below.
    let playedTo = decision.start_ms;
    // The furthest it had loaded since it was last sought, in seconds: an error can leave the browser saying nothing of it.
    let loadedTo = 0;
    const partStart = () => (parts ? (parts[current]?.start_ms ?? 0) : 0);
    const position = () =>
      early ?? (started ? partStart() + (pending ?? Math.round(video.currentTime * 1000)) : decision.start_ms);
    where.current = position;
    /** How far the stream has been read past where it plays, in ms: as the browser has it, else as it last said. */
    const readTo = () => {
      const at = position();
      const end = parts ? null : (bufferedEnd(video) ?? loadedTo);
      return end === null ? at : Math.max(at, end * 1000);
    };
    /** Plays part `index` from `offset` ms into it. */
    const openPart = (index: number, offset: number) => {
      if (!parts) return;
      current = index;
      setPart(index);
      pending = offset;
      const opening = ++opened;
      video.src = new URL(parts[index]!.url!, globalThis.location.origin).href;
      video.addEventListener(
        "loadedmetadata",
        () => {
          // A part opened since is another's to place.
          if (opening !== opened || pending === null) return;
          // Where it was sought to meanwhile, if it was.
          if (pending > 0) video.currentTime = pending / 1000;
          pending = null;
        },
        { once: true },
      );
    };
    seekTo.current = (ms: number, own = false) => {
      if (own) placed = ms;
      else sought = true;
      if (!parts && video.readyState < HTMLMediaElement.HAVE_METADATA) {
        early = ms;
        return;
      }
      // Moved before it played, it plays from there.
      started = true;
      if (!parts) {
        video.currentTime = ms / 1000;
        return;
      }
      const at = partAt(parts, ms);
      // Still opening, it goes there once read.
      if (at.index === current && pending !== null) pending = at.offset;
      else if (at.index === current) video.currentTime = at.offset / 1000;
      else {
        openPart(at.index, at.offset);
        void video.play()?.catch(() => undefined);
      }
    };
    const shown = () => on.current.active && !document.hidden;
    // Said once, in the next report but a stop's, then forgotten.
    const touch = (state: State) => {
      if (state === "stopped" || !on.current.touched.current) return {};
      on.current.touched.current = false;
      return { touched: true };
    };
    const report = (state: State, keepalive = false) => {
      if (gone || !on.current.active) return;
      const measures =
        (state === "playing" || state === "buffering") && shown() ? measurer.take(performance.now()) : {};
      const at = position();
      void api
        .POST("/api/v1/playback/{id}/report", {
          params: { path: { id: decision.session } },
          body: { position_ms: at, state, ...measures, ...touch(state) },
          keepalive,
        })
        .then(({ data, error, response }) => {
          // The player may already have unmounted. The page behind it still
          // needs the final position, even during the progress event throttle.
          if (state === "stopped" && response.ok) on.current.onStopped();
          if (response.status === 410 && !gone) {
            gone = true;
            video.pause();
            on.current.onEnded(position(), "gone", stopOf(error));
            return;
          }
          if (!response.ok || gone || !on.current.active) return;
          if (data?.change) on.current.onChange(data.change);
          on.current.onNext(data?.next ?? null, at);
        })
        .catch(() => undefined);
    };

    let destroy = () => {};
    // This stream let go: a failure found out since is no one's to report.
    let closed = false;
    // Asking whether what failed answers, stopped once this is let go.
    const asking = new AbortController();
    const native = decision.method === "direct" || video.canPlayType("application/vnd.apple.mpegurl") !== "";
    if (parts) {
      const at = partAt(parts, decision.start_ms);
      openPart(at.index, at.offset);
      setTracksReady(true);
    } else if (native) {
      video.src = url;
      setTracksReady(true);
    } else {
      let cancelled = false;
      destroy = () => {
        cancelled = true;
      };
      void import("hls.js").then(({ default: Hls }) => {
        if (cancelled) return;
        const hls = new Hls({
          startPosition: start,
          // No worker: the page's policy runs only the server's own scripts.
          enableWorker: false,
          // Automatic plays no size bigger than the player (specs/playback.md#several-sizes).
          capLevelToPlayerSize: decision.quality.chosen === "auto",
        });
        // hls.js clears the video's text tracks on attaching and on loading the playlist.
        let attached = false;
        let parsed = false;
        hls.on(Hls.Events.MEDIA_ATTACHED, () => {
          attached = true;
          if (parsed) setTracksReady(true);
        });
        hls.on(Hls.Events.MANIFEST_PARSED, () => {
          parsed = true;
          if (attached) setTracksReady(true);
        });
        hls.on(Hls.Events.ERROR, (_, data) => {
          if (data.fatal) {
            // The browser refusing a codec, or the element saying it did
            // (read before hls.js lets the element go, which clears it);
            // not a stall or a broken segment. The buffer says whose, or,
            // holding both ("audiovideo"), the element's message may.
            const said = decodeFailure(video.error);
            const decode = REFUSED_CODEC.includes(data.details) || said.decode;
            const buffer = data.sourceBufferName ?? "";
            const track = buffer === "audio" || buffer === "video" ? buffer : said.track;
            const read = Math.max(readTo(), (data.frag?.start ?? 0) * 1000);
            hls.destroy();
            on.current.onFailed(position(), { decode, track, read });
          }
        });
        hls.on(Hls.Events.FRAG_LOADED, (_, data) => {
          // How fast the network brought it: from its first byte, as the
          // wait before is the transcoder's.
          const stats = data?.frag?.stats;
          if (stats && on.current.active) {
            measurer.loaded(stats.loaded, stats.loading.end - Math.max(stats.loading.start, stats.loading.first));
          }
        });
        hls.loadSource(url);
        hls.attachMedia(video);
        destroy = () => hls.destroy();
      });
    }

    // Read: it goes where it was sought to meanwhile, else where it starts
    // (hls.js starts there itself).
    if (!parts) {
      video.addEventListener(
        "loadedmetadata",
        () => {
          if (early !== null) {
            video.currentTime = early / 1000;
            started = true;
            early = null;
          } else if (native && start > 0) video.currentTime = start;
        },
        { once: true },
      );
    }

    // Made ready beside another: say when it can play, or that it didn't get there.
    let readyBy: ReturnType<typeof setTimeout> | undefined;
    const canPlay = () => {
      if (on.current.active) return;
      clearTimeout(readyBy);
      on.current.onReady();
    };
    if (!on.current.active)
      readyBy = setTimeout(() => !on.current.active && on.current.onFailed(position()), READY_WITHIN_MS);

    const playing = () => {
      started = true;
      measurer.playing(performance.now());
      report("playing");
    };
    // Where what it last recovered from began: the stream, then each part it comes to, which it may fail on anew.
    let recovered = -1;
    const timeupdate = () => {
      if (!started) return;
      const at = position();
      playedTo = Math.max(playedTo, at);
      const from = Math.max(decision.start_ms, joinedAt(decision.parts, at)?.start_ms ?? 0);
      if (from !== recovered && at - from >= RECOVERED_AFTER_MS) {
        recovered = from;
        on.current.onRecovered(!sought);
      }
    };
    // Stopped by an administrator in Activity, as the event stream says: at
    // once, rather than at the next report.
    const stopped = (event: Event) => {
      const note = (event as CustomEvent<StoppedNote>).detail;
      if (gone || note?.session !== decision.session) return;
      gone = true;
      video.pause();
      on.current.onEnded(position(), "gone", { by: note.by, message: note.message });
    };
    globalThis.addEventListener(STOPPED_EVENT, stopped);
    // A browser playing HLS itself says a stream failed here.
    const failed = () => {
      if (gone) return;
      gone = true;
      const why = decodeFailure(video.error);
      const src = video.currentSrc || video.src;
      const at = position();
      // A stream is asked about only where it sends a codec to count it
      // against, and what it had read is known: never sought, and not
      // played or only just, in one size (another's segment may be the
      // one that failed).
      const stream = decision.method !== "direct";
      const read = readTo();
      const countable = outputsRead(decision, at, read).some(
        ({ output }) => canLeaveOut("audio", output.audio?.codec) || canLeaveOut("video", output.video?.codec),
      );
      const justPlayed = Math.max(at, playedTo) - decision.start_ms < JUST_PLAYED_MS;
      const known = !sought && (!started || (!decision.adaptive && justPlayed));
      if (why.decode || !saysNothing(video.error) || !src || (stream && !(countable && known))) {
        on.current.onFailed(at, { ...why, read });
        return;
      }
      // Safari's silent refusal: a decoder's if what failed answers.
      // Of several sizes, what it loaded ahead may be another's: only the start is asked about.
      const to = decision.adaptive ? at : Math.max(at, loadedTo * 1000);
      const loaded = stream ? { from: decision.start_ms, to, ahead: started || to > at } : null;
      void answers(src, loaded, asking.signal).then((answered) => {
        if (!closed) on.current.onFailed(at, { decode: answered, track: null, read });
      });
    };
    const progress = () => (loadedTo = Math.max(loadedTo, bufferedEnd(video) ?? 0));
    const paused = () => {
      measurer.interrupted();
      if (!video.ended) report("paused");
    };
    const seeking = () => {
      // By the browser's own controls too, as in full screen on an iPhone.
      if (started && Math.abs(position() - placed) >= 1_000) sought = true;
      loadedTo = bufferedEnd(video) ?? 0;
      measurer.interrupted();
    };
    const seeked = () => report(video.paused ? "paused" : "playing");
    let waitReported = 0;
    const waiting = () => {
      // For want of data while it plays: not a seek's wait, nor the start's.
      if (started && !video.seeking && !video.paused && shown()) {
        const end = bufferedEnd(video);
        measurer.waiting(performance.now(), end === null ? null : (end - video.currentTime) * 1000);
      }
      waitReported = performance.now();
      report("buffering");
    };
    const ended = () => {
      // A part that ends goes on to the next.
      if (parts && current < parts.length - 1) {
        openPart(current + 1, 0);
        void video.play()?.catch(() => undefined);
        return;
      }
      report("stopped");
      gone = true;
      on.current.onEnded(position(), "end");
    };
    const leaving = () => report("stopped", true);
    video.addEventListener("canplay", canPlay);
    video.addEventListener("playing", playing);
    video.addEventListener("pause", paused);
    video.addEventListener("seeking", seeking);
    video.addEventListener("seeked", seeked);
    video.addEventListener("waiting", waiting);
    video.addEventListener("ended", ended);
    video.addEventListener("timeupdate", timeupdate);
    if (native) {
      video.addEventListener("progress", progress);
      video.addEventListener("error", failed);
    }
    globalThis.addEventListener("pagehide", leaving);
    // Where it is, for switching profile, which takes its stop report.
    const forgetPosition = notePosition(() =>
      gone || !on.current.active ? null : { id: decision.session, position_ms: Math.round(position()) },
    );
    let pausedFor = 0;
    const every = setInterval(() => {
      // Ended: the stop was reported, and the session is over.
      if (video.ended || !on.current.active) return;
      if (!video.paused) {
        pausedFor = 0;
        report(measurer.isWaiting ? "buffering" : "playing");
        return;
      }
      pausedFor += REPORT_EVERY_MS;
      if (pausedFor >= PAUSED_REPORT_EVERY_MS) {
        pausedFor = 0;
        report("paused");
      }
    }, REPORT_EVERY_MS);
    const sample = setInterval(() => {
      if (!on.current.active) return;
      if (video.paused || video.seeking || video.ended || !shown()) {
        measurer.interrupted();
        return;
      }
      const now = performance.now();
      measurer.sample(now, video.currentTime, bufferedEnd(video));
      const quality = video.getVideoPlaybackQuality?.();
      if (quality) measurer.framesSoFar(quality.totalVideoFrames, quality.droppedVideoFrames);
      // A wait that goes on is said again, so a long one counts while it lasts.
      if (measurer.isWaiting && now - waitReported >= WAITING_REPORT_EVERY_MS) {
        waitReported = now;
        report("buffering");
      }
    }, SAMPLE_EVERY_MS);
    return () => {
      clearInterval(every);
      clearInterval(sample);
      clearTimeout(readyBy);
      video.removeEventListener("canplay", canPlay);
      video.removeEventListener("playing", playing);
      video.removeEventListener("pause", paused);
      video.removeEventListener("seeking", seeking);
      video.removeEventListener("seeked", seeked);
      video.removeEventListener("waiting", waiting);
      video.removeEventListener("ended", ended);
      video.removeEventListener("timeupdate", timeupdate);
      video.removeEventListener("progress", progress);
      video.removeEventListener("error", failed);
      globalThis.removeEventListener("pagehide", leaving);
      globalThis.removeEventListener(STOPPED_EVENT, stopped);
      forgetPosition();
      leaving();
      gone = true;
      closed = true;
      asking.abort();
      destroy();
      video.removeAttribute("src");
      video.load();
    };
  }, [decision]);

  // Taking over: from where the one before got to, at the person's volume
  // and speed, and the controls drive it from now.
  useEffect(() => {
    const video = ref.current;
    if (!video || !active) return;
    on.current.position.current = () => where.current();
    const prefs = on.current.prefs.current;
    video.volume = prefs.level / 100;
    // The default too: a part's new file starts at it.
    video.defaultPlaybackRate = prefs.rate;
    video.playbackRate = prefs.rate;
    on.current.onActive({ video, position: () => where.current(), seek: (ms) => seekTo.current(ms) });
    if (props.handoff !== null && Math.abs(where.current() - props.handoff) > 250) {
      seekTo.current(props.handoff, true);
    }
    // A browser that won't play sound without a gesture (Safari, once the
    // press that asked to play is long past: a slow answer to it) plays it
    // muted rather than stop, and says so; failing that, it shows its own
    // play button.
    const muted = () => {
      video.muted = true;
      on.current.onMuted();
      void video.play()?.catch(() => undefined);
    };
    video.muted = prefs.muted || prefs.level === 0;
    try {
      void video.play()?.catch((err: unknown) => {
        if (props.waitsForPress) return;
        if (!video.muted && err instanceof DOMException && err.name === "NotAllowedError") muted();
      });
    } catch {
      // An old browser's play() returns nothing and throws nothing on refusal.
    }
    // Only on taking over, not each time the handoff point changes.
  }, [active]);

  return (
    <video
      ref={ref}
      autoPlay={active}
      muted={!active}
      playsInline
      preload="auto"
      poster={props.poster ?? undefined}
      className={active ? undefined : "p-beside"}
      aria-label={active ? t("player:ui.video") : undefined}
      aria-hidden={!active}
    />
  );
}

/**
 * A play request the server answered as for nothing there: Nothing here,
 * unless the work is there to see, when it was the copy asked for that's
 * gone, said in the server's words.
 */
function visible(problem: Problem, workShown: boolean, error: Error): Problem {
  return problem.kind === "nothing-here" && workShown ? { kind: "other", message: error.message } : problem;
}
