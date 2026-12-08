import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import { demoUrl, type Assets } from "./catalog";
import { channelGroups, lineup, schedule, type LiveChannel } from "./schedule";
import { json } from "./respond";
import type { State } from "./state";

type Schema = components["schemas"];
type Query = URLSearchParams;

/** The station marks have backgrounds of their own. */
export const channelArtwork = { logo: true, logo_plate: "panel" } as const;

/** The channels the first look shows as watched most in the home this week. */
const watchedMost = ["animation-shorts", "little-screen", "shorts-24", "sunny-side", "night-owl"];
/** How many channels Recently watched keeps. */
const recentAtMost = 20;

/** A channel as a profile sees it, starred or not. */
export function channelView(channel: LiveChannel, favorites: readonly string[] = []): Schema["ChannelView"] {
  return {
    id: channel.id,
    number: channel.number,
    name: channel.name,
    group: channel.group,
    favorite: favorites.includes(channel.id),
    ...channelArtwork,
    twin: false,
    offline: false,
    quality: "hd",
  };
}

/** The first channel, the one admin pages and recordings name. */
export const channel = channelView(lineup[0]!);
export const channelGroup = channelGroups[0];

export function liveApi(assets: Assets, ready: Promise<boolean>, state: State, save: () => void) {
  const clocks = schedule(assets);
  // Each live session's channel.
  const sessions = new Map<string, string>();
  const favorites = () => state.favorites ?? [];
  const recent = () => state.recentChannels ?? [];
  const byId = (id: string) => lineup.find((c) => c.id === id);

  function programmes(id: string, from: number, to: number): Schema["ProgramView"][] {
    return (clocks.channel(id)?.programmes(from, to) ?? []).map((programme) => ({
      ...programme,
      categories: ["Animation"],
      movie: false,
      live: false,
      new: false,
    }));
  }

  /** The channels a view shows, in its order: a group, Favorites, Recently watched, watched most, or a search. */
  function view(query: Query): LiveChannel[] {
    const pick = (ids: readonly string[]) => ids.flatMap((id) => byId(id) ?? []);
    let channels = query.has("favorites")
      ? pick(favorites())
      : query.has("recent")
        ? pick(recent())
        : query.has("watched_most")
          ? pick(watchedMost)
          : lineup;
    const group = query.get("group");
    if (group) channels = channels.filter((c) => c.group === group);
    const q = query.get("q")?.trim().toLowerCase();
    if (q) channels = channels.filter((c) => c.name.toLowerCase().includes(q) || c.number.startsWith(q));
    return channels;
  }

  /** A page of `items` from the query's cursor: the next page's cursor, or null at the end. */
  function page<T>(items: T[], query: Query, most: number) {
    const from = Math.max(0, Number(query.get("cursor")) || 0);
    const limit = Math.min(most, Math.max(1, Number(query.get("limit")) || 100));
    const next = from + limit < items.length ? String(from + limit) : null;
    return { items: items.slice(from, from + limit), next };
  }

  function sessionState(session: string, report?: Schema["LiveReportBody"]): Schema["LiveSessionState"] {
    const id = sessions.get(session)!;
    const behind = report?.behind_ms ?? 0;
    const time = Date.now() - behind;
    const now = programmes(id, time, time + 1)[0];
    return {
      session,
      channel: channelView(byId(id)!, favorites()),
      delivery: "hls",
      connected: true,
      failing_over: false,
      state: report?.state ?? "playing",
      behind_ms: behind,
      held_ms: clocks.hold,
      now: now && { ...now, start: new Date(now.start).toISOString(), stop: new Date(now.stop).toISOString() },
    };
  }

  async function requestLive(request: Request, url: URL): Promise<Response | undefined> {
    const query = url.searchParams;
    if (request.method === "GET") {
      switch (url.pathname) {
        case "/api/v1/live/groups":
          return json({
            favorites: favorites().length,
            recent: recent().length,
            items: channelGroups.map((group, index) => ({
              ...group,
              channels: lineup.filter((c) => c.group === group.id).length,
              pinned: state.pins?.includes(group.id) ?? false,
              start_here: index === 0,
            })),
          } satisfies Schema["Groups"]);
        case "/api/v1/live/start":
          return json({
            favorites: favorites().length > 0,
            recent: recent().length > 0,
            groups: state.pins ?? [channelGroup.id],
            pinned: state.pins !== undefined,
          } satisfies Schema["Start"]);
        case "/api/v1/live/channels": {
          const channels = view(query);
          const { items, next } = page(channels, query, 200);
          return json({
            items: items.map((c) => channelView(c, favorites())),
            total: channels.length,
            next,
          } satisfies Schema["ChannelPage"]);
        }
        case "/api/v1/live/channels/place": {
          const index = view(query).findIndex((c) => c.number === query.get("number"));
          return json({ place: index < 0 ? null : index } satisfies Schema["Place"]);
        }
        case "/api/v1/live/guide": {
          const from = Number(query.get("from"));
          const to = Number(query.get("to"));
          if (!(Number.isFinite(from) && Number.isFinite(to) && to > from && to - from <= 3 * 86_400_000)) {
            return json({ code: "bad_request", message: "The window is at most three days." }, { status: 400 });
          }
          const only = query.get("channel");
          const channels = only ? lineup.filter((c) => c.id === only) : view(query);
          const { items, next } = page(channels, query, 100);
          return json({
            rows: items.map((c) => ({ channel: channelView(c, favorites()), programs: programmes(c.id, from, to) })),
            total: channels.length,
            next,
          } satisfies Schema["GuidePage"]);
        }
      }
    }
    if (request.method === "PUT" && url.pathname === "/api/v1/live/pins") {
      const { groups } = (await request.json()) as Schema["Pins"];
      state.pins = groups.filter((id) => channelGroups.some((group) => group.id === id)).slice(0, 8);
      save();
      return json({ groups: state.pins } satisfies Schema["Pins"]);
    }
    const favorite = /^\/api\/v1\/live\/channels\/([^/]+)\/favorite$/.exec(url.pathname);
    if (favorite && byId(favorite[1]!) && (request.method === "PUT" || request.method === "DELETE")) {
      const id = favorite[1]!;
      const others = favorites().filter((starred) => starred !== id);
      state.favorites = request.method === "PUT" ? [...others, id] : others;
      save();
      return json({});
    }
    const watch = /^\/api\/v1\/live\/channels\/([^/]+)\/watch$/.exec(url.pathname);
    if (request.method === "POST" && watch && byId(watch[1]!)) {
      if (!(await ready)) {
        return json(
          { code: "unavailable", message: "Live TV requires service workers and a secure connection." },
          { status: 503 },
        );
      }
      const id = watch[1]!;
      state.recentChannels = [id, ...recent().filter((watched) => watched !== id)].slice(0, recentAtMost);
      save();
      const session = newUuid();
      sessions.set(session, id);
      const stream = demoUrl(`live/${id}.m3u8`);
      return json(
        { session, stream, hls: stream, delivery: "hls", state: sessionState(session) } satisfies Schema["Watching"],
        { status: 201 },
      );
    }
    const liveSession = /^\/api\/v1\/live\/sessions\/([^/]+)(\/report)?$/.exec(url.pathname);
    if (liveSession) {
      const id = liveSession[1]!;
      if (request.method === "POST" && liveSession[2]) {
        const report = (await request.json()) as Schema["LiveReportBody"];
        if (!sessions.has(id)) return json({ code: "gone", message: "This live session has ended." }, { status: 410 });
        return json(sessionState(id, report));
      }
      if (request.method === "DELETE" && !liveSession[2]) {
        sessions.delete(id);
        return new Response(null, { status: 204 });
      }
    }
  }
  return {
    request: requestLive,
    release: (session: string) => sessions.delete(session),
    clear: () => sessions.clear(),
  };
}

export async function startLive(): Promise<boolean> {
  if (!navigator.serviceWorker) return false;
  try {
    const registration = await navigator.serviceWorker.register(demoUrl("live-worker.js"));
    const script = new URL("live-worker.js", registration.scope).href;
    return await new Promise<boolean>((resolve) => {
      const changed = () => {
        if (navigator.serviceWorker.controller?.scriptURL === script) finish(true);
      };
      const timeout = setTimeout(() => finish(false), 5000);
      const finish = (ready: boolean) => {
        clearTimeout(timeout);
        navigator.serviceWorker.removeEventListener("controllerchange", changed);
        resolve(ready);
      };
      navigator.serviceWorker.addEventListener("controllerchange", changed);
      changed();
      if (!navigator.serviceWorker.controller) registration.active?.postMessage("claim");
    });
  } catch {
    return false;
  }
}
