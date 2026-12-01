// Settings' areas, in four groups (specs/web.md#administration): every
// area's entry shows from the start, so Settings shows its whole shape;
// those not built yet say which phase brings them.
import { t } from "../i18n";

export type AreaId =
  | "libraries"
  | "moving-in"
  | "playback"
  | "live-tv"
  | "users"
  | "sharing"
  | "server"
  | "network"
  | "connections"
  | "servers"
  | "other-apps"
  | "activity"
  | "automation"
  | "notifications"
  | "backups"
  | "logs";

export interface Area {
  id: AreaId;
  /** Whether this version has it; else its entry says it comes later. */
  built: boolean;
}

/** Every area; their names and lines are `settings:areas.<id>`. */
export const areas: Record<AreaId, Area> = {
  libraries: { id: "libraries", built: true },
  "moving-in": { id: "moving-in", built: true },
  playback: { id: "playback", built: true },
  "live-tv": { id: "live-tv", built: true },
  users: { id: "users", built: true },
  sharing: { id: "sharing", built: false },
  server: { id: "server", built: true },
  network: { id: "network", built: true },
  connections: { id: "connections", built: true },
  servers: { id: "servers", built: false },
  "other-apps": { id: "other-apps", built: true },
  activity: { id: "activity", built: true },
  automation: { id: "automation", built: false },
  notifications: { id: "notifications", built: false },
  backups: { id: "backups", built: true },
  logs: { id: "logs", built: false },
};

/** An area's name: "Libraries". */
export function areaName(id: AreaId): string {
  return id === "activity" ? t("shell:activity") : t(`settings:areas.${id}.name`);
}

/** What an area does, in a line. */
export function areaLine(id: AreaId): string {
  return t(`settings:areas.${id}.line`);
}

type GroupId = "media" | "people" | "server" | "upkeep";

/** The areas in four groups, so the list reads as a few: what's watched,
 * who watches, the server itself, and keeping it going. Their names are
 * `settings:groups.<id>`. */
export const groups: { id: GroupId; areas: AreaId[] }[] = [
  { id: "media", areas: ["libraries", "moving-in", "playback", "live-tv"] },
  { id: "people", areas: ["users", "sharing"] },
  { id: "server", areas: ["server", "network", "connections", "servers", "other-apps"] },
  { id: "upkeep", areas: ["activity", "automation", "notifications", "backups", "logs"] },
];

export function groupName(id: GroupId): string {
  return t(`settings:groups.${id}`);
}

export function isArea(id: string | undefined): id is AreaId {
  return id !== undefined && Object.hasOwn(areas, id);
}
