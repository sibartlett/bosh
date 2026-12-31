// One ticket, on the connection that received it. Only the server changes
// the timeline. Neither a media event nor a clock refresh creates a revision.
import { controlSession } from "../remote/controlSession";
import { api, Failure } from "../api";
import { forNow } from "../askedAs";
import type { components } from "../schema";
import type { Volume } from "./prefs";
import type { Handle } from "./media";
import { timingFor, type Delay } from "./receiverTiming";
import { followClock } from "./serverClock";

type Plan = components["schemas"]["SyncPlan"];
export type Instruction = Plan & { ticket: string; work: string };
type Reading = components["schemas"]["SyncReading"];
type Control = components["schemas"]["Control"];

export class Receiver {
  private offset: number | null = null;
  private readonly stopClock: () => void;
  private readonly heartbeat: ReturnType<typeof setInterval>;
  private schedule?: ReturnType<typeof setTimeout>;
  private media?: Handle;
  private detach?: (preserve?: boolean) => void;
  private playback?: string;
  private last = -1;
  private readonly timing: ReturnType<typeof timingFor>;
  private startDelay: Delay;
  private settling = false;
  private observation?: ReturnType<typeof setInterval>;
  private correction?: ReturnType<typeof setInterval>;
  private played = false;
  private loading?: number;
  private interrupted = false;
  private readonly listeners = new Set<() => void>();
  private seeking?: Promise<void>;
  private transport = 0;
  private target?: { position: number; until: number; sent: boolean };
  // Explicit local sound choices survive a ticket renewal without storage.
  volume?: Volume;
  staged = false;
  // Preserve the ordinary page's reload behavior across queue advances.
  original = false;

  // The video is paused during preparation even when the next action
  // should pause the shared timeline.
  paused = () => this.blocked || this.plan.mode === "pause";
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  private changed() {
    for (const listener of this.listeners) listener();
  }

  seekFrom(position: number) {
    return this.target && performance.now() < this.target.until ? this.target.position : position;
  }

  private retryReport?: ReturnType<typeof setTimeout>;
  private requested = false;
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
    this.timing = timingFor(device);
    this.startDelay = this.timing.startup;
    this.original = !!plan.attached;
    // An attached stream already loaded before this receiver began timing it.
    if (plan.attached) this.loading = 0;
    this.stopClock = clock(
      (offset) => {
        this.offset = offset;
        this.scheduleStart();
        this.report();
      },
      (ms) => this.timing.network.record(ms),
    );
    this.heartbeat = setInterval(() => this.report(), 1000);
  }

  get active() {
    return !this.closed && !this.failed;
  }

  update(plan: Instruction) {
    if (this.closed || plan.revision < this.plan.revision) return;
    const changed = plan.revision !== this.plan.revision;
    if (changed && this.played && (plan.mode !== "play" || this.plan.mode === "play")) {
      this.startDelay =
        plan.mode === "pause" || (this.plan.mode === "pause" && plan.position_ms === this.plan.position_ms)
          ? this.timing.resume
          : this.timing.seek;
    }
    this.plan = plan;
    if (changed) {
      if (this.target?.sent && plan.position_ms === this.target.position) this.target = undefined;
      this.prepare();
      this.changed();
    } else this.rate();
  }

  // Attach only once the stream takes over. A detached element can still
  // settle a play promise, or deliver an error from its last source.
  attach(handle: Handle, playback: string, muted: () => void, keepPlaying = false) {
    if (!this.active) return;
    this.detach?.();
    this.played = keepPlaying;
    this.startDelay = this.timing.startup;
    this.media = handle;
    this.playback = playback;
    this.muted = muted;
    const { video } = handle;
    const events = {
      canplay: () => {
        if (video.seeking) return;
        this.waiting = false;
        this.scheduleStart();
        this.report();
      },
      seeked: () => {
        this.scheduleStart();
        this.report();
      },
      playing: () => {
        if (video.paused || video.seeking || this.plan.mode !== "play" || !this.requested) {
          if (!this.requested) video.pause();
          return;
        }
        this.loading = 0;
        this.played = true;
        this.running = true;
        this.waiting = false;
        this.report();
      },
      seeking: () => this.stopObservation(),
      waiting: () => {
        this.stopObservation();
        if (!this.running || video.seeking || video.paused) return;
        this.waiting = true;
        this.report();
      },
      pause: () => {
        if (this.running && video.paused && !video.ended && !video.error && video.readyState > 0) {
          this.running = false;
          this.requested = false;
          void this.control({ action: "pause" }).catch(() => this.scheduleStart());
        }
      },
      play: () => {
        if (this.requested || video.paused) return;
        video.pause();
        if (this.paused()) void this.control({ action: "resume" }).catch(() => {});
      },
      ratechange: () => this.rate(),
    };
    for (const [name, listener] of Object.entries(events)) video.addEventListener(name, listener);
    this.detach = (preserve) => {
      for (const [name, listener] of Object.entries(events)) video.removeEventListener(name, listener);
      this.clearTimers();
      this.media = undefined;
      this.muted = undefined;
      this.detach = undefined;
      if (!preserve) video.pause();
      video.playbackRate = 1;
    };
    if (keepPlaying) {
      this.requested = true;
      this.running = true;
      this.report();
    } else this.prepare();
    return () => {
      if (this.media === handle) this.detach?.();
    };
  }

  private rate() {
    if (!this.media) return;
    const { video } = this.media;
    const rate = this.plan.rate_per_mille / 1000;
    // The element may already be at normal speed if it ignored the change.
    if (rate === 1) clearInterval(this.correction);
    if (Math.round(video.playbackRate * 1000) === this.plan.rate_per_mille) return;
    clearInterval(this.correction);
    if (this.running && !video.paused) {
      this.measure(rate === 1 ? this.timing.exit : this.timing.enter, rate);
      // Refresh more often only while changing the gap. At 5% the
      // playhead gains or loses 10 ms in 200 ms.
      if (rate !== 1) this.correction = setInterval(() => this.report(), this.plan.live ? 100 : 200);
    }
    video.playbackRate = rate;
  }

  // "playing" may fire a whole audio buffer before the clock advances.
  // Estimate the actual loss from three moving readings at one speed.
  private measure(delay: Delay, rate: number) {
    this.stopObservation();
    const media = this.media;
    if (!media) return;
    const at = performance.now();
    const before = media.position();
    const losses: number[] = [];
    this.settling = rate === 1;
    this.observation = setInterval(() => {
      const { video } = media;
      const elapsed = performance.now() - at;
      if (
        this.waiting ||
        video.seeking ||
        (this.running && video.paused) ||
        video.playbackRate !== rate ||
        elapsed >= 1000
      ) {
        this.stopObservation();
        if (this.running) this.report();
        return;
      }
      if (!this.running) return;
      const advance = media.position() - before;
      if (advance <= 50) return;
      losses.push(rate * elapsed - advance);
      if (losses.length === 3) {
        this.stopObservation();
        const loss = losses.sort((a, b) => a - b)[1]!;
        if (losses[2]! - losses[0]! < 15 && loss >= -5 && loss <= 500) delay.record(Math.max(0, loss));
        if (rate === 1) {
          this.report();
          this.reportAfter(150);
        }
      }
    }, 100);
  }

  private delay() {
    return this.startDelay.estimate() ?? this.timing.startup.estimate() ?? 0;
  }

  retryPlan() {
    if (this.active) this.prepare();
  }

  private stopObservation() {
    clearInterval(this.observation);
    this.settling = false;
  }

  private stopMeasurements() {
    this.stopObservation();
    clearInterval(this.correction);
  }

  private clearTimers() {
    this.stopMeasurements();
    clearTimeout(this.schedule);
    clearTimeout(this.retryReport);
  }

  private prepare() {
    this.clearTimers();
    this.running = this.waiting = this.finished = this.interrupted = false;
    this.requested = false;
    this.last = -1;
    if (!this.media || !this.active) return;
    this.media.video.pause();
    this.rate();
    const { position_ms, at_ms, mode } = this.plan;
    const late = mode === "play" && this.offset !== null ? Math.max(0, this.now() - at_ms) : 0;
    // Pausing can leave decoded sound queued past the held frame. Seek
    // even on an exact match so one browser won't resume a buffer ahead.
    if (mode === "pause" && this.played) this.media.seek(position_ms);
    else this.place(position_ms + late);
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
      this.requested ||
      !this.media ||
      this.offset === null ||
      this.plan.mode !== "play" ||
      this.blocked ||
      this.finished
    )
      return;
    const wait = this.plan.at_ms - this.now() - this.delay();
    if (wait > 0) this.schedule = setTimeout(() => this.scheduleStart(), wait);
    else this.start();
  }

  private start() {
    if (!this.media) return;
    const { video } = this.media;
    if (video.readyState < HTMLMediaElement.HAVE_FUTURE_DATA || video.seeking) return;
    const { revision, position_ms, at_ms } = this.plan;
    const late = this.now() + this.delay() - at_ms;
    if (late > 10) this.place(position_ms + late);
    // A corrective seek includes time waiting for data at the new place.
    else if (video.playbackRate === 1 && !this.interrupted) this.measure(this.startDelay, 1);
    this.requested = true;
    const attempt = async () => {
      try {
        await video.play();
      } catch (error) {
        if (video !== this.media?.video || this.plan.revision !== revision || !this.requested) return;
        this.stopObservation();
        if (error instanceof DOMException && error.name === "AbortError") {
          this.requested = false;
          // A media reload interrupts play. Let its own error handler
          // retry a failed stream, and allow one restart without an event.
          if (video.error) return;
          if (this.interrupted && !video.seeking && video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA)
            return this.fail();
          this.interrupted = true;
          this.schedule = setTimeout(() => this.scheduleStart(), 100);
          return;
        }
        if (video.error) return;
        if (error instanceof DOMException && error.name === "NotAllowedError") {
          if (!video.muted) {
            video.muted = true;
            this.muted?.();
            return void attempt();
          }
          // The hidden replacement has no button to press.
          if (this.staged) return this.fail();
          this.blocked = true;
          this.requested = false;
          this.changed();
          this.report();
          return;
        }
        this.fail();
      }
    };
    void attempt();
  }

  control(action: Control): Promise<void> {
    if (!this.active) return Promise.resolve();
    // A local gesture may lift the browser's refusal. It may never
    // start a paused group ahead of its next plan.
    if (action.action === "resume" && this.blocked) {
      this.blocked = false;
      this.changed();
      this.scheduleStart();
      this.report();
      if (this.plan.mode !== "pause") return Promise.resolve();
    }
    if (action.action === "seek") {
      // Accumulate repeated key presses while the server is still
      // processing a previous seek. Only send the latest queued place.
      this.transport++;
      const target = { position: action.position_ms, until: Infinity, sent: false };
      this.target = target;
      const send = async () => {
        if (!this.active || this.target !== target) return;
        target.sent = true;
        try {
          await controlSession(this.plan.session, action);
          target.until = performance.now() + 2000;
        } catch (error) {
          if (this.target === target) this.target = undefined;
          throw error;
        }
      };
      const result = this.seeking ? this.seeking.then(send, send) : send();
      this.seeking = result;
      return result.finally(() => {
        if (this.seeking === result) this.seeking = undefined;
      });
    }
    if (["next", "stop", "channel", "previous", "live"].includes(action.action)) {
      const before = this.target;
      const turn = ++this.transport;
      this.target = undefined;
      return controlSession(this.plan.session, action).catch((error: unknown) => {
        // Restore an unsent step only on an explicit refusal. A lost
        // reply could mean the next title is already playing.
        if (
          before &&
          !before.sent &&
          this.active &&
          turn === this.transport &&
          error instanceof Failure &&
          (error.status === 409 || error.status === 503)
        ) {
          void this.control({ action: "seek", position_ms: before.position }).catch(() => {});
        }
        throw error;
      });
    }
    return controlSession(this.plan.session, action);
  }

  end(playback: string) {
    if (!this.running || playback !== this.playback) return;
    this.stopMeasurements();
    this.finished = true;
    this.report();
  }

  fail(playback = this.playback) {
    if (this.closed) return;
    this.playback = this.reserved ?? playback;
    this.failed = true;
    this.detach?.();
    this.report();
  }

  private reportAfter(ms: number) {
    clearTimeout(this.retryReport);
    this.retryReport = setTimeout(() => this.report(), ms);
  }

  private report() {
    if (this.closed || this.offset === null || (!this.media && !this.failed)) return;
    const at_ms = this.now();
    // Media events can share a millisecond. Sample again once the server
    // can distinguish them, especially for the first playing or last ended.
    if (at_ms <= this.last) {
      this.reportAfter(Math.max(2, this.last - at_ms + 1));
      return;
    }
    const { session, ticket, revision, mode } = this.plan;
    const video = this.media?.video;
    const ready = video && !video.seeking && video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA;
    if (mode === "play" && at_ms < this.plan.at_ms && !this.failed) {
      if (this.running) this.reportAfter(this.plan.at_ms - at_ms);
      return;
    }
    // A hidden replacement can prepare, but only an idle, visible
    // player can confirm a paused join without first playing.
    const held = this.staged && mode === "pause";
    const state = this.failed
      ? "failed"
      : this.finished
        ? "ended"
        : !ready || held || this.waiting || this.blocked
          ? "buffering"
          : this.running && !video.paused
            ? "playing"
            : "ready";
    if (state === "ready") this.loading ??= Math.min(4900, Math.round(performance.now() - this.began));
    const position = Math.max(0, Math.round(this.media?.position() ?? this.plan.position_ms));
    this.last = at_ms;
    this.send({
      session,
      ticket,
      revision,
      playback: this.playback,
      state,
      at_ms,
      position_ms: position,
      // Confirm the handoff immediately. Until motion settles the
      // requested speed can't establish alignment or guide a correction.
      rate_per_mille: state === "playing" && this.settling ? undefined : Math.round((video?.playbackRate ?? 1) * 1000),
      delay_ms:
        state === "ready"
          ? Math.max(this.delay() + Math.min(1000, this.timing.network.slowest()), this.loading ?? 0)
          : state === "playing"
            ? Math.min(100, (this.timing.enter.estimate() ?? 0) + (this.timing.exit.estimate() ?? 0))
            : undefined,
    });
    if (state === "playing") {
      this.started();
      // A late join or seek can need a second settled sample. During
      // correction the rate timer already supplies more frequent ones.
      if (this.plan.live && !this.settling && this.plan.rate_per_mille === 1000 && at_ms - this.plan.at_ms < 2000)
        this.reportAfter(150);
    }
  }

  held() {
    return this.plan.mode !== "play" || !this.requested;
  }

  close(preserve = false) {
    if (this.closed) return;
    this.closed = true;
    this.detach?.(preserve);
    clearInterval(this.heartbeat);
    this.clearTimers();
    this.stopClock();
  }
}
