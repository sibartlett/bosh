// Casting a channel (specs/casting.md#live-tv; DESIGN.md#live-tv, "Casting
// a channel"): the server casts it as a viewer of this profile's, joining
// a tuner or taking a free connection, never taking one over unasked. The
// device plays from live, with no pause or seek, and while it plays the
// live player is its remote. Small and free of the player's code, so the
// guide, the cast menu and the event stream can use it.
import { selectionName } from "../remote/groups";
import { useEffect, useSyncExternalStore } from "react";
import { api, call, streamsEvents } from "../api";
import { profileTakenUp, streamFor } from "../askedAs";
import { i18n } from "../i18n";
import {
  answerWithin,
  notePlay,
  playsOn,
  Refused,
  sendCommand,
  useRemote,
  type Remote,
  type Target,
} from "../remote/socket";
import type { Busy } from "./watch";

/** The devices a channel casts to: Google Cast and AirPlay (the account's own players don't take one). */
export function castsChannels(target: Target): boolean {
  return target.kind === "google_cast" || target.kind === "airplay";
}

/** A device's kind, for the line under its name. */
export function kindName(target: Target): string {
  const key = `shell:devices.kinds.${target.kind}`;
  return i18n.exists(key) ? i18n.t(key as "shell:devices.kinds.google_cast") : target.kind;
}

/** Google Cast devices take their volume from the server; AirPlay keeps it to itself. */
export function hasVolume(target: Target): boolean {
  return target.kind === "google_cast" && target.can.includes("volume");
}

/** The devices this profile may cast a channel to, as the cast menu lists them. */
export function channelDevices(remote: Remote): Target[] {
  return remote.targets.filter((t) => t.reachable && castsChannels(t));
}

/** Where Watch goes: the device Play goes to, when it takes a channel; else null (this browser). */
export function watchGoesTo(remote: Remote): Target | null {
  const on = playsOn(remote);
  return on && castsChannels(on) ? on : null;
}

export function watchDestination(remote: Remote) {
  return remote.group ? selectionName(remote.group) : (watchGoesTo(remote)?.name ?? null);
}

/** Whether a device plays a channel cast for this profile now: the server shows the channel to its caster alone. */
function playsAChannel(target: Target): boolean {
  return !!target.state.channel && target.state.playing !== "idle" && target.state.playing !== undefined;
}

/** The device playing `channel` for this profile, if any. */
export function castOf(remote: Remote, channel: string): Target | null {
  if (remote.group) return null;
  return (
    remote.targets.find(
      (t) => t.reachable && castsChannels(t) && playsAChannel(t) && t.state.channel?.id === channel,
    ) ?? null
  );
}

/** Each channel playing on a device for this profile, by the channel's id. */
export function useChannelCasts(): ReadonlyMap<string, Target> {
  const remote = useRemote();
  const found = new Map<string, Target>();
  if (remote.group) return found;
  for (const target of remote.targets) {
    const channel = target.state.channel;
    if (channel && target.reachable && castsChannels(target) && playsAChannel(target) && !found.has(channel.id))
      found.set(channel.id, target);
  }
  return found;
}

/** A channel, as the server names one in a cast's answer. */
export interface CastChannel {
  id: string;
  name: string;
  number?: string | null;
}

/** What asking a device to play a channel came to. */
export type Cast =
  | { kind: "playing"; session: string; channel: CastChannel }
  | { kind: "busy"; connections: Busy[]; channel: CastChannel | null }
  /** No feed of `channel`'s plays. `stopped`: the device's own channel had to stop to make way for it. */
  | { kind: "offline"; channel: CastChannel; stopped: boolean }
  | { kind: "pairing"; device: string; message: string }
  /** This profile's Stop gave it up, from here or another remote. */
  | { kind: "stopped" }
  /** `channel`: which, where the server came to one the device didn't play. */
  | { kind: "failed"; message: string; status: number; channel: CastChannel | null };

type Failure =
  | {
      code?: string;
      message?: string;
      details?: {
        connections?: Busy[];
        /** By its name alone, or none, where it's the channel this one's connection went to (a 410). */
        channel?: CastChannel | string | null;
        device?: { name: string };
        reason?: string;
        stopped?: boolean;
      };
    }
  | undefined;

function answered(
  data: { session: string; channel: CastChannel } | undefined,
  error: unknown,
  response: Response,
): Cast {
  if (data) return { kind: "playing", session: data.session, channel: data.channel };
  const failure = error as Failure;
  const named = failure?.details?.channel;
  const channel = named && typeof named === "object" ? named : null;
  if (failure?.code === "no_connection_free")
    return { kind: "busy", connections: failure.details?.connections ?? [], channel };
  if (failure?.code === "pairing_needed")
    return { kind: "pairing", device: failure.details?.device?.name ?? "", message: failure.message ?? "" };
  if (response.status === 503 && failure?.details?.reason === "offline" && channel)
    return { kind: "offline", channel, stopped: !!failure.details.stopped };
  if (failure?.code === "cast_failed" && failure.details?.reason === "stopped") return { kind: "stopped" };
  return {
    kind: "failed",
    message: failure?.message ?? response.statusText,
    status: response.status,
    channel,
  };
}

function thrown(failed: unknown): Cast {
  return {
    kind: "failed",
    message: failed instanceof Error ? failed.message : String(failed),
    status: 0,
    channel: null,
  };
}

/**
 * Casts `channel` to `device`: taking over a connection in the same step,
 * or in place of this browser's own live session (`replaces`), whose tuner
 * the device then joins. Moving from other devices (`movesFrom`), the
 * server stops it there once it plays here. `id` names it, for
 * `giveUpCast`. Answers once it plays.
 */
export async function castChannel(
  device: string,
  channel: string,
  options: { id?: string; takeOver?: string | null; replaces?: string | null; movesFrom?: readonly string[] } = {},
): Promise<Cast> {
  notePlay(device);
  try {
    const { data, error, response } = await api.POST("/api/v1/cast/channel", {
      body: {
        device,
        channel,
        ...(options.id ? { id: options.id } : {}),
        ...(options.takeOver ? { take_over: options.takeOver } : {}),
        ...(options.replaces ? { replaces: options.replaces } : {}),
        ...(options.movesFrom?.length ? { moves_from: [...options.movesFrom] } : {}),
      },
    });
    return answered(data, error, response);
  } catch (failed) {
    return thrown(failed);
  }
}

/**
 * How long a refused change of channel waits to be said: the device may have
 * dropped its channel for it, whose stop says it.
 */
export const DROPPED_WITHIN_MS = 1000;

/** Whether a refused change of channel reached the device, which may have just dropped its own for it. */
export const mayHaveDropped = ({ status }: { status: number }) => status === 503 || status === 410;

/**
 * Channel up (`next`) or down (`previous`) on `device`: the server's, round
 * at the ends. From the channel it plays, or from the channel `from` in its
 * place: one off air, which the device needn't have played. `id` names the
 * change, for `giveUpCast`.
 */
export async function stepChannel(
  device: string,
  direction: "next" | "previous",
  options: { id?: string; from?: string | null; takeOver?: string | null } = {},
): Promise<Cast> {
  const { id, from, takeOver } = options;
  try {
    const { data, error, response } = await api.POST("/api/v1/cast/channel/step", {
      body: {
        device,
        direction,
        ...(id ? { id } : {}),
        ...(from ? { from } : {}),
        ...(takeOver ? { take_over: takeOver } : {}),
      },
    });
    return answered(data, error, response);
  } catch (failed) {
    return thrown(failed);
  }
}

/** Stops the channel on `device`, freeing its connection. Fails, saying why, while it may still play. */
export function stopOn(device: string): Promise<void> {
  return sendCommand(device, { type: "stop" });
}

/**
 * Gives up the cast asked for as `id`, a title or a channel, wherever it got:
 * also one the server hasn't heard of yet, which a Stop of its device could
 * come before, and stop what played there.
 */
export async function giveUpCast(id: string): Promise<void> {
  await call(
    api.DELETE("/api/v1/cast/{id}", {
      params: { path: { id } },
      // Heard as the page goes, too.
      keepalive: true,
      signal: AbortSignal.timeout(answerWithin),
    }),
  );
}

/** Whether a Stop failed as there was nothing left to stop: nothing plays there, or the device is gone. */
export function nothingToStop(failed: Error): boolean {
  return failed instanceof Refused && ["conflict", "not_found", "gone"].includes(failed.code);
}

/** Sets `device`'s own volume (Google Cast). */
export function volumeOn(device: string, volume: { level?: number; muted?: boolean }): Promise<void> {
  return sendCommand(device, { type: "volume", ...volume });
}

// ---- Stopped, and why: the `cast_stopped` event, kept until dismissed or the device plays again ----

/** Why a channel cast stopped, as `cast_stopped` says it (crates/api/src/casting.rs). */
export interface CastStopped {
  session: string;
  /** The device's id as a target of the cast menu. */
  device: string;
  device_name: string;
  channel: CastChannel;
  reason:
    | "taken_over"
    | "taken_back"
    | "off_air"
    | "lost"
    | "stopped"
    | "recording"
    | "not_allowed"
    | "change_failed"
    | string;
  by?: string | null;
  by_you?: boolean;
  taken_channel?: string | null;
  /** What was to play in its place and didn't start (`change_failed`), a channel or a title: null where it isn't told. */
  changed_to?: string | null;
  /** The device it was taken on, when it was by this profile. */
  taken_on?: string | null;
  /** Taken over: the provider whose every connection was in use, and how many it plays at once. */
  provider?: string | null;
  provider_limit?: number | null;
  stopped_by?: string | null;
  message?: string | null;
}

/** The window event the remote hears a stop by, sent as the event stream says one. */
export const CAST_STOPPED_EVENT = "bosh:cast-stopped";

let stops: ReadonlyMap<string, CastStopped> = new Map();
const stopListeners = new Set<() => void>();

function setStops(next: ReadonlyMap<string, CastStopped>) {
  stops = next;
  for (const listener of stopListeners) listener();
}

/** The event stream says a cast stopped: kept for the cast menu, and told to the remote. */
export function noteCastStopped(stopped: CastStopped) {
  if (typeof stopped?.device !== "string" || !stopped.channel) return;
  setStops(new Map(stops).set(stopped.device, stopped));
  globalThis.dispatchEvent(new CustomEvent(CAST_STOPPED_EVENT, { detail: stopped }));
}

/**
 * While the remote covers the window the shell, and its event stream,
 * aren't there: the remote listens for its cast's stop itself, so it can
 * say why. Only while `listening`; the shell's stream says it otherwise.
 */
export function useCastStopsWhileAlone(listening: boolean) {
  useEffect(() => {
    if (!listening || !streamsEvents()) return;
    const stream = new EventSource(streamFor(profileTakenUp(), "/api/v1/events"));
    stream.addEventListener("cast_stopped", (event) => {
      try {
        const data = JSON.parse((event as MessageEvent<string>).data) as CastStopped;
        if (
          typeof data?.device === "string" &&
          typeof data.reason === "string" &&
          data.channel &&
          typeof data.channel === "object"
        )
          noteCastStopped(data);
      } catch {
        // Not an event this client reads.
      }
    });
    return () => stream.close();
  }, [listening]);
}

/** The stopped row goes: dismissed, or the device plays again. */
export function dismissCastStop(device: string) {
  if (!stops.has(device)) return;
  const next = new Map(stops);
  next.delete(device);
  setStops(next);
}

/** Forgets every stop: a switch of profile, or a test. */
export function forgetCastStops() {
  if (stops.size) setStops(new Map());
}

/** The casts that stopped, by device, until dismissed. */
export function useCastStops(): ReadonlyMap<string, CastStopped> {
  return useSyncExternalStore(
    (listener) => {
      stopListeners.add(listener);
      return () => void stopListeners.delete(listener);
    },
    () => stops,
    () => stops,
  );
}

// ---- Handing this browser's channel to a device ----

/** Live sessions handed to a device: the player leaves them for the cast to end, rather than stopping them. */
const handed = new Set<string>();

/** This browser's `session` moves to a device: its player doesn't stop it as it closes. */
export function handOver(session: string) {
  handed.add(session);
}

/** Whether `session` was handed to a device; asked once, as the player closes. */
export function takeHandedOver(session: string): boolean {
  return handed.delete(session);
}
