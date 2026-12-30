// One ticket, on the connection that received it. Only the server changes
// the timeline. Neither a media event nor a clock refresh creates a revision.
import { api, call } from "../api";
import { forNow } from "../askedAs";
import type { components } from "../schema";
import type { Handle } from "./media";
import { followClock } from "./serverClock";

type Plan = components["schemas"]["SyncPlan"];
export type Instruction = Plan & { ticket: string; work: string };
type Reading = components["schemas"]["SyncReading"];
type Control = components["schemas"]["Control"];

export const controlSession = (id: string, body: Control) =>
  call(api.POST("/api/v1/playback/synchronized-sessions/{id}", { params: { path: { id } }, body }));

export class Receiver {
  private offset: number | null = null;
  private readonly stopClock: () => void;
  private readonly heartbeat: ReturnType<typeof setInterval>;
  private schedule?: ReturnType<typeof setTimeout>;
  private media?: Handle;
  private detach?: () => void;
  private playback?: string;
  private last = -1;
  private delay = 0;
  private loading?: number;
  private retryReport?: ReturnType<typeof setTimeout>;
  private requested: number | null = null;
  private running = false;
  private waiting = false;
  private finished = false;
  private failed = false;
  private blocked = false;
  private closed = false;
  private muted?: () => void;
  private readonly began = performance.now();
  private readonly release = forNow((id: string) => {
    void api
      .POST("/api/v1/playback/{id}/report", {
        params: { path: { id } },
        body: { state: "stopped", position_ms: 0 },
        keepalive: true,
      })
      .catch(() => {});
  });
  private displaced = false;
  private reserved?: string;

  /** The server binds the ticket before the replacement can play. If
   * local playback took over during the request, release only that id. */
  reservedStream(id: string) {
    if (this.displaced) this.release(id);
    this.reserved = id;
  }

  abandon() {
    if (this.closed) return;
    this.displaced = true;
    if (this.reserved) this.release(this.reserved);
    this.close();
  }

  constructor(
    public plan: Instruction,
    readonly device: string,
    private send: (reading: Reading) => void,
    private started: () => void,
    clock = followClock,
  ) {
    this.stopClock = clock((offset) => {
      this.offset = offset;
      if (!this.running && this.requested === null) this.scheduleStart();
      this.report();
    });
    this.heartbeat = setInterval(() => this.report(), 1000);
  }

  get active() {
    return !this.closed && !this.failed;
  }

  update(plan: Instruction) {
    if (this.closed || plan.revision < this.plan.revision) return;
    const changed = plan.revision !== this.plan.revision;
    this.plan = plan;
    if (changed) this.prepare();
    else this.rate();
  }

  // Attach only once the stream takes over. A detached element can still
  // settle a play promise, or deliver an error from its last source.
  attach(handle: Handle, playback: string, muted: () => void) {
    if (!this.active) return;
    this.detach?.();
    this.media = handle;
    this.last = -1;
    this.playback = playback;
    this.muted = muted;
    const { video } = handle;
    const events = {
      canplay: () => {
        if (video.seeking) return;
        this.waiting = false;
        if (this.requested === null && !this.running) this.scheduleStart();
        this.report();
      },
      seeked: () => {
        if (!this.running && this.requested === null) this.scheduleStart();
        this.report();
      },
      playing: () => {
        if (video.paused || video.seeking || this.plan.mode !== "play" || this.requested === null) {
          if (this.requested === null) video.pause();
          return;
        }
        if (!this.running) this.delay = Math.min(500, Math.round(performance.now() - this.requested));
        this.running = true;
        this.waiting = false;
        this.report();
      },
      waiting: () => {
        if (!this.running || video.seeking || video.paused) return;
        this.waiting = true;
        this.report();
      },
      pause: () => {
        if (this.running && video.paused && !video.ended && !video.error && video.readyState > 0) {
          this.running = false;
          this.requested = null;
          void this.control({ action: "pause" }).catch(() => this.scheduleStart());
        }
      },
      play: () => {
        if (this.requested !== null || video.paused) return;
        video.pause();
        if (this.plan.mode === "pause") void this.control({ action: "resume" }).catch(() => {});
      },
      ratechange: () => this.rate(),
    };
    for (const [name, listener] of Object.entries(events)) video.addEventListener(name, listener);
    this.detach = () => {
      for (const [name, listener] of Object.entries(events)) video.removeEventListener(name, listener);
      clearTimeout(this.schedule);
      clearTimeout(this.retryReport);
      this.media = undefined;
      this.detach = undefined;
      video.pause();
      video.playbackRate = 1;
    };
    this.prepare();
    return () => {
      if (this.media === handle) this.detach?.();
    };
  }

  private rate() {
    if (!this.media) return;
    const { video } = this.media;
    const rate = this.plan.rate_per_mille / 1000;
    if (Math.round(video.playbackRate * 1000) !== this.plan.rate_per_mille) video.playbackRate = rate;
  }

  private prepare() {
    clearTimeout(this.schedule);
    clearTimeout(this.retryReport);
    this.running = this.waiting = this.finished = this.blocked = false;
    this.requested = null;
    this.last = -1;
    if (!this.media || !this.active) return;
    this.media.video.pause();
    this.rate();
    const { position_ms, at_ms, mode } = this.plan;
    const late = mode === "play" && this.offset !== null ? Math.max(0, this.now() - at_ms) : 0;
    this.place(position_ms + late);
    this.scheduleStart();
    this.report();
  }

  private place(position: number) {
    if (this.media && Math.abs(this.media.position() - position) > 1) this.media.seek(position);
  }

  private now() {
    return Math.round(performance.now() + (this.offset ?? 0));
  }

  private scheduleStart() {
    clearTimeout(this.schedule);
    if (
      !this.active ||
      !this.media ||
      this.offset === null ||
      this.plan.mode !== "play" ||
      this.blocked ||
      this.finished
    )
      return;
    const wait = this.plan.at_ms - this.now() - this.delay;
    if (wait > 0) this.schedule = setTimeout(() => this.scheduleStart(), wait);
    else this.start();
  }

  private start() {
    if (!this.media || this.requested !== null) return;
    const { video } = this.media;
    if (video.readyState < HTMLMediaElement.HAVE_FUTURE_DATA || video.seeking) return;
    const { revision, position_ms, at_ms } = this.plan;
    const late = this.now() + this.delay - at_ms;
    if (late > 10) this.place(position_ms + late);
    this.requested = performance.now();
    const attempt = async () => {
      try {
        await video.play();
      } catch (error) {
        if (video !== this.media?.video || this.plan.revision !== revision || this.requested === null) return;
        if (error instanceof DOMException && error.name === "NotAllowedError") {
          if (!video.muted) {
            video.muted = true;
            this.muted?.();
            return void attempt();
          }
          this.blocked = true;
          this.requested = null;
          return;
        }
        this.fail();
      }
    };
    void attempt();
  }

  control(action: Control) {
    if (!this.active) return Promise.resolve();
    // A local gesture may lift the browser's refusal. It may never
    // start a paused group ahead of its next plan.
    if (action.action === "resume" && this.blocked) {
      this.blocked = false;
      this.scheduleStart();
      return Promise.resolve();
    }
    return controlSession(this.plan.session, action);
  }

  end(playback: string) {
    if (!this.running || playback !== this.playback) return;
    this.finished = true;
    this.report();
  }

  fail(playback = this.playback) {
    this.playback = playback;
    this.failed = true;
    this.detach?.();
    this.report();
  }

  private report() {
    if (this.closed || this.offset === null || (!this.media && !this.failed)) return;
    const at_ms = this.now();
    // Media events can share a millisecond. Sample again once the server
    // can distinguish them, especially for the first playing or last ended.
    if (at_ms <= this.last) {
      clearTimeout(this.retryReport);
      this.retryReport = setTimeout(() => this.report(), Math.max(2, this.last - at_ms + 1));
      return;
    }
    const { session, ticket, revision, mode } = this.plan;
    const video = this.media?.video;
    const ready = video && !video.seeking && video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA;
    const started = mode === "play" && at_ms >= this.plan.at_ms;
    if (mode === "play" && !started && !this.failed) {
      if (this.running) {
        clearTimeout(this.retryReport);
        this.retryReport = setTimeout(() => this.report(), this.plan.at_ms - at_ms);
      }
      return;
    }
    const state = this.failed
      ? "failed"
      : this.finished
        ? "ended"
        : !ready || this.waiting || this.blocked
          ? "buffering"
          : this.running && !video.paused
            ? "playing"
            : "ready";
    if (state === "ready") this.loading ??= Math.min(4900, Math.round(performance.now() - this.began));
    this.last = at_ms;
    this.send({
      session,
      ticket,
      revision,
      playback: this.playback,
      state,
      at_ms,
      position_ms: Math.max(0, Math.round(this.media?.position() ?? this.plan.position_ms)),
      rate_per_mille: Math.round((video?.playbackRate ?? 1) * 1000),
      delay_ms: state === "ready" ? Math.max(this.delay, this.loading ?? 0) : undefined,
    });
    if (state === "playing") this.started();
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.detach?.();
    clearInterval(this.heartbeat);
    clearTimeout(this.schedule);
    clearTimeout(this.retryReport);
    this.stopClock();
  }
}
