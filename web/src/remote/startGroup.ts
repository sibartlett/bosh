import type { QueryClient } from "@tanstack/react-query";
import { api, call, Failure } from "../api";
import { takingUp } from "../askedAs";
import { t } from "../i18n";
import { controlSession } from "../player/synchronized";
import type { components } from "../schema";
import { refreshChoice, currentRemote } from "./socket";
import { deviceName, eligible, groupQuery, sessionQuery, type Selection, type Session } from "./groups";

type Start = components["schemas"]["StartSynchronizedSession"];
export async function control(client: QueryClient, id: string, body: components["schemas"]["Control"]) {
  const key = sessionQuery().queryKey;
  try {
    await controlSession(id, body);
  } finally {
    void client.invalidateQueries({ queryKey: key });
  }
}

// Re-read before starting. A saved version covers membership, but not
// reachability, a changed profile or a different tab taking over.
export async function startGroup(
  client: QueryClient,
  choice: Selection,
  play: Pick<Start, "work" | "start_ms" | "from">,
  cancelled = () => false,
) {
  const round = takingUp();
  const check = () => {
    if (round !== takingUp() || cancelled()) throw new Error(t("shell:groups.changed"));
  };
  const { members, saved } = choice;
  const groups = groupQuery();
  const sessions = sessionQuery();
  if (new Set(members).size !== members.length || members.length < (saved ? 1 : 2) || members.length > 10)
    throw new Error(t("shell:groups.review"));
  const listing = await client.fetchQuery({ ...groups, staleTime: 0 });
  check();
  const group = saved && listing.groups.find((g) => g.id === saved.id);
  if (saved && group?.version !== saved.version) throw new Error(t("shell:groups.changed"));
  const devices = group?.members ?? listing.devices;
  if (members.some((id) => !devices.some((d) => d.id === id && eligible(d)))) throw new Error(t("shell:groups.review"));
  const body: Start = { ...play, members, ...(saved && { group: saved.id, version: saved.version }) };
  let created: Session;
  try {
    created = await call(api.POST("/api/v1/playback/synchronized-sessions", { body }));
  } catch (error) {
    check();
    if (error instanceof Failure && [409, 422].includes(error.status)) {
      const fresh = await client.fetchQuery({ ...groups, staleTime: 0 });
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
  const stop = () => control(client, id, { action: "stop" }).catch(() => {});
  if (round !== takingUp()) return;
  if (cancelled()) return stop();
  // A 201 is only preparation. In particular a replacing player isn't
  // listed until it has actually handed off.
  const until = Date.now() + 25_000;
  let found = false;
  const seen = new Set<string>();
  while (Date.now() < until) {
    if (round !== takingUp()) return;
    if (cancelled()) return stop();
    const list = await client.fetchQuery({ ...sessions, staleTime: 0 });
    if (round !== takingUp()) return;
    if (cancelled()) return stop();
    const live = list.find((s) => s.id === id);
    if (live) {
      found = true;
      if ([...seen].some((target) => !live.members.some((m) => m.target === target))) break;
      live.members.forEach((m) => seen.add(m.target));
      if (!live.saved_group && saved && live.saved_group !== null) {
        const snapshot = created.saved_group ?? { id: saved.id, name: saved.name };
        client.setQueryData<Session[]>(
          sessions.queryKey,
          list.map((s) => (s.id === id ? { ...s, saved_group: snapshot } : s)),
        );
      }
      if ((live.mode === "play" && live.members.some((m) => m.status !== "waiting")) || live.mode === "pause") {
        if (currentRemote().group === choice) refreshChoice({ ...choice, session: id });
        if (
          members.every((target) =>
            live.members.some((m) => m.target === target && (live.mode === "pause" || m.status !== "waiting")),
          )
        )
          return live;
      }
    } else if (found) break;
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  throw new Error(t("shell:groups.failed"));
}
