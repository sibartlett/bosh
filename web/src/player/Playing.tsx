// The video that plays, or is made ready to take over: its file or stream
// (through hls.js where the browser doesn't play HLS itself), a copy's
// parts one after the other, what it measures and reports to the server
// while it plays, and how it ends or fails.
import type Hls from "hls.js";
import { useTranslation } from "react-i18next";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { Measurer } from "../measure";
import { joinedAt, outputsRead, partAt, playsParts } from "../parts";
import type { NextUp } from "../queue/data";
import type { components } from "../schema";
import { STOPPED_EVENT, type StoppedNote } from "../shell/events";
import { localSeek } from "./attachment";
import { useBesideSubtitles } from "./beside";
import { keepCuesClear } from "./cueLift";
import { answers, decodeFailure, saysNothing, type Failed } from "./failures";
import type { Receiver } from "./synchronized";
import type { Handle } from "./media";
import { whyNotLoaded } from "./notLoaded";
import { canLeaveOut } from "./refused";
import { notePosition } from "./store";

type Decision = components["schemas"]["Decision"];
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
/** Played this far past where it or a part started, a stream's earlier failures are forgotten. */
const RECOVERED_AFTER_MS = 30_000;

/** hls.js's errors for a codec the browser won't take. */
const REFUSED_CODEC: string[] = [
  "bufferAddCodecError",
  "bufferIncompatibleCodecsError",
  "manifestIncompatibleCodecsError",
];

/** A stream that stops this soon after it began to play may have refused a track as it got to it (the picture first, then the sound). */
const JUST_PLAYED_MS = 5_000;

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

// Ask for the master playlist while hls.js loads. Match its same-origin
// request so the browser can give it this response, even with no-store.
function preloadPlaylist(url: string) {
  const link = document.createElement("link");
  link.rel = "preload";
  link.as = "fetch";
  link.crossOrigin = "";
  link.href = url;
  document.head.append(link);
  return link;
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
export function Playing(props: {
  decision: Decision;
  active: boolean;
  receiver?: Receiver;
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
  /** The picture-in-picture window's height, while it plays in one. */
  pip: number | null;
  /** The work's picture, until the video's first comes. */
  poster: string | null;
  /** It's the one playing now: what the controls drive. */
  onActive: (handle: Handle) => void;
  /** A play over: `kept`, its last place was taken; else the server had ended it by then. */
  onStopped: (kept: boolean) => void;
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
  /** Someone touched the player since the last report the server took: said in the next. */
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
  // Subtitles rise above the controls while they show, and go back down as they hide; those their file places go there.
  useEffect(() => {
    const video = ref.current;
    if (!video || !active) return;
    return keepCuesClear(video, props.controls.current, props.lifted, props.pip);
  }, [active, props.lifted, props.controls, props.pip, tracksReady]);
  // Moves the playhead to a time in the copy, in ms: into another part where it's there.
  const seekTo = useRef<(ms: number, own?: boolean) => void>(() => {});
  // Where it is, in ms, as the stream's own effect works it out.
  const where = useRef<() => number>(() => decision.start_ms);
  // The latest callbacks and props, so a new render doesn't start the video again.
  const on = useRef(props);
  const localState = useRef<() => void>(() => {});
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
      early ??
      (started || (on.current.receiver && video.readyState >= HTMLMediaElement.HAVE_METADATA)
        ? partStart() + (pending ?? Math.round(video.currentTime * 1000))
        : decision.start_ms);
    where.current = position;
    /** How far the stream has been read past where it plays, in ms: as the browser has it, else as it last said. */
    const readTo = () => {
      const at = position();
      const end = parts ? null : (bufferedEnd(video) ?? loadedTo);
      return end === null ? at : Math.max(at, end * 1000);
    };
    // A direct file can present frame zero while it seeks to the saved place.
    // Keep the poster until metadata arrives, then reveal the picture when the seek finishes.
    // Full-screen native controls can seek without going through the
    // seek bar. Do not echo the seeks we make for the server's own plans.
    let placing = false;
    const place = (seconds: number) => {
      placing = true;
      video.currentTime = seconds;
      if (decision.method === "direct" && video.seeking) video.style.opacity = "0";
    };
    /** Plays part `index` from `offset` ms into it. */
    const openPart = (index: number, offset: number) => {
      if (!parts) return;
      current = index;
      setPart(index);
      pending = offset;
      const opening = ++opened;
      video.style.opacity = "";
      video.src = new URL(parts[index]!.url!, globalThis.location.origin).href;
      video.addEventListener(
        "loadedmetadata",
        () => {
          // A part opened since is another's to place.
          if (opening !== opened || pending === null) return;
          // Where it was sought to meanwhile, if it was.
          if (pending > 0) place(pending / 1000);
          pending = null;
        },
        { once: true },
      );
    };
    let stream: Hls | undefined;
    seekTo.current = (to: number, own = false) => {
      // Whole, as the server takes them: a point on the seek bar isn't.
      const ms = Math.round(to);
      if (own) placed = ms;
      else sought = true;
      if (!parts && video.readyState < HTMLMediaElement.HAVE_METADATA) {
        early = ms;
        return;
      }
      // Moved before it played, it plays from there.
      started = true;
      placing = true;
      if (!parts) {
        const before = video.currentTime;
        video.currentTime = ms / 1000;
        // hls.js can finish a later download before filling a gap after the
        // seek target. Even a buffered remux can run out while it waits.
        // Keep the buffer and let the element own the seek.
        const at = video.currentTime;
        if (!own && at < before && stream?.hasEnoughToStart) {
          const end = bufferedEnd(video);
          const { frag, state } = stream.inFlightFragments.main;
          if (
            state === "FRAG_LOADING" &&
            frag?.loader &&
            frag.sn !== "initSegment" &&
            end !== null &&
            end < frag.start - stream.config.maxFragLookUpTolerance &&
            (end === at || (decision.method === "remux" && end - at < frag.duration))
          )
            stream.startLoad(at, true);
        }
        return;
      }
      const at = partAt(parts, ms);
      // Still opening, it goes there once read.
      if (at.index === current && pending !== null) pending = at.offset;
      else if (at.index === current) video.currentTime = at.offset / 1000;
      else {
        openPart(at.index, at.offset);
        if (!on.current.receiver) void video.play()?.catch(() => undefined);
      }
    };
    localState.current = () =>
      report(video.paused ? "paused" : video.seeking || measurer.isWaiting ? "buffering" : "playing");
    const shown = () => on.current.active && !document.hidden;
    const report = (state: State, keepalive = false) => {
      if (gone || !on.current.active || (on.current.receiver && !on.current.receiver.active)) return;
      const measures =
        (state === "playing" || state === "buffering") && shown() ? measurer.take(performance.now()) : {};
      const at = position();
      // Someone there is said once, in the next report but a stop's: again
      // only where that one didn't get through. It's of this title alone:
      // the next has a `touched` of its own.
      const { touched } = on.current;
      const said = state !== "stopped" && touched.current;
      if (said) touched.current = false;
      void api
        .POST("/api/v1/playback/{id}/report", {
          params: { path: { id: decision.session } },
          body: { position_ms: at, state, ...measures, ...(said ? { touched: true } : {}) },
          keepalive,
        })
        .then(({ data, error, response }) => {
          if (said && !response.ok) touched.current = true;
          // The player may already have unmounted. The page behind it still
          // needs the final position, even during the progress event throttle.
          // What plays next here can have ended this one first.
          if (state === "stopped" && (response.ok || (gone && response.status === 410)))
            on.current.onStopped(response.ok);
          if (response.status === 410 && !gone) {
            gone = true;
            if (!on.current.receiver) video.pause();
            on.current.onEnded(position(), "gone", stopOf(error));
            return;
          }
          if (!response.ok || gone || !on.current.active) return;
          if (data?.change) on.current.onChange(data.change);
          on.current.onNext(data?.next ?? null, at);
        })
        .catch(() => {
          if (said) touched.current = true;
        });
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
      // Keep the request timing hls.js uses to choose between renditions.
      const playlist = decision.adaptive ? null : preloadPlaylist(url);
      let cancelled = false;
      destroy = () => {
        playlist?.remove();
        cancelled = true;
      };
      // Its code didn't come: said, rather than tried again as a stream that fails is.
      const notLoaded = async () => {
        if (cancelled) return;
        playlist?.remove();
        const why = await whyNotLoaded();
        if (!cancelled) on.current.onFailed(position(), { decode: false, track: null, notLoaded: why });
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
        // Restarting an adaptive download can make hls.js pick a different rendition.
        if (!decision.adaptive) stream = hls;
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
            // Letting go of the element puts it back at 0.
            const at = position();
            stream = undefined;
            hls.destroy();
            on.current.onFailed(at, { decode, track, read });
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
        playlist?.remove();
        hls.attachMedia(video);
        destroy = () => hls.destroy();
      }, notLoaded);
    }

    // Read: it goes where it was sought to meanwhile, else where it starts
    // (hls.js starts there itself).
    if (!parts) {
      video.addEventListener(
        "loadedmetadata",
        () => {
          if (early !== null) {
            place(early / 1000);
            started = true;
            early = null;
          } else if (native && start > 0) place(start);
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
      if (!on.current.receiver) video.pause();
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
      // Record a native seek before the socket can reconnect mid-seek.
      // The seeked event must not then send the same control again.
      if (native && on.current.active && !placing && started && localSeek(decision.session)) placing = true;
      // By the browser's own controls too, as in full screen on an iPhone.
      if (started && Math.abs(position() - placed) >= 1_000) sought = true;
      loadedTo = bufferedEnd(video) ?? 0;
      measurer.interrupted();
    };
    const seeked = () => {
      if (video.seeking) return;
      video.style.opacity = "";
      // Only native controls can seek outside our controls. hls.js
      // also moves currentTime to recover from gaps in a local buffer.
      if (native && on.current.active && !placing && started) {
        if (on.current.receiver)
          void on.current.receiver.control({ action: "seek", position_ms: Math.round(position()) }).catch(() => {});
        else localSeek(decision.session);
      }
      placing = false;
      report(video.paused ? "paused" : "playing");
    };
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
      if (on.current.receiver && (!on.current.active || !video.ended || video.seeking)) return;
      // A part that ends goes on to the next.
      if (parts && current < parts.length - 1) {
        openPart(current + 1, 0);
        void video.play()?.catch(() => undefined);
        return;
      }
      if (on.current.receiver) {
        on.current.receiver.end(decision.session);
        return;
      }
      report("stopped");
      gone = true;
      on.current.onEnded(position(), "end");
    };
    // A stopped report releases a reservation, including the one a
    // synchronized retry needs. The socket owns that lifetime.
    const leaving = () => {
      if (!on.current.receiver || on.current.receiver.plan.attached === decision.session) report("stopped", true);
    };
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
      gone || !on.current.active || on.current.receiver
        ? null
        : { id: decision.session, position_ms: Math.round(position()) },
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
    const handle: Handle = {
      video,
      position: () => where.current(),
      seek: (ms) => seekTo.current(ms),
      report: () => localState.current(),
    };
    on.current.onActive(handle);
    video.muted = prefs.muted || prefs.level === 0;
    if (on.current.receiver) return on.current.receiver.attach(handle, decision.session, () => on.current.onMuted());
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
      autoPlay={active && !props.receiver}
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
