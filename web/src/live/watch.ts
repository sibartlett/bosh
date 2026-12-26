// Watching a channel (specs/live.md#tuning, "As built: tuning"): asking the
// server for a session, its reports, and stopping it. Small and free of
// the player's code, so the guide and the shell can use it.
import { api, call, Failure } from "../api";
import { deviceId, deviceProfile, type DeviceProfile } from "../profile";
import type { components } from "../schema";

export type Watching = components["schemas"]["Watching"];
export type SessionState = components["schemas"]["LiveSessionState"];
export type PlayState = components["schemas"]["LivePlayState"];
export type ChannelView = components["schemas"]["ChannelView"];
export type ProgramView = components["schemas"]["ProgramView"];

/** A connection in use, as `no_connection_free` says it (crates/api/src/live_watch.rs). */
export interface Busy {
  connection: string;
  provider: string;
  /** Null where the person can't see the channel. */
  channel: { id: string; name: string; number?: string | null } | null;
  recording: boolean;
  /** `starting`: their channel is still starting, so there's no picture yet. */
  viewers: { name: string | null; device: string | null; small: boolean; starting: boolean }[];
  people: number;
  yours: boolean;
  can_take_over: boolean;
}

/** Why a session ended, as a `410` or a `live_session_ended` event says it. */
export interface Ended {
  reason: string;
  by?: string | null;
  channel?: string | null;
  stopped_by?: string | null;
  message?: string | null;
  /** Taken over: the provider whose every connection was in use, and how many it plays at once. */
  provider?: string | null;
  provider_limit?: number | null;
}

/** What asking to watch came to. */
export type Asked =
  | { kind: "watching"; watching: Watching }
  | { kind: "busy"; connections: Busy[] }
  | { kind: "offline" }
  | { kind: "gone" }
  /** Its connection went to another channel as it started. */
  | { kind: "ended"; ended: Ended }
  | { kind: "failed"; message: string; status: number };

/** The window event the player hears a session's end by, sent as the event stream says one. */
export const LIVE_ENDED_EVENT = "bosh:live-session-ended";

/**
 * The sound mpegts.js reads from MPEG-TS and hands to Media Source
 * Extensions, by the server's names for it (live-api's `Codecs`), and the
 * type MSE is asked for it. E-AC-3, which mpegts.js reads too, is left
 * out: mpegts.js 1.8 doesn't count it as the stream's sound, so the
 * picture would start without it. MP2 plays only where Chromium's MPEG
 * decoder takes it unasked, so it's left out as well.
 */
const TS_AUDIO: [codec: string, types: string[]][] = [
  ["aac", ['audio/mp4; codecs="mp4a.40.2"']],
  ["aac_latm", ['audio/mp4; codecs="mp4a.40.2"']],
  ["ac3", ['audio/mp4; codecs="ac-3"']],
  // As it is, but in MP4 on Firefox, as mpegts.js chooses.
  ["mp3", ["audio/mpeg", 'audio/mp4; codecs="mp3"']],
  ["opus", ['audio/mp4; codecs="opus"']],
];

/**
 * The browser's profile for a channel: its own, and the raw MPEG-TS where
 * mpegts.js can play it (Media Source Extensions with H.264), so the
 * server sends the channel as it comes when its codecs are among these.
 * mpegts.js hands the sound to MSE, so only what MSE decodes is claimed
 * then: a channel with other sound (AC-3 where MSE doesn't take it,
 * E-AC-3) comes as HLS, its sound converted.
 */
export function liveProfile(video?: HTMLVideoElement): DeviceProfile {
  const profile = deviceProfile(video);
  const mse = (globalThis as { MediaSource?: { isTypeSupported?: (type: string) => boolean } }).MediaSource;
  const supported = (type: string) => typeof mse?.isTypeSupported === "function" && mse.isTypeSupported(type);
  if (!supported('video/mp4; codecs="avc1.42E01E,mp4a.40.2"')) return profile;
  const audio = TS_AUDIO.filter(([, types]) => types.some(supported)).map(([codec]) => codec);
  return { ...profile, containers: [...(profile.containers ?? []), "ts"], audio_decode: audio };
}

async function asked(channel: string, options: { small?: boolean; takeOver?: string | null } = {}): Promise<Asked> {
  try {
    const { data, error, response } = await api.POST("/api/v1/live/channels/{id}/watch", {
      params: { path: { id: channel } },
      body: {
        device: deviceId(),
        profile: liveProfile(),
        small: options.small ?? false,
        ...(options.takeOver ? { take_over: options.takeOver } : {}),
      },
    });
    if (data) return { kind: "watching", watching: data };
    const failure = error as
      { code?: string; message?: string; details?: { connections?: Busy[]; reason?: string } } | undefined;
    if (failure?.code === "no_connection_free")
      return { kind: "busy", connections: failure.details?.connections ?? [] };
    // Off air, as the server marks it: another 503 (no Live TV, the server stopping) is a failure, its message said.
    if (response.status === 503 && failure?.details?.reason === "offline") return { kind: "offline" };
    if (response.status === 404) return { kind: "gone" };
    if (response.status === 410) return { kind: "ended", ended: endedOf(error) };
    return { kind: "failed", message: failure?.message ?? response.statusText, status: response.status };
  } catch (failed) {
    return { kind: "failed", message: failed instanceof Error ? failed.message : String(failed), status: 0 };
  }
}

/** A report's answer: the session's state, or why it ended. */
export type Reported = { kind: "state"; state: SessionState } | { kind: "ended"; ended: Ended } | { kind: "unknown" };

/**
 * Reports where the player is: the session lives while it does (every
 * 10 s). `small`, whether it plays in the small player now, so "No
 * connection free" says so to whoever it's in the way of.
 */
export async function report(
  session: string,
  state: PlayState,
  behind_ms: number | null,
  small?: boolean,
): Promise<Reported> {
  try {
    const { data, error, response } = await api.POST("/api/v1/live/sessions/{id}/report", {
      params: { path: { id: session } },
      body: {
        state,
        behind_ms: behind_ms === null ? null : Math.max(0, Math.round(behind_ms)),
        ...(small === undefined ? {} : { small }),
      },
    });
    if (data) return { kind: "state", state: data };
    if (response.status === 410 || response.status === 404) return { kind: "ended", ended: endedOf(error) };
  } catch {
    // Unheard: the next report tries again.
  }
  return { kind: "unknown" };
}

/** Asking for a smaller picture's answer: whether there's one, or why the session ended. */
export type Smaller = { kind: "smaller"; smaller: boolean } | { kind: "ended"; ended: Ended };

/**
 * The player can't show the channel's picture as big as it's made (a
 * browser that can't decode 4K H.264): `smaller` true when its HLS, read
 * again, has a smaller one (1080p), apart from the channel's own.
 */
export async function askSmaller(session: string): Promise<Smaller> {
  // Unheard, it's asked once more before there's nothing smaller.
  for (let tries = 0; tries < 2; tries++) {
    try {
      const { data, error, response } = await api.POST("/api/v1/live/sessions/{id}/smaller", {
        params: { path: { id: session } },
      });
      if (data) return { kind: "smaller", smaller: data.smaller };
      if (response.status === 410 || response.status === 404) return { kind: "ended", ended: endedOf(error) };
      break;
    } catch {
      // Unheard: once more.
    }
  }
  return { kind: "smaller", smaller: false };
}

function endedOf(error: unknown): Ended {
  const details = (error as { details?: Ended | null } | undefined)?.details;
  if (details && typeof details.reason === "string") return details;
  return { reason: "gone" };
}

/**
 * Stops a session. `onPurpose`, the viewer stopped it (Stop, changing
 * channel): its connection is let go at once. Sent so it's heard as the
 * page goes, too.
 */
export async function stop(session: string, onPurpose: boolean): Promise<void> {
  // Out of the server's reach, the tuner stops on its own.
  await end(session, onPurpose).catch(() => undefined);
}

/** How long a stop waits for its answer, as a command to a device does. */
const STOP_WITHIN_MS = 10_000;

/** Stops a session as `stop` does, and fails, saying why, while it may still play: not when it had ended already. */
export async function end(session: string, onPurpose: boolean): Promise<void> {
  try {
    await call(
      api.DELETE("/api/v1/live/sessions/{id}", {
        params: { path: { id: session }, query: onPurpose ? { on_purpose: true } : {} },
        keepalive: true,
        // A server that's gone may never refuse it.
        signal: AbortSignal.timeout(STOP_WITHIN_MS),
      }),
    );
  } catch (failed) {
    if (!(failed instanceof Failure && [404, 410].includes(failed.status))) throw failed;
  }
}

/** Channels being asked for, not answered yet. */
const asking = new Set<Promise<Asked>>();
/** How long a switch of profile waits for a channel still tuning to answer. */
const STOP_WAITS_MS = 3000;

/**
 * Before a switch of profile: waits a moment for a channel still tuning to
 * answer, so the switch, which stops this device's channel once it's made
 * (`device`), finds it. A switch refused (a wrong PIN) leaves the channel
 * playing.
 */
export async function settleWatching(): Promise<void> {
  if (asking.size === 0) return;
  await Promise.race([Promise.all([...asking]), new Promise((done) => setTimeout(done, STOP_WAITS_MS))]);
}

/** Asks to watch `channel`: in the small player, or taking over a connection. */
export function watch(channel: string, options: { small?: boolean; takeOver?: string | null } = {}): Promise<Asked> {
  const pending = asked(channel, options);
  asking.add(pending);
  void pending.finally(() => asking.delete(pending));
  return pending;
}

/** A channel's label: "104 Seven", or its name. */
export function channelLabel(channel: { name: string; number?: string | null }): string {
  return channel.number ? `${channel.number} ${channel.name}` : channel.name;
}
