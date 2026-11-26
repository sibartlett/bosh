// Settings' areas, in four groups (specs/web.md#administration): every
// area's entry shows from the start, so Settings shows its whole shape;
// those not built yet say which phase brings them.

export type AreaId =
  | "libraries"
  | "playback"
  | "live-tv"
  | "users"
  | "sharing"
  | "server"
  | "network"
  | "connections"
  | "servers"
  | "other-apps"
  | "automation"
  | "notifications"
  | "backups"
  | "logs";

export interface Area {
  id: AreaId;
  name: string;
  /** What it does, in a line. */
  line: string;
  /** Whether this version has it; else its entry says it comes later. */
  built: boolean;
}

export const areas: Record<AreaId, Area> = {
  libraries: {
    id: "libraries",
    name: "Libraries",
    line: "Your libraries, the folders each one reads, and their scans.",
    built: true,
  },
  playback: { id: "playback", name: "Playback", line: "The transcoder, its limits, video conversion and subtitles.", built: true },
  "live-tv": { id: "live-tv", name: "Live TV", line: "Providers, channels, guides and recordings.", built: false },
  users: { id: "users", name: "Users", line: "Accounts and profiles, invitations, and how people sign in.", built: false },
  sharing: { id: "sharing", name: "Sharing", line: "Who this server shares with, and what each one gets.", built: false },
  server: {
    id: "server",
    name: "Server",
    line: "Its name, language and country, identity, updates, storage, and restarting.",
    built: true,
  },
  network: {
    id: "network",
    name: "Network",
    line: "Casting to TVs on your network; later, watching away from home, addresses and relays.",
    built: true,
  },
  connections: {
    id: "connections",
    name: "Connections",
    line: "The services Bosh talks to, like TMDB, with their health and settings.",
    built: true,
  },
  servers: { id: "servers", name: "Servers", line: "Other servers this one uses, and how it reaches each.", built: false },
  "other-apps": { id: "other-apps", name: "Other apps", line: "Jellyfin apps and Plex-compatible tools.", built: false },
  automation: { id: "automation", name: "Automation", line: "Radarr and Sonarr, and requests.", built: false },
  notifications: {
    id: "notifications",
    name: "Notifications",
    line: "Email, ntfy and Discord, for everyone on the server.",
    built: false,
  },
  backups: { id: "backups", name: "Backups", line: "When backups run, where they go, and restoring one.", built: false },
  logs: { id: "logs", name: "Logs", line: "The server's log, with secrets already removed.", built: false },
};

/** The areas in four groups, so fourteen read as a few: what's watched,
 * who watches, the server itself, and keeping it going. */
export const groups: { name: string; areas: AreaId[] }[] = [
  { name: "Media", areas: ["libraries", "playback", "live-tv"] },
  { name: "People", areas: ["users", "sharing"] },
  { name: "This server", areas: ["server", "network", "connections", "servers", "other-apps"] },
  { name: "Upkeep", areas: ["automation", "notifications", "backups", "logs"] },
];

export function isArea(id: string | undefined): id is AreaId {
  return id !== undefined && Object.hasOwn(areas, id);
}
