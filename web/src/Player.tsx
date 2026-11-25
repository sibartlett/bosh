// The player (specs/web.md#the-player), kept to what the server decides:
// it asks to play with the browser's profile, plays the address it's given
// (the file in `<video>`, or HLS, through hls.js where the browser doesn't
// play HLS itself), and reports where it is and what it measures. The
// quality is the server's too (specs/playback.md#quality): the menu lists
// what the copy offers, and in Automatic a report's answer may name another
// quality. Either way the next stream is made ready beside the one playing,
// which plays on until the new one can take over from where it got to.
// Subtitles are the server's choice too (specs/playback.md#subtitles): the
// menu lists the copy's tracks, a pick is a new stream as a quality is,
// and text comes beside the stream as WebVTT, shown by the browser. A copy
// of several parts played as it is plays its files one after the other, in
// one timeline (specs/playback.md#streams); streamed, the server joins them.
import { useEffect, useRef, useState } from "react";
import { Link, useLocation, useNavigate, useParams } from "react-router";
import { api, call, Failure } from "./api";
import { Measurer } from "./measure";
import { cuesOfPart, partAt, playsParts, type Part } from "./parts";
import { deviceId, deviceProfile } from "./profile";
import { qualityLabel, type QualityName } from "./quality";
import type { components } from "./schema";
import { AGAIN_EVERY_MS, addCues, fetchSubtitles, parseCues, subtitleLabel, type Shown } from "./subtitles";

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
/** A stream that fails is asked for again this many times, then the failure shown. */
const RETRIES = 2;
/** Played this far past where it started, a stream's earlier failures are forgotten. */
const RECOVERED_AFTER_MS = 30_000;
/** Subtitles that fail to come are asked for this many times more. */
const SUBTITLE_RETRIES = 3;

/** The server's reasons, in words. */
const reasons: Record<string, string> = {
  container: "This browser doesn't open the file's format.",
  video_codec: "This browser doesn't play the video's codec.",
  video_profile: "This browser doesn't play the video's profile.",
  video_size: "The video is larger than this browser plays.",
  frame_rate: "The video's frame rate is higher than this browser plays.",
  bit_depth: "This browser doesn't play the video's bit depth.",
  video_level: "This browser doesn't play the video's level.",
  video_bitrate: "The video's bitrate is higher than this browser plays.",
  dynamic_range: "This screen doesn't show the video's HDR, so it's converted to SDR.",
  audio_codec: "This browser doesn't play the audio's codec.",
  audio_track: "The audio chosen isn't the file's first, and this browser doesn't switch tracks.",
  not_probed: "The file hasn't been read yet.",
  several_parts: "It's in several files, joined into one stream.",
  no_streams: "This browser plays no streams the server converts.",
  asked_direct: "Played as it is, as asked.",
  asked_stream: "Streamed, as asked.",
  quality: "A lower quality was chosen.",
  lowered_network: "Lowered for your connection.",
  lowered_device: "Lowered for this device.",
  subtitle_pictures: "The subtitles are pictures and are drawn into the video.",
  subtitle_format: "This browser doesn't show the subtitles' format, so they're drawn into the video.",
  subtitles_left_out: "The subtitles chosen can't be shown here.",
};

const methods: Record<Decision["method"], string> = {
  direct: "Plays as it is.",
  remux: "Streams the file's video and audio as they are.",
  audio: "Streams the video as it is, with the audio converted.",
  transcode: "Streams the video converted.",
};

export function PlayerPage() {
  const { work } = useParams();
  // Another work starts afresh: none of this one's position or failures.
  return work ? <PlayerFor key={work} work={work} /> : null;
}

/** A play request: from where, replacing which session, at what quality, with which audio and subtitles (null: none), of which copy, and whether to make it ready beside the one playing. */
interface Ask {
  start_ms?: number;
  replaces?: string;
  quality?: QualityName;
  audio?: number;
  subtitles?: number | null;
  copy?: string;
  beside?: boolean;
}

/** What the page that opened the player chose (`PlayChoice`): its title, and where, which copy and which tracks to play. */
interface Opened {
  title?: string;
  start_ms?: number;
  copy?: string;
  audio?: number;
  subtitles?: number | null;
}

/** The first request: what the page chose, or the resume point at the quality chosen on this device. */
function firstAsk(opened: Opened | null): Ask {
  if (!opened) return {};
  const ask: Ask = {};
  if (typeof opened.start_ms === "number") ask.start_ms = opened.start_ms;
  if (typeof opened.copy === "string") ask.copy = opened.copy;
  if (typeof opened.audio === "number") ask.audio = opened.audio;
  if (typeof opened.subtitles === "number" || opened.subtitles === null) ask.subtitles = opened.subtitles;
  return ask;
}

function PlayerFor({ work }: { work: string }) {
  const location = useLocation();
  const navigate = useNavigate();
  // What the page chose counts for the first request only: a reload, or
  // coming Back here, plays from the resume point again.
  const [opened] = useState(() => location.state as Opened | null);
  const title = opened?.title;
  useEffect(() => {
    if (opened && Object.keys(opened).some((key) => key !== "title")) {
      navigate(location.pathname + location.search, { replace: true, state: opened.title ? { title: opened.title } : null });
    }
    // Once, as the player opens.
  }, []);
  const [decision, setDecision] = useState<Decision | null>(null);
  // A stream being made ready to take over from `decision`.
  const [next, setNext] = useState<Decision | null>(null);
  const [error, setError] = useState<Error | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // Where it was when the session ended.
  const [ended, setEnded] = useState<number | null>(null);
  // The next request: at first what the page chose, else the resume point
  // at the quality chosen on this device.
  const [ask, setAsk] = useState<Ask>(() => firstAsk(opened));
  // The audio the person chose, of the copy it's in: asked for again while that copy plays.
  const audioPicked = useRef<{ track: number; copy: string } | undefined>(
    opened && typeof opened.audio === "number" && typeof opened.copy === "string" ? { track: opened.audio, copy: opened.copy } : undefined,
  );
  // Streams that failed since the person last asked to play.
  const failures = useRef(0);
  // Where the stream playing now is, in ms; and where the next one takes over.
  const position = useRef<() => number>(() => 0);
  const [handoff, setHandoff] = useState<number | null>(null);
  // The stream playing replaced another outright (a retry): it carries on muted where sound is refused.
  const [replaced, setReplaced] = useState(false);
  // A change of stream under way: others wait for it.
  const changing = useRef(false);
  // The subtitles the person picked here (track null: Off) and the copy
  // they're of, once the server took them: asked for again when the same
  // copy plays at another quality, so the same track plays rather than one
  // like it. A track is a copy's own: another copy gets the choice kept.
  const picked = useRef<{ track: number | null; copy: string } | undefined>(undefined);

  useEffect(() => {
    let cancelled = false;
    if (!ask.beside) {
      setDecision(null);
      setNext(null);
      setError(null);
      setEnded(null);
      setHandoff(null);
    }
    call(
      api.POST("/api/v1/play", {
        body: {
          work,
          device: deviceId(),
          profile: deviceProfile(),
          start_ms: ask.start_ms ?? null,
          replaces: ask.replaces ?? null,
          keep_previous: !!ask.beside,
          quality: ask.quality ?? null,
          copy: ask.copy ?? null,
          audio: ask.audio ?? null,
          // Left out, the subtitles chosen before; null, none.
          ...(ask.subtitles === undefined ? {} : { subtitles: ask.subtitles }),
        },
      }),
    ).then(
      (decided) => {
        if (cancelled) return;
        // Kept only as shown: subtitles left out aren't asked for again.
        if (ask.subtitles !== undefined)
          picked.current = (decided.subtitles?.track ?? null) === ask.subtitles ? { track: ask.subtitles, copy: decided.copy } : undefined;
        if (ask.beside) setNext(decided);
        else {
          changing.current = false;
          setReplaced(!!ask.replaces);
          setDecision(decided);
        }
      },
      (failed: Error) => {
        if (cancelled) return;
        changing.current = false;
        // The one playing plays on.
        if (ask.beside) setNotice(`That can't change now: ${failed.message}`);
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
  const failed = (position: number, session: string) => {
    failures.current += 1;
    if (failures.current > RETRIES) {
      setDecision(null);
      setNext(null);
      endedOn.current = null;
      setEnded(position);
      setError(new Error("The stream keeps failing."));
    } else {
      again(position, session);
    }
  };

  /** Plays at another quality or with other subtitles from where it is, the new stream made ready beside this one. */
  const change = (to: { quality?: QualityName; subtitles?: number | null }) => {
    if (!decision || changing.current) return;
    changing.current = true;
    setNotice(null);
    // The same copy: a quality or subtitles change the stream, not what's played.
    const kept = picked.current?.copy === decision.copy ? { subtitles: picked.current.track } : {};
    const audio = audioPicked.current?.copy === decision.copy ? { audio: audioPicked.current.track } : {};
    setAsk({ start_ms: position.current(), replaces: decision.session, ...kept, ...audio, ...to, copy: decision.copy, beside: true });
  };
  const changeTo = (quality: QualityName) => change({ quality });
  const changeSubtitles = (subtitles: number | null) => change({ subtitles });

  /** Automatic stepped: play again at `auto`, which carries the step on. */
  const stepped = (change: Change) => {
    if (!decision || changing.current) return;
    changeTo("auto");
    if (change.reason) setNotice(`Quality lowered to ${qualityLabel(change.quality, decision.quality.offered)}.`);
  };

  /** The next stream is ready: it takes over from where this one got to. */
  const ready = () => {
    if (!next) return;
    setHandoff(position.current());
    setDecision(next);
    setNext(null);
    changing.current = false;
  };

  /** The next stream didn't get ready: it's asked for again, at the quality it was asked at, replacing this one outright. */
  const notReady = () => {
    if (!decision) return;
    setNext(null);
    setAsk({
      start_ms: position.current(),
      replaces: decision.session,
      quality: ask.quality,
      audio: ask.audio,
      subtitles: ask.subtitles,
      copy: ask.copy,
    });
  };

  const playing = [decision, next].filter((d): d is Decision => d !== null);

  return (
    <>
      <p>
        <Link className="back" to={`/works/${work}`}>
          {title ? (
            <>
              Back to <bdi>{title}</bdi>
            </>
          ) : (
            "Back"
          )}
        </Link>
      </p>
      <h1>{title ?? "Playing"}</h1>
      {error && <Problem error={error} />}
      {!decision && !error && <p aria-busy="true">Starting…</p>}
      <div style={{ position: "relative" }}>
        {playing.map((d) => {
          const active = d === decision;
          return (
            <Playing
              key={d.session}
              decision={d}
              active={active}
              handoff={active ? handoff : null}
              takesOver={active && (handoff !== null || replaced)}
              position={position}
              onEnded={(at) => {
                endedOn.current = d.copy;
                setEnded(at);
              }}
              onRecovered={() => (failures.current = 0)}
              onFailed={(at) => (active ? failed(at, d.session) : notReady())}
              onChange={stepped}
              onReady={ready}
              onMuted={() => setNotice("The sound was turned off to play on: turn it on in the player.")}
            />
          );
        })}
      </div>
      <p role="status">{notice}</p>
      {ended !== null && (
        <p>
          This playback ended.{" "}
          <button
            type="button"
            onClick={() => {
              failures.current = 0;
              again(ended, undefined, endedOn.current);
            }}
          >
            Play again
          </button>
        </p>
      )}
      {decision && <QualityMenu decision={decision} changing={next !== null} onChoose={changeTo} />}
      {decision && <SubtitleMenu decision={decision} changing={next !== null} onChoose={changeSubtitles} />}
      {decision && (
        <section aria-label="How it plays">
          <p>{methods[decision.method]}</p>
          {decision.reasons.length > 0 && (
            <ul>
              {decision.reasons.map((reason) => (
                <li key={reason}>{reasons[reason] ?? reason}</li>
              ))}
            </ul>
          )}
        </section>
      )}
    </>
  );
}

/** The Quality menu: the Original, Automatic and what the copy offers, as the server lists them. */
function QualityMenu(props: { decision: Decision; changing: boolean; onChoose: (quality: QualityName) => void }) {
  const { quality, original_only } = props.decision;
  const playing = quality.playing === "original" ? "Original" : qualityLabel(quality.playing, quality.offered);
  return (
    <label>
      Quality
      <select
        value={original_only ? "original" : quality.chosen}
        disabled={props.changing}
        onChange={(event) => props.onChoose(event.target.value as QualityName)}
      >
        <option value="original">Original</option>
        {!original_only && <option value="auto">{quality.chosen === "auto" ? `Automatic · ${playing}` : "Automatic"}</option>}
        {!original_only &&
          quality.offered.map((o) => (
            <option key={o.id} value={o.id}>
              {qualityLabel(o.id, quality.offered)}
            </option>
          ))}
      </select>
    </label>
  );
}

/** The Subtitles menu: Off and the copy's tracks, as the server lists them. */
function SubtitleMenu(props: { decision: Decision; changing: boolean; onChoose: (track: number | null) => void }) {
  const { subtitle_tracks: tracks, subtitles } = props.decision;
  if (tracks.length === 0) return null;
  return (
    <label>
      Subtitles
      <select
        value={subtitles ? String(subtitles.track) : "off"}
        disabled={props.changing}
        onChange={(event) => props.onChoose(event.target.value === "off" ? null : Number(event.target.value))}
      >
        <option value="off">Off</option>
        {tracks.map((track) => (
          <option key={track.id} value={String(track.id)}>
            {subtitleLabel(track)}
          </option>
        ))}
      </select>
    </label>
  );
}

/**
 * Subtitles beside the stream, as cues of one text track of `video`'s:
 * fetched again while the server is still reading them, the cues read
 * since added as they come. Not before `ready`: hls.js clears the
 * video's text tracks as it attaches.
 */
function useBesideSubtitles(video: { current: HTMLVideoElement | null }, url: string | null, ready: boolean, part: Part | null) {
  // A part of several, played as it is: its own cues, at its own times.
  const partStart = part?.start_ms ?? null;
  const partLength = part?.duration_ms ?? null;
  useEffect(() => {
    const media = video.current;
    if (!url || !ready || !media || typeof media.addTextTrack !== "function" || typeof VTTCue === "undefined") return;
    const track = media.addTextTrack("subtitles", "Subtitles");
    track.mode = "showing";
    const shown: Shown<VTTCue> = new Map();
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
          addCues(track, shown, own, (cue) => new VTTCue(cue.start, cue.end, cue.text));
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
      track.mode = "disabled";
    };
  }, [video, url, ready, partStart, partLength]);
}

function Problem({ error }: { error: Error }) {
  const why = error instanceof Failure && error.status === 422 ? " It can't play in this browser." : "";
  return <p role="alert">{error.message + why}</p>;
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
  /** It takes over from another stream mid-watch, rather than starting the page's first. */
  takesOver: boolean;
  /** Set, while active, to where it is. */
  position: { current: () => number };
  onEnded: (position: number) => void;
  onFailed: (position: number) => void;
  /** It has played on long enough that earlier failures don't count. */
  onRecovered: () => void;
  /** Automatic stepped. */
  onChange: (change: Change) => void;
  /** Made ready beside the one playing, it can play now. */
  onReady: () => void;
  /** The browser wouldn't play it with sound on taking over: it plays muted. */
  onMuted: () => void;
}) {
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
  );
  // Moves the playhead to a time in the copy, in ms: into another part where it's there.
  const seekTo = useRef<(ms: number) => void>(() => {});
  // Where it is, in ms, as the stream's own effect works it out.
  const where = useRef<() => number>(() => decision.start_ms);
  // The latest callbacks and props, so a new render doesn't start the video again.
  const on = useRef(props);
  on.current = props;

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
    const partStart = () => (parts ? (parts[current]?.start_ms ?? 0) : 0);
    const position = () =>
      started ? partStart() + (pending ?? Math.round(video.currentTime * 1000)) : decision.start_ms;
    where.current = position;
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
    seekTo.current = (ms: number) => {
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
    const report = (state: State, keepalive = false) => {
      if (gone || !on.current.active) return;
      const measures = (state === "playing" || state === "buffering") && shown() ? measurer.take(performance.now()) : {};
      void api
        .POST("/api/v1/playback/{id}/report", {
          params: { path: { id: decision.session } },
          body: { position_ms: position(), state, ...measures },
          keepalive,
        })
        .then(({ data, response }) => {
          if (response.status === 410 && !gone) {
            gone = true;
            on.current.onEnded(position());
          } else if (data?.change && !gone && on.current.active) {
            on.current.onChange(data.change);
          }
        })
        .catch(() => undefined);
    };

    let destroy = () => {};
    const native = decision.method === "direct" || video.canPlayType("application/vnd.apple.mpegurl") !== "";
    if (parts) {
      const at = partAt(parts, decision.start_ms);
      openPart(at.index, at.offset);
      setTracksReady(true);
    } else if (native) {
      video.src = url;
      setTracksReady(true);
      if (start > 0) video.addEventListener("loadedmetadata", () => (video.currentTime = start), { once: true });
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
            hls.destroy();
            on.current.onFailed(position());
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

    // Made ready beside another: say when it can play, or that it didn't get there.
    let readyBy: ReturnType<typeof setTimeout> | undefined;
    const canPlay = () => {
      if (on.current.active) return;
      clearTimeout(readyBy);
      on.current.onReady();
    };
    if (!on.current.active) readyBy = setTimeout(() => !on.current.active && on.current.onFailed(position()), READY_WITHIN_MS);

    const playing = () => {
      started = true;
      measurer.playing(performance.now());
      report("playing");
    };
    let recovered = false;
    const timeupdate = () => {
      if (!recovered && started && position() - decision.start_ms >= RECOVERED_AFTER_MS) {
        recovered = true;
        on.current.onRecovered();
      }
    };
    // A browser playing HLS itself says a stream failed here.
    const failed = () => {
      if (gone) return;
      gone = true;
      on.current.onFailed(position());
    };
    const paused = () => {
      measurer.interrupted();
      if (!video.ended) report("paused");
    };
    const seeking = () => measurer.interrupted();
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
      on.current.onEnded(position());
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
    if (native) video.addEventListener("error", failed);
    globalThis.addEventListener("pagehide", leaving);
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
      video.removeEventListener("error", failed);
      globalThis.removeEventListener("pagehide", leaving);
      leaving();
      gone = true;
      destroy();
      video.removeAttribute("src");
      video.load();
    };
  }, [decision]);

  // Taking over: from where the one before got to, with sound.
  useEffect(() => {
    const video = ref.current;
    if (!video || !active) return;
    on.current.position.current = () => where.current();
    if (props.handoff !== null && Math.abs(where.current() - props.handoff) > 250) {
      seekTo.current(props.handoff);
    }
    // A browser that won't play sound without a gesture (Safari) plays it
    // muted rather than stop; failing that, it shows its own play button.
    const muted = () => {
      video.muted = true;
      on.current.onMuted();
      void video.play()?.catch(() => undefined);
    };
    video.muted = false;
    try {
      void video.play()?.catch((err: unknown) => {
        // Only in taking over: a first stream refused waits for the play button.
        if (props.takesOver && err instanceof DOMException && err.name === "NotAllowedError") muted();
      });
    } catch {
      // An old browser's play() returns nothing and throws nothing on refusal.
    }
    // Only on taking over, not each time the handoff point changes.
  }, [active]);

  return (
    <>
      <video
        ref={ref}
        controls={active}
        autoPlay={active}
        muted={!active}
        playsInline
        preload="auto"
        style={active ? { width: "100%" } : { position: "absolute", inset: 0, width: "100%", opacity: 0, pointerEvents: "none" }}
        aria-label={active ? "Player" : undefined}
        aria-hidden={!active}
      />
      {list && active && (
        <p>
          Part {part + 1} of {decision.parts.length}
        </p>
      )}
    </>
  );
}
