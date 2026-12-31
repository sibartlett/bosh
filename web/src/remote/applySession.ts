import type { QueryClient } from "@tanstack/react-query";
import { noteIfMovedOn, profileNow, savedBeforeSwitching, takingUp } from "../askedAs";
import { t } from "../i18n";
import { readPressed } from "../queries";
import { MAX_DEVICES, eligible, groupQuery, memberTarget, sessionQuery, sessionWith, type Session } from "./groups";
import { currentRemote, sendCommand } from "./socket";
import { control, hasJoined } from "./startGroup";

export const sameMembers = (a: string[], b: string[]) => a.length === b.length && a.every((id) => b.includes(id));
export const memberIds = (session: Session) => session.members.map((m) => m.target);

export function applySession(client: QueryClient, session: Session, ids: string[], sound: Map<string, boolean>) {
  const round = takingUp();
  const profile = profileNow();
  const before = memberIds(session);
  const add = ids.filter((id) => !before.includes(id));
  const remove = before.filter((id) => !ids.includes(id));
  const expected = new Set(before);
  let remaining = add.length + remove.length + [...sound.keys()].filter((id) => ids.includes(id)).length;
  const changed = () => new Error(t("shell:groups.sessionChanged"));
  const check = () => {
    if (round !== takingUp()) {
      throw changed();
    }
  };
  async function see(candidates: string[] = []) {
    check();
    if (candidates.length) {
      const { devices } = await readPressed(client, groupQuery());
      check();
      if (candidates.some((id) => !devices.some((d) => d.id === id && eligible(d)))) throw changed();
    }
    const sessions = await readPressed(client, sessionQuery());
    check();
    const live = sessions.find((s) => s.id === session.id);
    if (!live || candidates.some((id) => sessionWith(sessions, id))) throw changed();
    return live;
  }

  // At capacity, make one slot first. Keep a confirmed player throughout
  // the swap, even if a previous edit left a pending join in the list.
  async function leave(target: string, candidates: string[] = []) {
    const live = await see(candidates);
    if (!sameMembers([...expected], memberIds(live))) throw changed();
    const retained = live.members.filter((m) => m.target !== target);
    const ready = retained.filter(
      (m) =>
        hasJoined(live, m.target) ||
        (!add.length && live.mode === "pause" && m.confirmed === undefined && live.played?.includes(m.target)),
    );
    const guard = ready.find((m) => ids.includes(m.target)) ?? ready[0];
    if (!guard) throw new Error(t(live.mode === "pause" ? "shell:groups.pausedSwap" : "shell:groups.failed"));
    check();
    remaining--;
    await control(client, session.id, {
      action: "leave",
      target,
      ...(guard.confirmed && (add.length || target !== currentRemote().self) ? { if_confirmed: guard.target } : {}),
    });
    expected.delete(target);
  }

  async function run() {
    const initial = await see(add);
    if (initial.work !== session.work || !sameMembers(before, memberIds(initial))) throw changed();
    if (
      initial.mode === "pause" &&
      remove.length &&
      add.length &&
      initial.members.every((m) => m.confirmed === undefined)
    )
      throw new Error(t("shell:groups.pausedSwap"));
    for (const [i, target] of add.entries()) {
      if (expected.size === MAX_DEVICES) await leave(remove.shift()!, add.slice(i));
      check();
      remaining--;
      await control(client, session.id, { action: "join", target });
      expected.add(target);
      const until = Date.now() + 20_000;
      for (;;) {
        const live = await see();
        const member = live.members.find((m) => m.target === target);
        if (hasJoined(live, target)) break;
        if (live.mode === "pause" && member && member.confirmed === undefined) {
          if (!remove.length) break;
          throw new Error(t("shell:groups.pausedSwap"));
        }
        if (Date.now() >= until) throw new Error(t("shell:groups.failed"));
        await new Promise((resolve) => setTimeout(resolve, 500));
      }
    }
    for (const target of remove) await leave(target);
    const live = sameMembers(before, ids) ? initial : await see();
    if (!sameMembers(ids, memberIds(live))) throw changed();
    for (const [id, muted] of sound) {
      if (!ids.includes(id)) continue;
      check();
      const target = memberTarget(currentRemote(), id);
      if (
        live.work !== session.work ||
        !target?.reachable ||
        target.kind === "airplay" ||
        !target.can.includes("volume") ||
        (live.live ? target.state.channel?.id : target.state.work) !== live.work
      )
        throw changed();
      remaining--;
      await sendCommand(id, { type: "volume", muted });
    }
  }
  const request = run().finally(() => {
    if (remaining) noteIfMovedOn(profile);
  });
  return savedBeforeSwitching(request, () => remaining > 0, profile);
}
