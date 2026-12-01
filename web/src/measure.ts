// What the player measures for Automatic quality (specs/playback.md#automatic):
// waits for data, how fast video arrives, what it downloads and the frames it
// drops, gathered between reports. The server decides what they mean; this
// only counts. Times come in, in milliseconds, so tests set them.

/** Delivery is measured over this much time, once there's this much of it. */
const DELIVERY_WINDOW_MS = 20_000;
const DELIVERY_AT_LEAST_MS = 5_000;
/** Waits a report carries at most, as the server takes. */
const WAITS_AT_MOST = 32;

export interface Wait {
  duration_ms: number;
  ahead_ms: number | null;
}

/** What a report carries besides where it is. */
export interface Measures {
  buffered_ms?: number | null;
  waits?: Wait[];
  waiting?: Wait | null;
  delivery?: number | null;
  downloaded?: { bytes: number; ms: number; count: number } | null;
  dropped_frames?: number | null;
  frames?: number | null;
}

export class Measurer {
  private waitFrom: number | null = null;
  private waitAhead: number | null = null;
  private waits: Wait[] = [];
  private fills: { at: number; end: number }[] = [];
  private delivery: number | null = null;
  private ahead: number | null = null;
  private bytes = 0;
  private ms = 0;
  private count = 0;
  private frames: { shown: number; dropped: number } | null = null;
  private framesNow: { shown: number; dropped: number } | null = null;

  /** The picture stopped for want of data while meant to play, with `ahead` ms loaded. */
  waiting(now: number, ahead: number | null): void {
    if (this.waitFrom !== null) return;
    this.waitFrom = now;
    this.waitAhead = ahead === null ? null : Math.max(0, Math.round(ahead));
  }

  /** It plays on after a wait. */
  playing(now: number): void {
    if (this.waitFrom === null) return;
    if (this.waits.length < WAITS_AT_MOST) {
      this.waits.push({ duration_ms: Math.max(0, Math.round(now - this.waitFrom)), ahead_ms: this.waitAhead });
    }
    this.waitFrom = null;
  }

  /** Whether a wait is under way. */
  get isWaiting(): boolean {
    return this.waitFrom !== null;
  }

  /** Paused, seeking or hidden: what it was measuring starts over, and a wait under way isn't one. */
  interrupted(): void {
    this.waitFrom = null;
    this.fills = [];
    this.delivery = null;
    // Frames shown and dropped while hidden or paused aren't the decoder's.
    this.frames = null;
    this.framesNow = null;
  }

  /** Where the playhead is and where what's loaded ahead of it ends, in seconds, while it plays. */
  sample(now: number, position: number, bufferedEnd: number | null): void {
    if (bufferedEnd === null || !Number.isFinite(bufferedEnd)) return;
    this.ahead = Math.max(0, Math.round((bufferedEnd - position) * 1000));
    const last = this.fills[this.fills.length - 1];
    // Loaded less than before: a seek, or the browser let some go.
    if (last && bufferedEnd < last.end - 0.5) this.fills = [];
    this.fills.push({ at: now, end: bufferedEnd });
    while (this.fills.length > 2 && now - this.fills[1]!.at >= DELIVERY_WINDOW_MS) this.fills.shift();
    const first = this.fills[0]!;
    const span = now - first.at;
    if (span >= DELIVERY_AT_LEAST_MS) this.delivery = Math.max(0, (bufferedEnd - first.end) / (span / 1000));
  }

  /** A download of `bytes` took `ms` from its first byte (an HLS segment). */
  loaded(bytes: number, ms: number): void {
    if (!(bytes > 0 && ms > 0)) return;
    this.bytes += bytes;
    this.ms += ms;
    this.count += 1;
  }

  /** The video's frame counts so far (`getVideoPlaybackQuality`). */
  framesSoFar(shown: number, dropped: number): void {
    this.framesNow = { shown, dropped };
    if (!this.frames) this.frames = { shown, dropped };
  }

  /** What it measured since the last call, for a report; the counts start over. */
  take(now: number): Measures {
    const m: Measures = {
      buffered_ms: this.ahead,
      waits: this.waits,
      waiting:
        this.waitFrom === null
          ? null
          : { duration_ms: Math.max(0, Math.round(now - this.waitFrom)), ahead_ms: this.waitAhead },
      delivery: this.delivery,
      downloaded: this.count ? { bytes: Math.round(this.bytes), ms: Math.round(this.ms), count: this.count } : null,
    };
    if (this.frames && this.framesNow && this.framesNow.shown >= this.frames.shown) {
      m.frames = this.framesNow.shown - this.frames.shown;
      m.dropped_frames = Math.max(0, this.framesNow.dropped - this.frames.dropped);
    }
    this.frames = this.framesNow;
    this.waits = [];
    this.bytes = 0;
    this.ms = 0;
    this.count = 0;
    return m;
  }
}
