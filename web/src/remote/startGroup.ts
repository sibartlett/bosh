import type { QueryClient } from "@tanstack/react-query";
import { api, answerLost, call, Failure } from "../api";
import { noteIfMovedOn, profileNow, savedBeforeSwitching, takingUp } from "../askedAs";
import { t } from "../i18n";
import { readPressed } from "../queries";
import type { components } from "../schema";
import { controlSession } from "./controlSession";
import { beginLaunch, currentRemote } from "./socket";
import {
  sameMembers,
  memberIds,
  MAX_DEVICES,
  deviceName,
  eligible,
  groupQuery,
  sessionQuery,
  type Selection,
  type Session,
} from "./groups";

type Start = components["schemas"]["StartSynchronizedSession"];
type Control = components["schemas"]["Control"];
export async function control(client: QueryClient, id: string, body: Control) {
  const key = sessionQuery().queryKey;
  try {
    await controlSession(id, body);
  } catch (error) {
    if (body.action !== "stop" || !(error instanceof Failure) || ![404, 410].includes(error.status)) throw error;
  } finally {
    void client.invalidateQueries({ queryKey: key });
  }
}

export function hasJoined(session: Session, target: string) {
  const member = session.members.find((m) => m.target === target);
  return !!member && (member.confirmed ?? (session.mode === "play" && member.status !== "waiting"));
}

// The session may be playing elsewhere. Never restart an independent
// stream on a partial handoff or when its answer was lost.
export class UncertainStart extends Error {}

interface Options {
  owner?: ReturnType<typeof beginLaunch>;
  staged?: (id: string) => boolean;
  cancelled?: (id?: string) => boolean;
  beforeSend?: () => Promise<unknown>;
  follow?: string[];
}

type Play = Pick<Start, "work" | "start_ms" | "from" | "channel">;
export function startGroup(client: QueryClient, choice: Selection, play: Play, options: Options = {}) {
  const owner = options.owner ?? beginLaunch(choice);
  const run = (sendQueue?: (send: Promise<unknown>) => void) =>
    launch(client, choice, play, options, owner, sendQueue).finally(owner.finish);
  if (!options.follow?.length) return run();
  const profile = profileNow();
  let pending = true;
  // Wait for the queue write on a profile switch, never for other
  // receivers that might need a tap before they can play.
  let settle!: (value: unknown) => void;
  let fail!: (error: unknown) => void;
  const save = new Promise<unknown>((resolve, reject) => {
    settle = resolve;
    fail = reject;
  });
  savedBeforeSwitching(save, () => pending, profile);
  const request = run((send) => {
    pending = false;
    settle(send);
  });
  void request.then(settle, fail);
  return request.finally(() => {
    if (pending) noteIfMovedOn(profile);
  });
}

async function launch(
  client: QueryClient,
  choice: Selection,
  play: Play,
  { cancelled = () => false, beforeSend, follow, staged }: Options,
  owner: ReturnType<typeof beginLaunch>,
  sendingQueue?: (send: Promise<unknown>) => void,
) {
  const round = takingUp();
  const { members, saved } = choice;
  const groups = groupQuery();
  const sessions = sessionQuery();
  if (new Set(members).size !== members.length || members.length < (saved ? 1 : 2) || members.length > MAX_DEVICES)
    throw new Error(t("shell:groups.review"));
  const check = () => {
    if (round !== takingUp() || cancelled() || !owner.selected()) throw new Error(t("shell:groups.changed"));
  };
  let created: Session | undefined;
  try {
    const listing = await readPressed(client, groups);
    check();
    const group = saved && listing.groups.find((g) => g.id === saved.id);
    if (saved && group?.version !== saved.version) throw new Error(t("shell:groups.changed"));
    const devices = group?.members ?? listing.devices;
    if (members.some((id) => !devices.some((d) => d.id === id && eligible(d))))
      throw new Error(t("shell:groups.review"));
    // A new channel for the exact running selection is one change.
    // Reopening each device separately would contend for its connection.
    if (play.channel && choice.session) {
      const list = await readPressed(client, sessions);
      check();
      const running = list.find((s) => s.id === choice.session);
      if (running?.live && sameMembers(memberIds(running), members)) {
        await control(client, running.id, { action: "channel", channel: play.channel });
        return running;
      }
    }
    const body: Start = { ...play, members, ...(saved && { group: saved.id, version: saved.version }) };
    if (beforeSend) {
      await beforeSend();
      check();
    }
    try {
      created = await call(api.POST("/api/v1/playback/synchronized-sessions", { body }));
    } catch (error) {
      if (answerLost(error)) throw new UncertainStart(t("shell:groups.failed"));
      check();
      if (play.channel && error instanceof Failure && error.code === "no_connection_free") throw error;
      if (error instanceof Failure && [409, 422].includes(error.status)) {
        const fresh = await readPressed(client, groups);
        check();
        const target = fresh.devices.find((d) => d.id === error.details.target);
        throw new Error(
          target
            ? t("shell:groups.unavailable", { name: deviceName(target, currentRemote().self) })
            : t(error.status === 409 ? "shell:groups.changed" : "shell:groups.review"),
        );
      }
      throw error;
    }
    const { id } = created;
    // A later Watch may reuse the selection. It must never inherit a
    // live session still waiting for confirmation when the user left.
    if (!play.channel) owner.bind(id);
    const stop = () => control(client, id, { action: "stop" }).catch(() => {});
    // A 201 only means preparation. A replacing member can be absent
    // until handoff, and a paused slot can be listed before it is ready.
    const until = Date.now() + 25_000;
    const seen = new Set<string>();
    let found = false;
    let lost = false;
    let queued = !follow?.length;
    while (Date.now() < until || staged?.(id)) {
      if (round !== takingUp() || !owner.latest()) return;
      if (cancelled(id)) return stop();
      let list: Session[];
      try {
        list = await readPressed(client, sessions);
      } catch (error) {
        if (!(error instanceof Failure) || (error.status && error.status < 500)) throw error;
        await new Promise((resolve) => setTimeout(resolve, 500));
        continue;
      }
      if (round !== takingUp() || !owner.latest()) return;
      if (cancelled(id)) return stop();
      const live = list.find((s) => s.id === id);
      if (live) {
        found = true;
        lost ||= [...seen].some((target) => !live.members.some((m) => m.target === target));
        live.members.forEach((m) => seen.add(m.target));
        if (saved && live.saved_group === undefined && created.saved_group !== null) {
          const snapshot = created.saved_group ?? { id: saved.id, name: saved.name };
          client.setQueryData<Session[]>(sessions.queryKey, (current) =>
            current?.map((s) => (s.id === id && s.saved_group === undefined ? { ...s, saved_group: snapshot } : s)),
          );
        }
        // Older servers never distinguish an idle paused reservation
        // from a loaded player. A queue is usable independently of that.
        const paused =
          live.mode === "pause" &&
          members.every((target) => live.members.some((m) => m.target === target && m.confirmed === undefined));
        if (
          !queued &&
          follow &&
          live.queue_version != null &&
          (paused || live.members.some((m) => hasJoined(live, m.target)))
        ) {
          const { change } = await import("../queue/data");
          if (round !== takingUp() || !owner.latest()) return;
          const send = change.follow(id, follow);
          sendingQueue?.(send);
          await send;
          queued = true;
        }
        if (!owner.latest()) return;
        if (!staged?.(id)) {
          if (queued && lost) break;
          if (queued && ((paused && !beforeSend) || members.every((target) => hasJoined(live, target)))) {
            if (play.channel) owner.bind(id);
            return live;
          }
        }
      } else if (found) break;
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
    if (round !== takingUp() || !owner.latest()) return;
    if (cancelled(id)) return stop();
    throw new UncertainStart(t(queued ? "shell:groups.failed" : "shell:groups.queueFailed"));
  } catch (error) {
    if (!owner.latest()) return;
    if (created && !(error instanceof UncertainStart)) {
      if (round === takingUp() && cancelled(created.id))
        return control(client, created.id, { action: "stop" }).catch(() => {});
      throw new UncertainStart((error as Error).message);
    }
    throw error;
  } finally {
    // A second Watch can take the selection before the first POST
    // returns. Retire an abandoned live start even then, unless the
    // new launch is using that same running session.
    if (
      play.channel &&
      created &&
      round === takingUp() &&
      !owner.latest() &&
      currentRemote().group?.session !== created.id &&
      cancelled(created.id)
    )
      await control(client, created.id, { action: "stop" }).catch(() => {});
  }
}
