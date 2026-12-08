import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import { demoUrl, type Assets } from "./catalog";
import { channelId, schedule } from "./schedule";
import { json } from "./respond";

type Schema = components["schemas"];
export const channelGroup = { id: "demo-channels", name: "Open Movies" };
export const channel: Schema["ChannelView"] = {
  id: channelId,
  number: "101",
  name: "Animation Shorts",
  group: channelGroup.id,
  favorite: false,
  logo: false,
  twin: false,
  offline: false,
  quality: "hd",
};

export function liveApi(assets: Assets, ready: Promise<boolean>) {
  const clock = schedule(assets);
  const sessions = new Set<string>();
  function programmes(from: number, to: number): Schema["ProgramView"][] {
    return clock.programmes(from, to).map((programme) => ({
      ...programme,
      categories: ["Animation"],
      movie: false,
      live: false,
      new: false,
    }));
  }

  function state(session: string, report?: Schema["LiveReportBody"]): Schema["LiveSessionState"] {
    const behind = report?.behind_ms ?? 0;
    const time = Date.now() - behind;
    const now = programmes(time, time + 1)[0];
    return {
      session,
      channel,
      delivery: "hls",
      connected: true,
      failing_over: false,
      state: report?.state ?? "playing",
      behind_ms: behind,
      held_ms: clock.hold,
      now: now && { ...now, start: new Date(now.start).toISOString(), stop: new Date(now.stop).toISOString() },
    };
  }

  async function requestLive(request: Request, url: URL): Promise<Response | undefined> {
    if (request.method === "GET") {
      switch (url.pathname) {
        case "/api/v1/live/groups":
          return json({
            favorites: 0,
            recent: 0,
            items: [{ ...channelGroup, channels: 1, pinned: false, start_here: true }],
          } satisfies Schema["Groups"]);
        case "/api/v1/live/start":
          return json({ favorites: false, recent: false, groups: [channel.group], pinned: false });
        case "/api/v1/live/channels":
          return json({ items: [channel], total: 1 });
        case "/api/v1/live/channels/place":
          return json({ place: url.searchParams.get("number") === channel.number ? 0 : null });
        case "/api/v1/live/guide": {
          const from = Number(url.searchParams.get("from"));
          const to = Number(url.searchParams.get("to"));
          const valid = Number.isFinite(from) && Number.isFinite(to) && to > from && to - from <= 172_800_000;
          const rows =
            valid && !Number(url.searchParams.get("cursor")) && !url.searchParams.has("favorites")
              ? [{ channel, programs: programmes(from, to) }]
              : [];
          return json({ rows, total: 1, next: null });
        }
      }
    }
    if (request.method === "POST" && url.pathname === `/api/v1/live/channels/${channel.id}/watch`) {
      if (!(await ready)) {
        return json(
          { code: "unavailable", message: "Live TV requires service workers and a secure connection." },
          { status: 503 },
        );
      }
      const session = newUuid();
      sessions.add(session);
      const stream = demoUrl(`live/${channel.id}.m3u8`);
      return json(
        { session, stream, hls: stream, delivery: "hls", state: state(session) } satisfies Schema["Watching"],
        { status: 201 },
      );
    }
    const liveSession = /^\/api\/v1\/live\/sessions\/([^/]+)(\/report)?$/.exec(url.pathname);
    if (liveSession) {
      const id = liveSession[1]!;
      if (request.method === "POST" && liveSession[2]) {
        const report = (await request.json()) as Schema["LiveReportBody"];
        if (!sessions.has(id)) return json({ code: "gone", message: "This live session has ended." }, { status: 410 });
        return json(state(id, report));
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
