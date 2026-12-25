import type { components, paths } from "../web/src/schema";
import type { activity } from "./activity";
import { casting, devices } from "./devices";
import { libraries, ownerId, SERVER_COUNTRY, serverName, zone } from "./household";
import { movies } from "./catalog";
import { episodes, showTitle } from "./series";
import { day, hour, noItems, relativeTime } from "./clock";
import { channel, channelArtwork } from "./live";
import { channelGroups, lineup as channels } from "./schedule";

type Schema = components["schemas"];
type ReadBody<T> = T extends { get: { responses: { 200: { content: { "application/json": infer Body } } } } }
  ? Body
  : never;
type ReadFixtures = { [Path in keyof paths]?: ReadBody<paths[Path]> };
const emptyPage = { items: [], total: 0 };

/** The server's administration pages' answers, for the libraries the profile sees. */
export function serverRead(
  url: URL,
  startedAt: number,
  shown: typeof libraries,
  plays: ReturnType<typeof activity>,
  name: (id: string) => string,
): unknown {
  const path = url.pathname;
  const timeFrom = relativeTime(startedAt);
  const now = new Date();
  const nextBackup = new Date(now);
  nextBackup.setHours(3, 0, 0, 0);
  if (nextBackup <= now) nextBackup.setDate(nextBackup.getDate() + 1);
  const watching: Schema["ActivitySession"] = {
    id: "demo-activity-session",
    profile: { id: "demo-riley", name: name("demo-riley") },
    device: { kind: "jellyfin", name: "Kitchen iPad", app: "Swiftfin" },
    work: {
      id: "llama-drama",
      kind: "episode",
      title: "Llama Drama",
      show: showTitle,
      season: 1,
      episode: 1,
      library: "TV Shows",
    },
    position_ms: 34_000,
    duration_ms: 89_908,
    state: "paused",
    started: timeFrom(-5 * 60_000),
    method: "direct",
    reasons: [],
    home: true,
    address: "192.0.2.22",
    quality: { chosen: "original", playing: "original" },
    copy: { id: "llama-drama-copy" },
  };
  // Under each profile's name now: it can have changed since.
  const named = <T extends { profile: { id: string; name: string } }>(play: T): T => ({
    ...play,
    profile: { ...play.profile, name: name(play.profile.id) },
  });
  const sessions = plays.sessions().map(named);
  const samplePlay: Schema["PlayView"] = {
    id: "demo-play",
    profile: { id: ownerId, name: name(ownerId) },
    work: { id: "coffee-run", kind: "movie", title: "Coffee Run", year: 2020 },
    library: libraries[0]!,
    device: { name: "Den TV", kind: "cast", app: "", version: "" },
    method: "direct",
    started: timeFrom(-2 * hour),
    ended: timeFrom(-2 * hour + 184_000),
    played_ms: 184_000,
    finished: true,
  };
  const history = [...plays.history().map(named), samplePlay];
  /** Each value once, in the order they were last played with. */
  const each = <T>(values: T[]) => [...new Set(values)];
  const matches = (key: string, value: string | null | undefined) =>
    !url.searchParams.has(key) || url.searchParams.get(key) === value;
  const range = url.searchParams.get("range") ?? "24h";
  const buckets = range === "7d" ? 7 : range === "30d" ? 30 : 24;
  const bucketSize = range === "24h" ? hour : day;
  const lineup = { id: "demo-ota", name: "Demo antenna lineup", location: "Toronto", transport: "Antenna" };
  const data: ReadFixtures = {
    "/api/v1/auth/setup/keys": { needed: false },
    // Single sign-on isn't set up in the demo.
    "/api/v1/auth/sso": { ways: [] },
    "/api/v1/account/email": {
      verified: null,
      pending: null,
      configured: false,
      has_address: false,
      sent: false,
      expired: false,
      failed: false,
    },
    "/api/v1/account/sign-in": { password: true, links: [] },
    // Passwords sign in, and nobody has two-step sign-in on.
    "/api/v1/auth/sign-in-options": { password: true, owner_password: false, home: true },
    "/api/v1/account/two-step": {
      on: false,
      required: false,
      stopped: false,
      recovery_codes_left: 0,
      recovery_codes_due: false,
    },
    // Passkeys aren't set up: the demo has no address of its own to give them.
    "/api/v1/account/passkeys": { passkeys: [], at_most: 10 },
    "/api/v1/server/setup": { at: "done", docker: false, done: [], skipped: [], finished: true },
    "/api/v1/server/settings": {
      sign_in_art: false,
      name: serverName,
      country: SERVER_COUNTRY,
      language: "en",
      time_zone: zone,
      host_time_zone: zone,
      time_zone_set: false,
    },
    "/api/v1/server/history": { keep: "forever" },
    "/api/v1/server/history/kept-out": { any: false, plays: 0 },
    "/api/v1/libraries/needs-match": emptyPage,
    "/api/v1/libraries/close-calls": emptyPage,
    "/api/v1/libraries/problems": emptyPage,
    "/api/v1/libraries/background": {
      quiet_hours: { learned: true, from: 2, to: 6, zone, now: false },
      kinds: [
        {
          kind: "previews",
          state: "done",
          files: 3,
          done: 3,
          to_go: 0,
          failed: 0,
          bytes: 1_200_000,
          can_make_now: false,
          asked_now: false,
          making: [],
          off_for: [],
          done_last_week: 3,
          retrying: [],
        },
      ],
    },
    "/api/v1/connections": {
      items: [
        {
          id: "demo-tmdb",
          integration: "tmdb",
          name: "TMDB",
          roles: ["metadata"],
          config: {},
          secrets_set: ["api_key"],
          secret_endings: { api_key: "d3a0" },
          health: { state: "online" },
          updated: Date.UTC(2026, 10, 1),
        },
        {
          id: "demo-guide",
          integration: "xmltv",
          name: "Animation Shorts Guide",
          roles: ["guide"],
          config: {},
          secrets_set: [],
          secret_endings: {},
          updated: Date.UTC(2026, 10, 1),
        },
        {
          id: "demo-sd",
          integration: "schedulesdirect",
          name: "Schedules Direct",
          roles: ["guide"],
          config: {},
          secrets_set: [],
          secret_endings: {},
          updated: Date.UTC(2026, 10, 1),
        },
      ],
    },
    "/api/v1/integrations": {
      items: [
        { id: "tmdb", roles: ["metadata"], built_in: [], settings_schema: {} },
        { id: "xmltv", roles: ["guide"], built_in: [], settings_schema: {} },
        { id: "schedulesdirect", roles: ["guide"], built_in: [], settings_schema: {} },
      ],
    },
    "/api/v1/network/settings": casting,
    "/api/v1/network/proxies": { changes: true, owner: name(ownerId), proxies: [] } satisfies Schema["TrustedProxies"],
    // Bosh's address: at home only, as a new server starts; the checks need a real one.
    "/api/v1/network/address": {
      way: "home",
      changes: true,
      owner: name(ownerId),
      local: "http://192.0.2.10:2674",
      browser: { at: "home", address: "192.0.2.30" },
    },
    "/api/v1/network/places": { on: false, source: "dbip", file_from_config: false, state: "off" },
    "/api/v1/network/devices": devices.map((device, index) => ({
      id: `demo-device-${index}`,
      device: device.id,
      protocol: device.protocol,
      name: device.name,
      model: device.model,
      address: index === 0 ? "192.0.2.20:8009" : "192.0.2.21:7000",
    })),
    "/api/v1/network/airplay-pairings": [
      { device_id: "demo-living-room", name: "Living Room Apple TV", paired: startedAt - 2 * day },
    ],
    "/api/v1/other-apps/settings": { discovery: true, discovery_state: "listening", quick_connect: true },
    "/api/v1/playback/settings": {
      convert_video: true,
      picture_subtitles: "burn",
      streams: { value: 8, default: 8, at_most: 64 },
      video_conversions: { value: 4, default: 4, at_most: 32 },
      conversions_budget_gb: 50,
      conversions_budget_at_most_gb: 100000,
      transcoder: {
        version: "demo",
        ffmpeg: "7.1",
        hardware: ["h264_qsv", "hevc_qsv"],
        cores: 8,
        burns_pictures: true,
        rockchip_chip_unknown: false,
      },
    },
    "/api/v1/moving-in/plex": { signed_in: false, state: "none", report: false },
    "/api/v1/moving-in/plex/sign-in": { signed_in: false },
    "/api/v1/moving-in/plex/servers": [],
    "/api/v1/moving-in/plex/plan": {
      ready: false,
      checks: { libraries: false, folders: false, people: false, watched: false },
    },
    "/api/v1/live/settings": {
      buffer_megabytes: 256,
      buffer_minutes: 30,
      days_ahead: 2,
      jellyfin_channels: "all",
      recordings_folder: "Live TV",
      recordings_folder_set: true,
    },
    "/api/v1/live/providers": {
      items: [
        {
          id: "demo-provider",
          name: "Bosh Demo Channels",
          integration: "hdhomerun",
          channels: channels.length,
          choosing: false,
          groups: channelGroups.length,
          in_use: [],
          large: false,
          new_groups: 0,
          position: 0,
          refresh_hours: 24,
          refreshed: startedAt - hour,
          reserve: 0,
          sort_groups: false,
          tuner: true,
        },
      ],
    },
    "/api/v1/live/guides": {
      items: [
        {
          id: "demo-guide",
          integration: "xmltv",
          name: "Animation Shorts Guide",
          channels: channels.length,
          used_by: channels.length,
          coming_up: true,
          position: 0,
          refreshed: startedAt - hour,
        },
      ],
    },
    "/api/v1/live/admin/groups": {
      items: channelGroups.map((group, index) => ({
        ...group,
        renamed: false,
        hidden: false,
        is_new: false,
        start_here: index === 0,
        channels: channels.filter((c) => c.group === group.id).length,
        providers: [],
      })),
    },
    "/api/v1/live/discover": noItems,
    "/api/v1/server/logs/levels": { configured: "info", raised: [] },
    "/api/v1/jobs/busy": { time_zone: zone, half_hours: [] },
    "/api/v1/jobs/kinds": noItems,
    "/api/v1/jobs/runs": noItems,
    "/api/v1/jobs/stats": { time_zone: zone, days: 7, items: [] },
    "/api/v1/jobs": { coming: [], retrying: [], retrying_total: 0, running: [], waiting: [] },
    "/api/v1/activity/sessions": {
      items: [...sessions, watching],
      totals: {
        playing: sessions.filter((s) => s.state !== "paused").length,
        paused: 1 + sessions.filter((s) => s.state === "paused").length,
        kbps: 0,
        away_kbps: 0,
        transcoder: 0,
        converting_video: 0,
      },
    },
    "/api/v1/activity/sessions/count": { count: sessions.length + 1 },
    "/api/v1/activity/sending": { items: [], clients: 0, kbps: 0 },
    "/api/v1/activity/server": {
      hour: [],
      transcoder: { up: true, streams: 0, video: 0, hardware: 0, software: 0 },
      disks: [{ free_bytes: 680e9, total_bytes: 1e12, low: false, holds: [{ what: "data", path: "/data/bosh" }] }],
    },
    "/api/v1/activity/dashboard": {
      buckets: Array.from({ length: buckets }, (_, index) => ({
        start: timeFrom((index - buckets + 1) * bucketSize),
        plays: { direct: index % 4 === 0 ? 2 : 0, streamed: 0, video: 0 },
        video_conversions: 0,
        cpu_computer: 4 + (index % 7),
        cpu_bosh: 1 + (index % 4),
        memory_used: 3.2e9,
        memory_total: 8e9,
        memory_bosh: 0.35e9,
      })),
      minutes_at_limit: 0,
      range,
      time_zone: zone,
    },
    "/api/v1/activity/history": {
      kept: "forever",
      choices: {
        profiles: each(history.map((play) => play.profile.id)).map((id) => ({ id, name: name(id) })),
        libraries,
        devices: each(history.map((play) => play.device.name ?? "")),
      },
      items:
        url.searchParams.has("before") || url.searchParams.has("after")
          ? []
          : history.filter(
              (play) =>
                matches("profile", play.profile.id) &&
                matches("device", play.device.name) &&
                matches("library", play.library?.id),
            ),
    },
    "/api/v1/server/backups": {
      folder: "/data/bosh/backups",
      folder_is_default: true,
      daily_at: "03:00",
      keep_daily: 7,
      keep_weekly: 4,
      next: nextBackup.toISOString(),
      last_good: timeFrom(-day),
      time_zone: zone,
      watching: 0,
      failures: [],
      backups: [
        {
          id: "demo-previous.backup",
          made: timeFrom(-day),
          kept_as: "daily",
          kind: "daily",
          health: "checked",
          keys: true,
          size: 24_800_000,
          uploads_left_out: 0,
          version: "demo",
        },
      ],
    },
  };
  if (Object.hasOwn(data, path)) return data[path as keyof ReadFixtures];
  switch (path) {
    case "/api/v1/sign-in/providers/oidc":
      return { provider: null, stranded: [] } satisfies ReadBody<paths["/api/v1/sign-in/providers/{kind}"]>;
    case "/api/v1/live/lineup": {
      // Every channel is shown, online and on the demo guide: only Shown and All have any.
      const group = url.searchParams.get("group");
      const q = url.searchParams.get("q")?.trim();
      const matching = channels.filter(
        (c) =>
          (!group || c.group === group) && (!q || c.name.toLowerCase().includes(q.toLowerCase()) || c.number === q),
      );
      const state = url.searchParams.get("state");
      const items = !state || state === "shown" ? matching : [];
      return {
        counts: { all: matching.length, shown: matching.length, hidden: 0, no_guide: 0, offline: 0 },
        total: items.length,
        items: items.map((channel) => ({
          id: channel.id,
          number: channel.number,
          name: channel.name,
          group: channel.group,
          guide: "demo-guide",
          guide_channel: channel.number,
          shown: true,
          hidden: false,
          offline: false,
          ...channelArtwork,
          twin: false,
          set: [],
          feeds: [],
          apart: [],
        })),
      } satisfies Schema["EditorPage"];
    }
    case "/api/v1/live/providers/demo-provider/choice":
      return { regions: [] } satisfies Schema["Choice"];
    case "/api/v1/connections/demo-sd/schedules-direct":
      return { lapsed: false, lineups: [lineup], max_lineups: 4 } satisfies Schema["SdAccount"];
    case "/api/v1/connections/demo-sd/schedules-direct/countries":
      return {
        items: [
          {
            code: "CAN",
            name: "Canada",
            region: "North America",
            one_postal_code: false,
            postal_code_example: "M5V 3L9",
          },
        ],
      } satisfies Schema["SdCountryList"];
    case "/api/v1/connections/demo-sd/schedules-direct/headends":
      return { items: [{ ...lineup, lineups: [lineup] }] } satisfies Schema["SdHeadendList"];
    case "/api/v1/connections/demo-sd/schedules-direct/stations":
      return {
        items: [{ id: "demo-station", name: channel.name, numbers: [channel.number!] }],
      } satisfies Schema["SdStationList"];
    case "/api/v1/server/backups/demo-previous.backup/check":
      return {
        made: timeFrom(-day),
        opens: "current",
        keys: true,
        accounts: 2,
        libraries: 2,
        uploads_left_out: 0,
        server_name: serverName,
      } satisfies Schema["BackupFacts"];
    case "/api/v1/libraries/background/previews/failed":
      return emptyPage;
  }
  if (path === "/api/v1/folders") {
    const requested = url.searchParams.get("path");
    const folders =
      requested === "/media"
        ? ["/media/Movies", "/media/TV Shows"]
        : requested === "/data"
          ? ["/data/bosh"]
          : requested
            ? []
            : ["/media", "/data"];
    return {
      path: requested,
      parent: requested?.slice(0, requested.lastIndexOf("/")) || null,
      more: false,
      items: folders.map((path) => ({ path, name: path.split("/").at(-1)! })),
    } satisfies Schema["FolderList"];
  }
  // Every file of the demo's titles plays: nothing to forget.
  if (/^\/api\/v1\/works\/[^/]+\/unplayable$/.test(path))
    return { missing: 0, offline: 0, playable: 1 } satisfies Schema["UnplayableInfo"];
  const library = /^\/api\/v1\/libraries\/([^/]+)(\/scan)?$/.exec(path);
  const info = shown.find(({ id }) => id === library?.[1]);
  if (info) {
    const files = info.id === movies.id ? info.works : episodes.length;
    if (library?.[2])
      return {
        fetched: 0,
        files,
        first: false,
        found: 0,
        grouped: 0,
        identified: 0,
        listed: true,
        queued: false,
        read: 0,
        scanning: false,
        to_read: 0,
      } satisfies Schema["ScanStatus"];
    return {
      ...info,
      country: SERVER_COUNTRY,
      language: "en",
      country_follows: true,
      language_follows: true,
      background: { previews: true, subtitles: true, strm: false, previews_bytes: 600_000 },
      locations: [
        {
          id: `${info.id}-folder`,
          connection: "local",
          root: `/media/${info.name}`,
          reachable: true,
          files,
          scanning: false,
          scan_queued: false,
          walk_every_hours: 24,
          missing: 0,
          holding: false,
          drive_away: 0,
          holding_many: false,
          watched: false,
          last_scanned: timeFrom(-hour),
        },
      ],
    } satisfies Schema["LibraryDetailInfo"];
  }
}
