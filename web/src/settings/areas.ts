// Settings' areas, in four groups (specs/web.md#administration): an area
// is added when it's built.
import { t } from "../i18n";

export type AreaId =
  | "libraries"
  | "moving-in"
  | "playback"
  | "live-tv"
  | "users"
  | "server"
  | "network"
  | "connections"
  | "other-apps"
  | "activity"
  | "backups"
  | "logs";

/** Every area; their names and lines are `settings:areas.<id>`. */
const areas = new Set<AreaId>([
  "libraries",
  "moving-in",
  "playback",
  "live-tv",
  "users",
  "server",
  "network",
  "connections",
  "other-apps",
  "activity",
  "backups",
  "logs",
]);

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
  { id: "people", areas: ["users"] },
  { id: "server", areas: ["server", "network", "connections", "other-apps"] },
  { id: "upkeep", areas: ["activity", "backups", "logs"] },
];

export function groupName(id: GroupId): string {
  return t(`settings:groups.${id}`);
}

export function isArea(id: string | undefined): id is AreaId {
  return id !== undefined && areas.has(id as AreaId);
}
