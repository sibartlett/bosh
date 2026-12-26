import { api, call } from "../web/src/api";
import { setLocalTargets, type Command, type PlayCommand, type Target } from "../web/src/remote/socket";
import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import type { Assets } from "./catalog";
import { devices } from "./devices";
import { lineup, schedule, stepChannel } from "./schedule";

type Schema = components["schemas"];
/** What a device can do while it plays a work rather than the channel. */
const onDemand: Target["can"] = ["play", "pause", "stop"];
const targets = devices.map((device, index): Target => ({
  id: `71d3d6c0-acde-4f2d-8be6-00000000000${index + 1}`,
  name: device.name,
  device: device.id,
  kind: device.protocol === "cast" ? "google_cast" : "airplay",
  reachable: true,
  can: onDemand,
  state: { playing: "idle" },
  queue: null,
}));

/** The queues of what the devices play, kept with the other sessions' (transport.ts). */
export interface DeviceQueues {
  /** A title plays on `device`: its queue carries on there, with what the command brings. */
  play(device: string, command: PlayCommand): Schema["QueueInfo"];
  /** The title of `session` plays on, and `then`, the rest of a list it starts (perhaps nothing), follows it. */
  follow(session: string, then: string[]): Schema["QueueInfo"];
  /** The title of `session` stopped: its queue waits for the device's next one. */
  ended(session: string): void;
}

export interface LiveCasting {
  connect(queues: DeviceQueues): void;
  /** A queue changed: the device playing its session shows it. */
  queued(queue: Schema["QueueInfo"]): void;
  /** Casts the channel to `device`; the channels on the devices it moves from stop. */
  start(device: string, channelId: string, movesFrom?: string[]): Schema["ChannelCastStarted"] | undefined;
  /** Casts a title to its `device`, as the remote's Play does; a title that isn't there is refused as it is. */
  cast(body: Schema["CastBody"]): Promise<Schema["CastStarted"] | undefined>;
  /** Channel up or down from the one it plays, or from the channel `from`. */
  step(
    device: string,
    direction: Schema["StepDirection"],
    from?: string | null,
  ): Schema["ChannelCastStarted"] | undefined;
  /** `session` was cast as `id`, to be given up by. */
  name(id: string | null | undefined, session: string): void;
  /** Stops the cast named `id`, where it still plays. */
  giveUp(id: string): Promise<void>;
  clear(): void;
}

export function startDevices(assets: Assets): LiveCasting {
  const clocks = schedule(assets);
  let listed = targets;
  const casting = new Map<string, Schema["ChannelCastStarted"]>();
  const named = new Map<string, string>();
  const findTarget = (device: string) => listed.find((target) => target.id === device || target.device === device);
  let queues: DeviceQueues | undefined;
  let boundary: ReturnType<typeof setTimeout> | undefined;

  function publish() {
    clearTimeout(boundary);
    if (casting.size > 0) {
      // Each device shows its channel's program, until the first of them ends.
      const now = Date.now();
      let next = Infinity;
      listed = listed.map((target) => {
        const cast = casting.get(target.id);
        const programme = cast && clocks.channel(cast.channel.id)?.programmes(now, now + 1)[0];
        if (!programme) return target;
        next = Math.min(next, programme.stop);
        return { ...target, state: { ...target.state, title: programme.title } };
      });
      if (next < Infinity) boundary = setTimeout(publish, Math.max(1, next - now));
    }
    setLocalTargets(listed, commandHandler);
  }

  function update(id: string, change: Partial<Target>) {
    listed = listed.map((target) => (target.id === id ? { ...target, ...change } : target));
    publish();
  }

  async function commandHandler(id: string, command: Command) {
    const target = listed.find((device) => device.id === id);
    if (!target) throw new Error("This device is unavailable in the demo.");
    switch (command.type) {
      case "play": {
        const work = await call(api.GET("/api/v1/works/{id}", { params: { path: { id: command.work } } }));
        // A list that starts with the title playing there plays it on, as on a Bosh server, unless more was chosen.
        const { then, start_ms, copy, audio, subtitles, queue_from } = command;
        const chosen = start_ms || copy || typeof audio === "number" || subtitles !== undefined || queue_from;
        if (then && !chosen && target.queue && target.state.work === work.id) {
          const queue = queues?.follow(target.queue.session, then) ?? null;
          update(id, { state: { ...target.state, playing: "playing" }, queue });
          return;
        }
        casting.delete(id);
        update(id, {
          state: {
            playing: "playing",
            work: work.id,
            title: command.title ?? work.title,
            duration_ms: work.duration_ms,
            position_ms: command.start_ms ?? work.resume?.position_ms ?? 0,
          },
          can: onDemand,
          queue: queues?.play(id, command) ?? null,
        });
        return;
      }
      case "stop":
        casting.delete(id);
        if (target.queue) queues?.ended(target.queue.session);
        update(id, { state: { playing: "idle" }, can: onDemand, queue: null });
        return;
      case "volume":
        if (target.can.includes("volume")) {
          update(id, {
            state: {
              ...target.state,
              volume: {
                level: Math.min(100, Math.max(0, command.level ?? target.state.volume?.level ?? 65)),
                muted: command.muted ?? target.state.volume?.muted ?? false,
              },
            },
          });
          return;
        }
        break;
      case "pause":
      case "resume":
        if (!casting.has(id)) {
          update(id, { state: { ...target.state, playing: command.type === "pause" ? "paused" : "playing" } });
          return;
        }
        break;
    }
    throw new Error("This device control is unavailable in the demo.");
  }

  publish();
  return {
    connect(kept) {
      queues = kept;
    },
    queued(queue) {
      const target = listed.find((target) => target.queue?.session === queue.session);
      if (target) update(target.id, { queue });
    },
    start(device, channelId, movesFrom = []) {
      const target = findTarget(device);
      const channel = lineup.find((c) => c.id === channelId);
      if (!target || !channel) return;
      for (const from of movesFrom.map(findTarget))
        if (from && from.id !== target.id && casting.delete(from.id))
          update(from.id, { state: { playing: "idle" }, can: onDemand });
      const already = casting.get(target.id);
      if (already?.channel.id === channel.id) return already;
      const started = {
        device: target.id,
        channel: { id: channel.id, name: channel.name, number: channel.number },
        session: newUuid(),
      };
      casting.set(target.id, started);
      if (target.queue) queues?.ended(target.queue.session);
      const google = target.kind === "google_cast";
      update(target.id, {
        state: {
          playing: "playing",
          channel: started.channel,
          ...(google ? { volume: target.state.volume ?? { level: 65, muted: false } } : {}),
        },
        can: google ? ["stop", "volume"] : ["stop"],
        queue: null,
      });
      return started;
    },
    async cast({ device, id: _, ...title }) {
      const target = findTarget(device);
      if (!target) return;
      await commandHandler(target.id, { type: "play", ...title });
      const { queue } = findTarget(target.id)!;
      return queue
        ? { session: queue.session, device: target.device ?? target.id, method: "direct", subtitles_left_out: false }
        : undefined;
    },
    step(device, direction, from) {
      const target = findTarget(device);
      const at = from ?? (target && casting.get(target.id)?.channel.id);
      const next = target && at && stepChannel(at, direction);
      return next ? this.start(target.id, next.id) : undefined;
    },
    name(id, session) {
      if (id) named.set(id, session);
    },
    async giveUp(id) {
      const session = named.get(id);
      const plays = listed.find((t) => session && (t.queue?.session ?? casting.get(t.id)?.session) === session);
      named.delete(id);
      if (plays) await commandHandler(plays.id, { type: "stop" });
    },
    clear() {
      named.clear();
      // What plays stays on, without the queue: it's the profile's before.
      listed = listed.map((target) =>
        casting.has(target.id) ? targets.find(({ id }) => id === target.id)! : { ...target, queue: null },
      );
      casting.clear();
      publish();
    },
  };
}
