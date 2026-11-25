// The player (specs/web.md#the-player), kept to what the server decides:
// it asks to play with the browser's profile, plays the address it's given
// (the file in `<video>`, or HLS, through hls.js where the browser doesn't
// play HLS itself), and reports where it is.
import { useEffect, useRef, useState } from "react";
import { Link, useLocation, useParams } from "react-router";
import { api, call, Failure } from "./api";
import { deviceId, deviceProfile } from "./profile";
import type { components } from "./schema";

type Decision = components["schemas"]["Decision"];
type State = components["schemas"]["ReportState"];

/** How often a playing player reports. */
const REPORT_EVERY_MS = 10_000;
/** How often a paused one does, so its session doesn't end. */
const PAUSED_REPORT_EVERY_MS = 30_000;
/** A stream that fails is asked for again this many times, then the failure shown. */
const RETRIES = 2;
/** Played this far past where it started, a stream's earlier failures are forgotten. */
const RECOVERED_AFTER_MS = 30_000;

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
  several_parts: "Copies of several files don't play yet.",
  no_streams: "This browser plays no streams the server converts.",
  asked_direct: "Played as it is, as asked.",
  asked_stream: "Streamed, as asked.",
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

function PlayerFor({ work }: { work: string }) {
  const title = (useLocation().state as { title?: string } | null)?.title;
  const [decision, setDecision] = useState<Decision | null>(null);
  const [error, setError] = useState<Error | null>(null);
  // Where it was when the session ended.
  const [ended, setEnded] = useState<number | null>(null);
  // Where to start the next request; none at first: the resume point.
  const [from, setFrom] = useState<{ start_ms?: number; replaces?: string }>({});
  // Streams that failed since the person last asked to play.
  const failures = useRef(0);

  useEffect(() => {
    let cancelled = false;
    setDecision(null);
    setError(null);
    setEnded(null);
    call(
      api.POST("/api/v1/play", {
        body: {
          work,
          device: deviceId(),
          profile: deviceProfile(),
          start_ms: from.start_ms ?? null,
          replaces: from.replaces ?? null,
        },
      }),
    ).then(
      (decided) => !cancelled && setDecision(decided),
      (failed: Error) => !cancelled && setError(failed),
    );
    return () => {
      cancelled = true;
    };
  }, [work, from]);

  const again = (position: number, replaces?: string) => setFrom({ start_ms: position, replaces });
  const failed = (position: number, session: string) => {
    failures.current += 1;
    if (failures.current > RETRIES) {
      setDecision(null);
      setEnded(position);
      setError(new Error("The stream keeps failing."));
    } else {
      again(position, session);
    }
  };

  return (
    <>
      <p>
        <Link to="/">Back to libraries</Link>
      </p>
      <h1>{title ?? "Playing"}</h1>
      {error && <Problem error={error} />}
      {!decision && !error && <p aria-busy="true">Starting…</p>}
      {decision && (
        <Playing
          key={decision.session}
          decision={decision}
          onEnded={setEnded}
          onRecovered={() => (failures.current = 0)}
          onFailed={(position) => failed(position, decision.session)}
        />
      )}
      {ended !== null && (
        <p>
          This playback ended.{" "}
          <button
            type="button"
            onClick={() => {
              failures.current = 0;
              again(ended);
            }}
          >
            Play again
          </button>
        </p>
      )}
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

function Problem({ error }: { error: Error }) {
  const why = error instanceof Failure && error.status === 422 ? " It can't play in this browser." : "";
  return <p role="alert">{error.message + why}</p>;
}

/** The video, and its reports to the server while it plays. */
function Playing(props: {
  decision: Decision;
  onEnded: (position: number) => void;
  onFailed: (position: number) => void;
  /** It has played on long enough that earlier failures don't count. */
  onRecovered: () => void;
}) {
  const { decision } = props;
  const ref = useRef<HTMLVideoElement>(null);
  // The latest callbacks, so a new render doesn't start the video again.
  const on = useRef(props);
  on.current = props;

  useEffect(() => {
    const video = ref.current;
    if (!video) return;
    const url = new URL(decision.url, globalThis.location.origin).href;
    const start = decision.start_ms / 1000;
    let gone = false;
    // Until it plays, the position is where it starts, not 0.
    let started = false;
    const position = () => (started ? Math.round(video.currentTime * 1000) : decision.start_ms);
    const report = (state: State, keepalive = false) => {
      if (gone) return;
      void api
        .POST("/api/v1/playback/{id}/report", {
          params: { path: { id: decision.session } },
          body: { position_ms: position(), state },
          keepalive,
        })
        .then(({ response }) => {
          if (response.status === 410 && !gone) {
            gone = true;
            on.current.onEnded(position());
          }
        })
        .catch(() => undefined);
    };

    let destroy = () => {};
    const native = decision.method === "direct" || video.canPlayType("application/vnd.apple.mpegurl") !== "";
    if (native) {
      video.src = url;
      if (start > 0) video.addEventListener("loadedmetadata", () => (video.currentTime = start), { once: true });
    } else {
      let cancelled = false;
      destroy = () => {
        cancelled = true;
      };
      void import("hls.js").then(({ default: Hls }) => {
        if (cancelled) return;
        // No worker: the page's policy runs only the server's own scripts.
        const hls = new Hls({ startPosition: start, enableWorker: false });
        hls.on(Hls.Events.ERROR, (_, data) => {
          if (data.fatal) {
            hls.destroy();
            on.current.onFailed(position());
          }
        });
        hls.loadSource(url);
        hls.attachMedia(video);
        destroy = () => hls.destroy();
      });
    }

    const playing = () => {
      started = true;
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
    const paused = () => !video.ended && report("paused");
    const seeked = () => report(video.paused ? "paused" : "playing");
    const waiting = () => report("buffering");
    const ended = () => {
      report("stopped");
      gone = true;
      on.current.onEnded(position());
    };
    const leaving = () => report("stopped", true);
    video.addEventListener("playing", playing);
    video.addEventListener("pause", paused);
    video.addEventListener("seeked", seeked);
    video.addEventListener("waiting", waiting);
    video.addEventListener("ended", ended);
    video.addEventListener("timeupdate", timeupdate);
    if (native) video.addEventListener("error", failed);
    globalThis.addEventListener("pagehide", leaving);
    let pausedFor = 0;
    const every = setInterval(() => {
      // Ended: the stop was reported, and the session is over.
      if (video.ended) return;
      if (!video.paused) {
        pausedFor = 0;
        report("playing");
        return;
      }
      pausedFor += REPORT_EVERY_MS;
      if (pausedFor >= PAUSED_REPORT_EVERY_MS) {
        pausedFor = 0;
        report("paused");
      }
    }, REPORT_EVERY_MS);
    return () => {
      clearInterval(every);
      video.removeEventListener("playing", playing);
      video.removeEventListener("pause", paused);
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

  return <video ref={ref} controls autoPlay playsInline style={{ width: "100%" }} aria-label="Player" />;
}
