// A channel's picture in a `<video>` (specs/web.md#live-tv): the raw
// MPEG-TS through mpegts.js, with Pley's rules for a live stream (a cushion
// before playing and after a stall, a new reader for a stream that starts
// over, HLS when that doesn't hold), or the transcoder's HLS through hls.js
// where the browser doesn't play HLS itself.

import { whyNotLoaded } from "../../player/notLoaded";

/** A cushion of this much buffered before the first play, in seconds. */
export const START_CUSHION_S = 2;
/** After a stall, this much. */
export const STALL_CUSHION_S = 4;
/** Either wait gives up after this long, for a channel sent slower than it plays. */
export const CUSHION_GIVES_UP_MS = 6000;
/** A picture that hasn't moved, with nothing more buffered, for this long while bytes come: the stream started over. */
export const FROZEN_FOR_MS = 8000;
/** Of those seconds, bytes came in at least this many… */
export const FROZEN_BYTES_SECONDS = 5;
/** …the last within this long. */
export const FROZEN_LAST_BYTES_MS = 1500;
/** A reader frozen again this soon after the last new one plays HLS instead. */
export const FROZEN_AGAIN_MS = 120_000;

/** What the stream tells the player. */
export interface StreamEvents {
  /** It plays, or waits for data (the spinner). */
  onWaiting: (waiting: boolean) => void;
  /** The browser refused sound without a gesture: it plays muted. */
  onMuted: () => void;
  /**
   * The raw stream froze, as a stream read again from the provider does:
   * a new reader is wanted on the same session (true), or HLS (false).
   */
  onFrozen: (again: "reader" | "hls") => void;
  /** It failed: HLS where there's one, else the player says so. */
  onFailed: (message: string) => void;
  /**
   * HLS the browser can't decode, its own recovery tried (4K H.264 some
   * browsers can't play): the player may ask for a smaller picture, else
   * it failed.
   */
  onUndecodable: (message: string) => void;
}

/** A stream playing in the video: closed when it's no longer wanted. */
export interface Stream {
  close: () => void;
  /** How far behind live it plays, in ms, where the stream knows (HLS); null for a raw stream, whose place the player keeps. */
  behind: () => number | null;
  /** Moves within what's buffered (HLS): `ms` behind live. */
  seekBehind: (ms: number) => void | Promise<void>;
}

/** Plays, muting only for a refused autoplay; a play cut short as a stream goes is nothing. */
export function playVideo(video: HTMLVideoElement, events: Pick<StreamEvents, "onMuted">) {
  let promise: Promise<void> | undefined;
  try {
    promise = video.play();
  } catch {
    return;
  }
  void promise?.catch((err: unknown) => {
    if (err instanceof DOMException && err.name === "NotAllowedError" && !video.muted) {
      video.muted = true;
      events.onMuted();
      void video.play()?.catch(() => undefined);
    }
  });
}

function bufferedEnd(video: HTMLVideoElement, ranges = video.buffered): number | null {
  if (!ranges || ranges.length === 0) return null;
  for (let i = 0; i < ranges.length; i++) {
    if (ranges.start(i) <= video.currentTime + 0.5 && ranges.end(i) >= video.currentTime) return ranges.end(i);
  }
  return ranges.end(ranges.length - 1);
}

/** The judge of a raw stream: whether its picture froze while its bytes kept coming. */
export class FreezeWatch {
  private samples: { at: number; time: number; end: number | null; bytes: boolean }[] = [];
  private lastBytes = -Infinity;
  private looksMoved = 0;
  /** The picture has moved: on two looks in a row, so a seek as it starts doesn't count. */
  moved = false;

  sample(at: number, time: number, end: number | null, bytes: boolean) {
    const last = this.samples.at(-1);
    if (last && time > last.time + 0.05) {
      this.looksMoved += 1;
      if (this.looksMoved >= 2) this.moved = true;
    } else this.looksMoved = 0;
    if (bytes) this.lastBytes = at;
    this.samples.push({ at, time, end, bytes });
    while (this.samples.length > 0 && at - this.samples[0]!.at > FROZEN_FOR_MS) this.samples.shift();
  }

  /** Nothing moved, nothing more buffered, for 8 s, while the stream kept coming. */
  frozen(at: number): boolean {
    const first = this.samples[0];
    const last = this.samples.at(-1);
    if (!first || !last || last.at - first.at < FROZEN_FOR_MS - 1000) return false;
    if (this.samples.some((s) => Math.abs(s.time - first.time) > 0.05 || s.end !== first.end)) return false;
    const seconds = this.samples.filter((s) => s.bytes).length;
    return seconds >= FROZEN_BYTES_SECONDS && at - this.lastBytes <= FROZEN_LAST_BYTES_MS;
  }

  reset() {
    this.samples = [];
  }
}

/** The code that plays it didn't come: said as a stream that fails is, unless it's `closed` by then. */
const saysNotLoaded = (events: StreamEvents, closed: () => boolean) => async () => {
  const why = await whyNotLoaded();
  if (!closed()) events.onFailed(why);
};

/** Plays a raw MPEG-TS stream through mpegts.js. `wanted` says whether the person wants it playing. */
export function playTs(
  video: HTMLVideoElement,
  url: string,
  events: StreamEvents,
  wanted: () => boolean,
  lastReader: number | null,
): Stream {
  let closed = false;
  let destroy = () => {};
  let started = false;
  const opened = performance.now();
  let stalledAt: number | null = null;
  let bytes = false;
  const watch = new FreezeWatch();
  const tick = () => {
    if (closed) return;
    const now = performance.now();
    const ranges = video.buffered;
    const end = bufferedEnd(video, ranges);
    if (!started) {
      // Counted from the start of what's buffered: a stream's first
      // picture often comes a moment after 0.
      const from = ranges && ranges.length > 0 ? ranges.start(0) : null;
      const ahead = from !== null && end !== null ? end - Math.max(from, video.currentTime) : 0;
      if (from !== null && (ahead >= START_CUSHION_S || now - opened >= CUSHION_GIVES_UP_MS)) {
        clearInterval(ticks);
        started = true;
        if (video.currentTime < from) video.currentTime = from;
        events.onWaiting(false);
        if (wanted()) playVideo(video, events);
      }
      return;
    }
    if (stalledAt !== null) {
      const ahead = end === null ? 0 : end - video.currentTime;
      if (ahead >= STALL_CUSHION_S || now - stalledAt >= CUSHION_GIVES_UP_MS) {
        clearInterval(ticks);
        stalledAt = null;
        video.playbackRate = 1;
        events.onWaiting(false);
      }
    }
  };
  const look = () => {
    if (closed) return;
    const now = performance.now();
    watch.sample(now, video.currentTime, bufferedEnd(video), bytes);
    bytes = false;
    // A tab in the background that hasn't played yet isn't judged: the
    // browser may not load its video until it's shown. Nor one paused.
    if ((!watch.moved && document.hidden) || video.paused || !wanted()) {
      watch.reset();
      return;
    }
    if (watch.frozen(now)) {
      watch.reset();
      const soon = lastReader !== null && now - lastReader < FROZEN_AGAIN_MS;
      events.onFrozen(!watch.moved || soon ? "hls" : "reader");
    }
  };
  // After a stall it waits at a rate of 0, which fires no `pause`, and
  // which mpegts.js's live catch-up leaves alone.
  const waiting = () => {
    if (!started || video.paused || stalledAt !== null) return;
    stalledAt = performance.now();
    ticks = setInterval(tick, 250);
    video.playbackRate = 0;
    events.onWaiting(true);
  };
  const playing = () => {
    if (stalledAt === null) events.onWaiting(false);
  };
  video.addEventListener("waiting", waiting);
  video.addEventListener("playing", playing);
  // Look more often for the initial two seconds. Neither check runs during steady playback.
  let ticks = setInterval(tick, 50);
  const looks = setInterval(look, 1000);
  events.onWaiting(true);
  void import("mpegts.js").then(
    ({ default: mpegts }) => {
      if (closed) return;
      const player = mpegts.createPlayer(
        { type: "mpegts", isLive: true, url: new URL(url, globalThis.location.origin).href },
        {
          // No worker: the page's policy runs only the server's own scripts.
          enableWorker: false,
          enableStashBuffer: false,
          lazyLoad: false,
          liveBufferLatencyChasing: false,
          liveSync: false,
          autoCleanupSourceBuffer: true,
        },
      );
      player.on(mpegts.Events.ERROR, (_type: string, detail: string) => {
        if (closed) return;
        events.onFailed(detail);
      });
      player.on(mpegts.Events.STATISTICS_INFO, (info: { speed?: number }) => {
        if ((info?.speed ?? 0) > 0) bytes = true;
      });
      player.attachMediaElement(video);
      player.load();
      destroy = () => {
        try {
          player.pause();
          player.unload();
          player.detachMediaElement();
          player.destroy();
        } catch {
          // Gone already.
        }
      };
    },
    saysNotLoaded(events, () => closed),
  );
  return {
    close: () => {
      closed = true;
      clearInterval(ticks);
      clearInterval(looks);
      video.removeEventListener("waiting", waiting);
      video.removeEventListener("playing", playing);
      video.playbackRate = 1;
      destroy();
      video.removeAttribute("src");
      try {
        video.load();
      } catch {
        // jsdom has no load.
      }
    },
    behind: () => null,
    seekBehind: () => {},
  };
}

/** hls.js's errors that say the browser can't take what it was given (4K H.264 it can't decode). */
const UNDECODABLE = new Set(["bufferAppendError", "bufferIncompatibleCodecsError", "manifestIncompatibleCodecsError"]);
/** `MediaError`'s codes for a picture the browser can't decode, and a source it doesn't take. */
const MEDIA_DECODE = 3;
const MEDIA_NOT_SUPPORTED = 4;
/** A media element's `readyState` with nothing loaded. */
const HAVE_NOTHING = 0;
/** Of those, the ones read from the playlist, which recovering can't mend. */
const NOT_RECOVERED = new Set(["bufferIncompatibleCodecsError", "manifestIncompatibleCodecsError"]);

/**
 * Plays the transcoder's HLS: the browser's own where it plays HLS, else
 * hls.js. `wanted` says whether the person wants it playing (not paused).
 */
export function playHls(
  video: HTMLVideoElement,
  url: string,
  events: StreamEvents,
  behindMs: number,
  wanted: () => boolean = () => true,
): Stream {
  let closed = false;
  let destroy = () => {};
  let edge: () => number | null = () => {
    const ranges = video.seekable;
    return ranges && ranges.length > 0 ? ranges.end(ranges.length - 1) : null;
  };
  const href = new URL(url, globalThis.location.origin).href;
  // hls.js wherever Media Source is: a browser's own HLS (Chrome's now)
  // may give a live stream no seekable range, and the pause buffer needs
  // one. Its own only without (an iPhone's Safari, which gives one).
  const mse = "MediaSource" in globalThis || "ManagedMediaSource" in globalThis;
  const native = !mse && video.canPlayType("application/vnd.apple.mpegurl") !== "";
  const waiting = () => events.onWaiting(true);
  const playing = () => events.onWaiting(false);
  // The browser's own HLS (an older iPhone's Safari, without Media Source)
  // says a picture it can't decode as a decode error, or as a source it
  // doesn't take: the player may ask for a smaller one, as hls.js's buffer
  // errors do. Safari says a playlist that didn't load as a source it
  // doesn't take too: before anything played, the playlist is asked for
  // again, and only one that loads is taken for a codec it can't play.
  // Its words, where it gives any.
  const failed = () => {
    if (closed) return;
    const error = video.error;
    const message = error?.message ?? "";
    if (!native || (error?.code !== MEDIA_DECODE && error?.code !== MEDIA_NOT_SUPPORTED)) {
      events.onFailed(message);
      return;
    }
    if (error.code === MEDIA_DECODE || video.readyState > HAVE_NOTHING) {
      events.onUndecodable(message);
      return;
    }
    void fetch(href, { cache: "no-store" })
      .then((answer) => answer.ok)
      .catch(() => false)
      .then((loads) => {
        if (closed) return;
        if (loads) events.onUndecodable(message);
        else events.onFailed(message);
      });
  };
  video.addEventListener("waiting", waiting);
  video.addEventListener("playing", playing);
  const seekBehind = (ms: number) => {
    const end = edge();
    if (end === null) return;
    const start = video.seekable.length > 0 ? video.seekable.start(0) : 0;
    video.currentTime = Math.max(start, end - ms / 1000);
  };
  if (native) {
    video.addEventListener("error", failed);
    video.src = href;
    if (behindMs > 0) video.addEventListener("loadedmetadata", () => !closed && seekBehind(behindMs), { once: true });
    if (wanted()) playVideo(video, events);
  } else {
    void import("hls.js").then(
      ({ default: Hls }) => {
        if (closed) return;
        const hls = new Hls({ enableWorker: false, liveDurationInfinity: true });
        edge = () =>
          hls.liveSyncPosition ?? (video.seekable.length > 0 ? video.seekable.end(video.seekable.length - 1) : null);
        let recovered = false;
        hls.on(Hls.Events.ERROR, (_, data) => {
          if (!data.fatal || closed) return;
          // A media error is recovered once; the recovery leaves the video
          // paused without a `pause`, so it's played again.
          if (data.type === Hls.ErrorTypes.MEDIA_ERROR && !recovered && !NOT_RECOVERED.has(data.details)) {
            recovered = true;
            hls.recoverMediaError();
            if (wanted()) playVideo(video, events);
            return;
          }
          hls.destroy();
          if (data.type === Hls.ErrorTypes.MEDIA_ERROR && UNDECODABLE.has(data.details))
            events.onUndecodable(data.details);
          else events.onFailed(data.details);
        });
        hls.on(Hls.Events.MANIFEST_PARSED, () => {
          if (behindMs > 0) seekBehind(behindMs);
          if (wanted()) playVideo(video, events);
        });
        hls.loadSource(href);
        hls.attachMedia(video);
        destroy = () => hls.destroy();
      },
      saysNotLoaded(events, () => closed),
    );
  }
  return {
    close: () => {
      closed = true;
      video.removeEventListener("waiting", waiting);
      video.removeEventListener("playing", playing);
      video.removeEventListener("error", failed);
      destroy();
      video.removeAttribute("src");
      try {
        video.load();
      } catch {
        // jsdom has no load.
      }
    },
    behind: () => {
      const end = edge();
      return end === null ? null : Math.max(0, (end - video.currentTime) * 1000);
    },
    seekBehind,
  };
}
