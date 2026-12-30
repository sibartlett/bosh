// A saved group, an explicit choice for Play and a running session have
// separate lifetimes. Never resolve a destination by its display name.
import { useMemo } from "react";
import { useQuery, type QueryClient, type QueryFunctionContext } from "@tanstack/react-query";
import { api, BACKGROUND, call } from "../api";
import { profileNow, takingUp } from "../askedAs";
import { t } from "../i18n";
import type { components } from "../schema";
import { sendCommand, useRemote, type Remote, type Target } from "./socket";

export type Group = components["schemas"]["DeviceGroup"];
export type Device = components["schemas"]["GroupDevice"];
export type Listing = components["schemas"]["DeviceGroups"];
// Optional on servers predating the session's saved-name snapshot.
export type Session = components["schemas"]["SessionInfo"] & {
  saved_group?: Pick<Group, "id" | "name"> | null;
};
export interface Selection {
  members: string[];
  saved?: Pick<Group, "id" | "name" | "version">;
  once: boolean;
  session?: string;
}

export const MAX_DEVICES = 10;
export const eligible = (device: Device) => device.available && device.synchronized === true;
export const total = (group: Group) => group.members.length + group.hidden;
export const complete = (group: Group) => !group.hidden && group.members.length >= 2 && group.members.every(eligible);
export const deviceCount = (count: number) => t("shell:groups.count", { count });
export const selectionName = (choice: Selection) => choice.saved?.name ?? deviceCount(choice.members.length);
export const selected = ({ id, name, version, members }: Group, subset?: string[]): Selection => ({
  members: subset ?? members.map((d) => d.id),
  saved: { id, name, version },
  once: !!subset,
});
export function deviceName(device: Device, self: string | null) {
  return device.id === self ? t("shell:devices.thisBrowser") : device.name;
}
export function memberTarget(remote: Remote, id: string) {
  return id === remote.self ? remote.own : remote.targets.find((target) => target.id === id);
}
export function sessionName(session: Session, remote: Remote) {
  if (session.saved_group) return session.saved_group.name;
  const only = session.members.length === 1 && session.members[0];
  return (
    (only &&
      (only.target === remote.self ? t("shell:devices.thisBrowser") : memberTarget(remote, only.target)?.name)) ||
    deviceCount(session.members.length)
  );
}
export function sessionWith(sessions: Session[], id: string | null) {
  return sessions.find((s) => s.members.some((m) => m.target === id));
}
export function destinationSession(sessions: Session[], remote: Remote) {
  const choice = remote.group;
  if (choice)
    return (
      sessions.find((s) => s.id === choice.session) ??
      (!choice.once && choice.saved ? sessions.find((s) => s.saved_group?.id === choice.saved?.id) : undefined)
    );
  return remote.chosen ? sessionWith(sessions, remote.chosen.id) : undefined;
}

export async function destinationCommand(
  client: QueryClient,
  target: Destination,
  action: "pause" | "resume" | "stop",
) {
  if (!target.session) return sendCommand(target.id, { type: action });
  const round = takingUp();
  const { control } = await import("./startGroup");
  if (round === takingUp()) return control(client, target.id, { action });
}

const background = { headers: { [BACKGROUND]: "1" } };
export const groupQuery = () => ({
  queryKey: ["playback-groups", profileNow()],
  queryFn: ({ signal }: QueryFunctionContext) => call(api.GET("/api/v1/playback/groups", { ...background, signal })),
  retry: false,
});
export const sessionQuery = () => ({
  queryKey: ["synchronized-sessions", profileNow()],
  queryFn: async ({ signal, client, queryKey }: QueryFunctionContext): Promise<Session[]> => {
    const sessions: Session[] = await call(
      api.GET("/api/v1/playback/synchronized-sessions", { ...background, signal }),
    );
    const known = client.getQueryData<Session[]>(queryKey);
    return sessions.map((s) =>
      s.saved_group === undefined && known
        ? { ...s, saved_group: known.find((old) => old.id === s.id)?.saved_group }
        : s,
    );
  },
  retry: false,
});
export function useGroups(open: boolean, poll = false) {
  const remote = useRemote();
  const enabled = !!remote.self && open;
  const query = useQuery({
    ...groupQuery(),
    enabled,
    staleTime: poll ? 0 : 10_000,
    refetchInterval: enabled && poll ? 4000 : false,
  });
  const data = remote.self && !query.isError ? query.data : undefined;
  const available = useMemo(() => data?.groups.filter(complete) ?? [], [data?.groups]);
  return { refetch: query.refetch, error: query.error, data, available };
}
const noSessions: Session[] = [];
// Only Casting keeps polling after the last target clears its state,
// until the server confirms the session ended. Other readers share it.
export function useSessions(self: string | null, open?: boolean) {
  const query = useQuery({
    ...sessionQuery(),
    enabled: (q) => !!self && (open === true || (open === false && !!q.state.data?.length)),
    refetchInterval: 2000,
  });
  return {
    refetch: query.refetch,
    error: query.error,
    isSuccess: query.isSuccess,
    sessions: self && !query.isError ? (query.data ?? noSessions) : noSessions,
  };
}

export type Destination = Pick<Target, "id" | "name" | "can" | "state" | "queue"> & { session?: Session };
export function sessionDestination(s: Session, remote: Remote): Destination {
  const state = s.members
    .map((m) => memberTarget(remote, m.target)?.state)
    .find((state) => state?.work === s.work && state.title);
  return {
    id: s.id,
    name: sessionName(s, remote),
    session: s,
    can: ["pause", "stop"],
    state: {
      work: s.work,
      title: state?.title,
      position_ms: s.position_ms,
      duration_ms: state?.duration_ms,
      playing: s.mode === "pause" ? "paused" : s.mode === "prepare" ? "starting" : "playing",
    },
    queue: s.queue_version == null ? null : { session: s.id, version: s.queue_version, count: 0 },
  };
}
