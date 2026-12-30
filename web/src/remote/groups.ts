// A saved group, an explicit choice for Play and a running session have
// separate lifetimes. Never resolve a destination by its display name.
import { useMemo } from "react";
import { useQuery, type QueryClient } from "@tanstack/react-query";
import { api, BACKGROUND, call, Failure } from "../api";
import { profileNow, takingUp } from "../askedAs";
import { t } from "../i18n";
import type { components } from "../schema";
import { chooseGroup, currentRemote, sendCommand, useRemote, type Remote, type Target } from "./socket";

export type Group = components["schemas"]["DeviceGroup"];
export type Device = components["schemas"]["GroupDevice"];
export type Listing = components["schemas"]["DeviceGroups"];
// Optional until the saved-name and confirmed-member API lands.
export type Session = Omit<components["schemas"]["SessionInfo"], "members"> & {
  members: (components["schemas"]["MemberInfo"] & { confirmed?: boolean })[];
  saved_group?: Pick<Group, "id" | "name"> | null;
  /** Older servers report waiting for every paused device. Remember
   * which players were actually playing while continuously listed. */
  played?: string[];
};
export interface Selection {
  members: string[];
  saved?: Pick<Group, "id" | "name" | "version">;
  once: boolean;
  session?: string;
  starting?: symbol;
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
  if (choice) {
    const bound = sessions.find((s) => s.id === choice.session);
    if (bound || choice.once || !choice.saved || choice.starting) return bound;
    // Different plays of one saved group can coexist after membership changes.
    const matches = sessions.filter(
      (s) =>
        s.saved_group?.id === choice.saved?.id &&
        s.members.length === choice.members.length &&
        s.members.every((m) => choice.members.includes(m.target)),
    );
    return matches.length === 1 ? matches[0] : undefined;
  }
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

// Reads for a button press run independently of the background refresh,
// which may wait for a connection. Both share the profile-scoped data.
type Read = { client: QueryClient; signal?: AbortSignal };
const background = (signal?: AbortSignal) => (signal ? { headers: { [BACKGROUND]: "1" }, signal } : {});
export const groupQuery = () => ({
  queryKey: ["playback-groups", profileNow()],
  queryFn: ({ signal }: Read) => call(api.GET("/api/v1/playback/groups", background(signal))),
  retry: false,
  staleTime: 0,
});
export function sessionQuery() {
  const queryKey = ["synchronized-sessions", profileNow()];
  return {
    queryKey,
    queryFn: async ({ signal, client }: Read): Promise<Session[]> => {
      const choice = currentRemote().group;
      const sessions: Session[] = await call(api.GET("/api/v1/playback/synchronized-sessions", background(signal)));
      // A cached empty list (or a poll begun before the POST) says
      // nothing about a newly launched session. Only a fresh absence ends it.
      if (
        choice?.once &&
        choice.session &&
        !choice.starting &&
        choice === currentRemote().group &&
        queryKey[1] === profileNow() &&
        !signal?.aborted &&
        !sessions.some((s) => s.id === choice.session)
      )
        chooseGroup();
      const known = client.getQueryData<Session[]>(queryKey);
      return sessions.map((s) => {
        const previous = known?.find((old) => old.id === s.id);
        const played = s.members
          .filter(
            (m) =>
              m.confirmed === undefined &&
              ((s.mode === "play" && m.status !== "waiting") ||
                (s.mode === "pause" && previous?.work === s.work && previous.played?.includes(m.target))),
          )
          .map((m) => m.target);
        return { ...s, played, saved_group: s.saved_group === undefined ? previous?.saved_group : s.saved_group };
      });
    },
    retry: false,
    staleTime: 0,
  };
}
const temporary = (error: Error | null) =>
  !error || (error instanceof Failure && (!error.status || error.status >= 500));
export function useGroups(open: boolean, poll = false) {
  const remote = useRemote();
  const enabled = !!remote.self && open;
  const query = useQuery({
    ...groupQuery(),
    enabled,
    staleTime: poll ? 0 : 10_000,
    refetchInterval: enabled && poll ? 4000 : false,
  });
  const data = temporary(query.error) ? query.data : undefined;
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
    sessions: temporary(query.error) ? (query.data ?? noSessions) : noSessions,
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
