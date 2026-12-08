import { api, call } from "../web/src/api";
import { setLocalTargets, type Command, type Target } from "../web/src/remote/socket";
import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import type { Assets } from "./catalog";
import { devices } from "./devices";
import { lineup, schedule } from "./schedule";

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

export interface LiveCasting {
  start(device: string, channelId: string): Schema["ChannelCastStarted"] | undefined;
  step(device: string, direction: Schema["StepDirection"]): Schema["ChannelCastStarted"] | undefined;
  clear(): void;
}

export function startDevices(assets: Assets): LiveCasting {
  const clocks = schedule(assets);
  let listed = targets;
  const casting = new Map<string, Schema["ChannelCastStarted"]>();
  const findTarget = (device: string) => listed.find((target) => target.id === device || target.device === device);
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

  function update(id: string, state: Target["state"], can: Target["can"]) {
    listed = listed.map((target) => (target.id === id ? { ...target, can, state } : target));
    publish();
  }

  async function commandHandler(id: string, command: Command) {
    const target = listed.find((device) => device.id === id);
    if (!target) throw new Error("This device is unavailable in the demo.");
    switch (command.type) {
      case "play": {
        const work = await call(api.GET("/api/v1/works/{id}", { params: { path: { id: command.work } } }));
        casting.delete(id);
        update(
          id,
          {
            playing: "playing",
            work: work.id,
            title: command.title ?? work.title,
            duration_ms: work.duration_ms,
            position_ms: command.start_ms ?? work.resume?.position_ms ?? 0,
          },
          onDemand,
        );
        return;
      }
      case "stop":
        casting.delete(id);
        update(id, { playing: "idle" }, onDemand);
        return;
      case "volume":
        if (target.can.includes("volume")) {
          update(
            id,
            {
              ...target.state,
              volume: {
                level: Math.min(100, Math.max(0, command.level ?? target.state.volume?.level ?? 65)),
                muted: command.muted ?? target.state.volume?.muted ?? false,
              },
            },
            target.can,
          );
          return;
        }
        break;
      case "pause":
      case "resume":
        if (!casting.has(id)) {
          update(id, { ...target.state, playing: command.type === "pause" ? "paused" : "playing" }, onDemand);
          return;
        }
        break;
    }
    throw new Error("This device control is unavailable in the demo.");
  }

  publish();
  return {
    start(device, channelId) {
      const target = findTarget(device);
      const channel = lineup.find((c) => c.id === channelId);
      if (!target || !channel) return;
      const already = casting.get(target.id);
      if (already?.channel.id === channel.id) return already;
      const started = {
        device: target.id,
        channel: { id: channel.id, name: channel.name, number: channel.number },
        session: newUuid(),
      };
      casting.set(target.id, started);
      const google = target.kind === "google_cast";
      update(
        target.id,
        {
          playing: "playing",
          channel: started.channel,
          ...(google ? { volume: target.state.volume ?? { level: 65, muted: false } } : {}),
        },
        google ? ["stop", "volume"] : ["stop"],
      );
      return started;
    },
    step(device, direction) {
      // The lineup's order, round at the ends.
      const target = findTarget(device);
      const cast = target && casting.get(target.id);
      if (!cast) return;
      const at = lineup.findIndex((c) => c.id === cast.channel.id);
      const next = lineup[(at + (direction === "next" ? 1 : -1) + lineup.length) % lineup.length]!;
      return this.start(target.id, next.id);
    },
    clear() {
      if (casting.size === 0) return;
      listed = listed.map((target) => (casting.has(target.id) ? targets.find(({ id }) => id === target.id)! : target));
      casting.clear();
      publish();
    },
  };
}
