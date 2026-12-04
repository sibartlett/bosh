// What Settings → Live TV asks the server (specs/live.md, the `/live/*`
// routes and Schedules Direct's under `/connections`), and what the pages
// share: the queries, the large-lineup rule, regions' names, and the
// server's keys (a test's facts, a refresh's error) in words.
import { api, call } from "../api";
import { count } from "../format";
import { i18n, locale, t } from "../i18n";
import type { components } from "../schema";

export type Provider = components["schemas"]["ProviderView"];
export type Guide = components["schemas"]["GuideView"];
export type GroupEdit = components["schemas"]["GroupEdit"];
export type GroupView = components["schemas"]["GroupView"];
export type EditorChannel = components["schemas"]["EditorChannel"];
export type EditorFeed = components["schemas"]["EditorFeed"];
export type EditorPage = components["schemas"]["EditorPage"];
export type Choice = components["schemas"]["Choice"];
export type ChoiceRegion = components["schemas"]["ChoiceRegion"];
export type FoundTuner = components["schemas"]["FoundTuner"];
export type LiveSettings = components["schemas"]["Settings"];
export type SettingsChange = components["schemas"]["SettingsChange"];
export type SdAccount = components["schemas"]["SdAccount"];
export type SdStation = components["schemas"]["SdStation"];
export type Connection = components["schemas"]["ConnectionView"];
export type Fact = { key: string; values?: Record<string, string> };

/** The kinds of provider, in the order Add a provider offers them. */
export const KINDS = ["xtream", "m3u", "hdhomerun"] as const;
export type Kind = (typeof KINDS)[number];

export function isKind(kind: string | undefined): kind is Kind {
  return KINDS.includes(kind as Kind);
}

/** Schedules Direct's integration, as the server names it. */
export const SD = "schedulesdirect";

/** A lineup over this many channels, or groups, is large (live.md#a-large-lineup). */
export const LARGE = { channels: 2000, groups: 100 };
/** The lineup editor's page. */
export const PER_PAGE = 50;
/** Merge takes this many channels at most. */
export const MERGE_AT_MOST = 10;
/** Groups a profile starts on, at most. */
export const START_AT_MOST = 8;
/** An open region lists this many groups; finding narrows them. */
export const LISTED_AT_MOST = 300;
/** Days of guide kept ahead. */
export const DAYS = { min: 1, max: 14 };
/** The pause buffer's minutes, as the server allows them. */
export const BUFFER = { min: 1, max: 60 };
/** About what a minute of HD takes in the pause buffer, in megabytes. */
export const BUFFER_MB_A_MINUTE = 45;

export function isLarge(channels: number, groups: number): boolean {
  return channels > LARGE.channels || groups > LARGE.groups;
}

export const providersQuery = {
  queryKey: ["live", "providers"],
  queryFn: () => call(api.GET("/api/v1/live/providers")),
};

export const guidesQuery = {
  queryKey: ["live", "guides"],
  queryFn: () => call(api.GET("/api/v1/live/guides")),
};

export const liveSettingsQuery = {
  queryKey: ["live", "settings"],
  queryFn: () => call(api.GET("/api/v1/live/settings")),
};

/** Every group, as administrators see them, hidden ones too. */
export const adminGroupsQuery = {
  queryKey: ["live", "admin-groups"],
  queryFn: () => call(api.GET("/api/v1/live/admin/groups")),
};

/** The groups the profile signed in sees: for a main profile setting another's limits. */
export const myGroupsQuery = {
  queryKey: ["live", "groups"],
  queryFn: () => call(api.GET("/api/v1/live/groups")),
};

export const discoverQuery = {
  queryKey: ["live", "discover"],
  queryFn: () => call(api.GET("/api/v1/live/discover")),
  staleTime: 0,
};

export function choiceQuery(provider: string) {
  return {
    queryKey: ["live", "choice", provider],
    queryFn: () => call(api.GET("/api/v1/live/providers/{id}/choice", { params: { path: { id: provider } } })),
  };
}

/** The lineup editor's filter. */
export type Filter = {
  provider: string;
  /** A region's tag, or {@link NO_REGION} for the channels whose group has none. */
  region: string;
  group: string;
  state: "" | "shown" | "hidden" | "no_guide" | "offline";
  q: string;
};

export const noFilter: Filter = { provider: "", region: "", group: "", state: "", q: "" };

/** The region filter's value for the channels whose group has no region (or that have no group). */
export const NO_REGION = "-";

/** A filter as the server takes it: what's empty isn't sent. */
export function filterBody(filter: Filter) {
  const none = filter.region === NO_REGION;
  return {
    provider: filter.provider || undefined,
    region: (!none && filter.region) || undefined,
    no_region: none || undefined,
    group: filter.group || undefined,
    state: filter.state || undefined,
    q: filter.q.trim() || undefined,
  };
}

export function lineupQuery(filter: Filter, page: number, limit = PER_PAGE) {
  return {
    queryKey: ["live", "lineup", filter, page, limit],
    queryFn: () =>
      call(
        api.GET("/api/v1/live/lineup", {
          // The cursor is where the page starts, so a page can be jumped to.
          params: {
            query: { ...filterBody(filter), limit, cursor: page > 1 ? String((page - 1) * limit) : undefined },
          },
        }),
      ),
  };
}

/** Every page `read` gives, `size` at a time, to the last: none left out. */
export async function everyPage<T>(
  read: (page: number) => Promise<{ items: T[]; total: number }>,
  size: number,
): Promise<T[]> {
  const items: T[] = [];
  for (let page = 1; ; page++) {
    const answer = await read(page);
    items.push(...answer.items);
    if (answer.items.length < size || page * size >= answer.total) return items;
  }
}

export function sdAccountQuery(id: string) {
  return {
    queryKey: ["live", "sd", id],
    queryFn: () => call(api.GET("/api/v1/connections/{id}/schedules-direct", { params: { path: { id } } })),
  };
}

export function sdCountriesQuery(id: string) {
  return {
    queryKey: ["live", "sd", id, "countries"],
    queryFn: () => call(api.GET("/api/v1/connections/{id}/schedules-direct/countries", { params: { path: { id } } })),
    staleTime: Infinity,
  };
}

export function sdStationsQuery(id: string) {
  return {
    queryKey: ["live", "sd", id, "stations"],
    queryFn: () => call(api.GET("/api/v1/connections/{id}/schedules-direct/stations", { params: { path: { id } } })),
  };
}

/** Everything of Live TV the client holds, read again after a change. */
export const liveKey = ["live"];

/** A region's name from its tag ("UK" is the United Kingdom); the tag where there's none. */
export function regionName(code: string | null | undefined): string {
  if (!code) return t("live:region.none");
  const iso = code === "UK" ? "GB" : code;
  if (/^[A-Z]{2}$/.test(iso)) {
    try {
      const name = new Intl.DisplayNames([locale()], { type: "region", fallback: "none" }).of(iso);
      if (name) return name;
    } catch {
      // A tag that isn't a country's: as it is.
    }
  }
  return code;
}

/** A provider's kind in words. */
export function kindName(integration: string): string {
  const key = `live:kinds.${integration}.name`;
  return i18n.exists(key) ? t(key as "live:kinds.xtream.name") : integration;
}

/** A guide's kind in words. */
export function guideKind(integration: string): string {
  const key = `live:guides.kinds.${integration === "schedules_direct" ? SD : integration}`;
  return i18n.exists(key) ? t(key as "live:guides.kinds.xmltv") : integration;
}

/** What a test or an add found, as a line: "Signed in. Active until March 3, 2027 · 2 connections · 1,284 channels in 41 groups." */
export function factsLine(facts: readonly Fact[]): string {
  const parts = facts.map(factWords).filter((words): words is string => Boolean(words));
  return parts.join(" · ");
}

function factWords(fact: Fact): string | null {
  const v = fact.values ?? {};
  const n = (key: string) => Number(v[key] ?? 0);
  switch (fact.key) {
    case "live.lineup":
      return n("groups") > 0
        ? t("live:facts.lineup", { channels: count(n("channels")), groups: count(n("groups")), count: n("groups") })
        : t("live:facts.channels", { channels: count(n("channels")), count: n("channels") });
    case "live.connections":
      return t("live:facts.connections", { count: n("limit"), shown: count(n("limit")) });
    case "live.subscription": {
      const until = v.expires ? day(Number(v.expires)) : null;
      const state = v.state ?? "active";
      if (state === "expired" || state === "disabled") return t(`live:facts.subscription.${state}`);
      return until
        ? t(`live:facts.subscription.${state === "trial" ? "trialUntil" : "activeUntil"}`, { date: until })
        : t(`live:facts.subscription.${state === "trial" ? "trial" : "active"}`);
    }
    case "hdhomerun.device":
      return v.name ? t("live:facts.device", { name: v.name }) : null;
    case "live.guide":
      return t("live:facts.guide", { count: n("channels"), shown: count(n("channels")) });
    case "schedulesdirect.lineups":
      return t("live:facts.sdLineups", { count: n("count"), shown: count(n("count")) });
    case "schedulesdirect.stations":
      return t("live:facts.sdStations", { count: n("count"), shown: count(n("count")) });
    case "schedulesdirect.active_until":
      return v.date ? t("live:facts.sdUntil", { date: isoDay(v.date) }) : null;
    case "schedulesdirect.lapsed":
      return v.date ? t("live:facts.sdLapsed", { date: isoDay(v.date) }) : null;
    default:
      return null;
  }
}

/** The channels and groups a test or an add found, if it said. */
export function lineupOf(facts: readonly Fact[]): { channels: number; groups: number } | null {
  const fact = facts.find((f) => f.key === "live.lineup");
  if (!fact) return null;
  return { channels: Number(fact.values?.channels ?? 0), groups: Number(fact.values?.groups ?? 0) };
}

/** A day as the language shown writes it: "March 3, 2027". */
export function day(ms: number): string {
  return new Date(ms).toLocaleDateString(locale(), { month: "long", day: "numeric", year: "numeric" });
}

/** A UTC day the server wrote as `2027-03-01`. */
export function isoDay(text: string): string {
  const at = Date.parse(`${text}T00:00:00Z`);
  return Number.isNaN(at)
    ? text
    : new Date(at).toLocaleDateString(locale(), { month: "long", day: "numeric", year: "numeric", timeZone: "UTC" });
}

/** Why a refresh failed, or what a connection's health says, in words. */
export function troubleWords(key: string | null | undefined): string {
  if (!key) return t("live:trouble.unknown");
  const name = `live:trouble.keys.${key.replace(/\./g, "_")}`;
  return i18n.exists(name) ? t(name as "live:trouble.keys.cant_connect") : t("live:trouble.unknown");
}

/** A connection's health: working, in trouble (with why), or not checked yet. */
export function healthOf(connection: Connection | undefined): { state: "ok" | "trouble" | "unknown"; reason?: string } {
  const health = connection?.health;
  if (!health) return { state: "unknown" };
  if (health.state === "online" || health.state === "degraded") return { state: "ok" };
  if (health.state === "offline") return { state: "trouble", reason: health.reason ?? undefined };
  return { state: "unknown" };
}

/** Each region's groups, in the order given, the groups without a region last. */
export function byRegion<G extends { region?: string | null }>(
  groups: readonly G[],
): { region: string; groups: G[] }[] {
  const out = new Map<string, G[]>();
  for (const group of groups) {
    const key = group.region ?? "";
    let list = out.get(key);
    if (!list) out.set(key, (list = []));
    list.push(group);
  }
  const keys = [...out.keys()].filter((k) => k !== "");
  if (out.has("")) keys.push("");
  return keys.map((region) => ({ region, groups: out.get(region) ?? [] }));
}

/** Whether a region, or a group in it, answers what was typed: a region by its name or tag, a group by its name. */
export function finds(find: string, region: string, name?: string): boolean {
  const q = find.trim().toLowerCase();
  if (!q) return true;
  if (name !== undefined) return name.toLowerCase().includes(q);
  return regionName(region).toLowerCase().includes(q) || region.toLowerCase() === q;
}

/** A channel's initials, for a logo missing or not loaded yet. */
export function initials(name: string): string {
  const words = name
    .replace(/[^\p{L}\p{N} ]/gu, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0) return "?";
  if (words.length === 1) return (words[0] ?? "").slice(0, 2).toUpperCase();
  return words
    .slice(0, 2)
    .map((w) => w[0])
    .join("")
    .toUpperCase();
}
