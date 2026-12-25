// Converted downloads, as the sample household has them: the account's
// devices (Alex's iPhone, iPad and an older iPhone of the same name, and
// Swiftfin on the kitchen iPad), each profile's downloads in several
// states, and who may download where (Alex manages and sends; Riley
// downloads anywhere; Maya only on the iPad). This browser is one of the
// devices too, recorded as it's first asked about, so any profile names it.
import type { components } from "../web/src/schema";
import { day, hour } from "./clock";
import type { Arrival } from "./notices";
import { json } from "./respond";
import films from "./media.json";

type Schema = components["schemas"];
type Download = Schema["DownloadView"];
type Kind = Schema["AccountDeviceKind"];

interface Device {
  id: string;
  kind: Kind;
  own: string;
  named?: string;
  seen: number;
  app?: string;
  /** It keeps downloads: listed on the Downloads page. */
  keeps?: boolean;
  removeWatched: boolean;
}

interface Held {
  profile: string;
  download: Download;
  /** When a sample device's simulated transfer began: none for one that has ended, or never moves. */
  start?: number;
  /** When a sample device removes it: once its removal is asked for elsewhere. */
  goes?: number;
}

/** Who may download where: on any device, or only these; sending; managing. */
interface Rights {
  to: "any" | string[];
  send: boolean;
  manage: boolean;
}

const IPHONE = "0193a000-0000-7000-8000-00000000d001";
const IPAD = "0193a000-0000-7000-8000-00000000d002";
const OLD_IPHONE = "0193a000-0000-7000-8000-00000000d003";
const SWIFTFIN = "0193a000-0000-7000-8000-00000000d004";

/** The sample devices downloads are sent to. Nothing is sent to this browser. */
const COLLECTING = [IPHONE, IPAD, OLD_IPHONE];
/** How long after it's asked for a download starts converting, is ready, starts to be collected, and is on its device. */
const CONVERTS = 4_000;
const READY = 14_000;
const COLLECTS = 18_000;
const COLLECTED = 26_000;
/** How long after its removal is asked for a sample device opens Bosh, and it goes from there. */
const REMOVED = 20_000;

export function createDownloads(
  startedAt: number,
  profiles: { id: string; name: string; picture?: string | null }[],
  ids: { owner: string; riley: string; child: string },
  sees: (profile: string, work: string) => boolean,
) {
  const devices: Device[] = [
    {
      id: IPHONE,
      kind: "browser",
      keeps: true,
      own: "iPhone · Bosh app",
      seen: startedAt - 2 * hour,
      removeWatched: true,
    },
    { id: IPAD, kind: "browser", keeps: true, own: "iPad · Bosh app", seen: startedAt - day, removeWatched: false },
    {
      id: OLD_IPHONE,
      kind: "browser",
      keeps: true,
      own: "iPhone · Bosh app",
      seen: startedAt - 21 * day,
      removeWatched: false,
    },
    {
      id: SWIFTFIN,
      kind: "app",
      own: "Swiftfin · Kitchen iPad",
      app: "Swiftfin",
      seen: startedAt - 2 * hour,
      removeWatched: false,
    },
  ];
  const rights: Record<string, Rights> = {
    [ids.owner]: { to: "any", send: true, manage: true },
    [ids.riley]: { to: "any", send: false, manage: false },
    [ids.child]: { to: [IPAD], send: false, manage: false },
  };
  let n = 0;
  const made = (
    profile: string,
    work: string,
    device: string,
    state: Download["state"],
    more: Partial<Download> = {},
  ): Held => ({
    profile,
    download: {
      id: `0193a000-0000-7000-8000-${String(++n).padStart(12, "0")}`,
      work,
      title: films.find((film) => film.id === work)?.title ?? work,
      copy: `${work}-copy`,
      device,
      size: "720p",
      state,
      removing: false,
      asked: startedAt - (40 - n) * hour,
      bytes: state === "queued" || state === "converting" ? null : 180_000_000 + n * 23_000_000,
      progress: null,
      ready: null,
      collected: null,
      error: null,
      fetched_bytes: null,
      ...more,
    },
  });
  const held: Held[] = [
    made(ids.owner, "coffee-run", IPHONE, "on_device", { collected: startedAt - 30 * hour }),
    made(ids.owner, "llama-drama", IPHONE, "collecting", { fetched_bytes: 72_000_000, bytes: 205_000_000 }),
    made(ids.owner, "sprite-fright", IPHONE, "ready", { ready: startedAt - 3 * hour }),
    made(ids.owner, "sintel", IPAD, "converting", { progress: 0.42, left_ms: 5_800, size: "1080p" }),
    made(ids.owner, "tears-of-steel", IPAD, "queued", { size: "1080p" }),
    made(ids.owner, "charge", IPAD, "failed", { error: "gave_up" }),
    made(ids.owner, "spring", OLD_IPHONE, "waiting"),
    made(ids.owner, "hero", OLD_IPHONE, "ready", { ready: startedAt - 5 * hour }),
    made(ids.riley, "big-buck-bunny", IPAD, "on_device", { collected: startedAt - 2 * day }),
    made(ids.riley, "wing-it", IPHONE, "ready", { ready: startedAt - hour }),
    made(ids.child, "glass-half", IPAD, "queued"),
  ];

  // How far the samples are as the visit starts, as the progress each is made with says. By the tab's own clock, so
  // a reload finds them where they'd got to, their notices read or not.
  const begun: Partial<Record<Download["state"], number>> = { queued: 0, converting: 8_200, collecting: 21_000 };
  for (const item of held) {
    const elapsed = begun[item.download.state];
    if (elapsed !== undefined) item.start = startedAt - elapsed;
  }
  /** Moves each transfer on to where it would be now. */
  function advance() {
    const now = Date.now();
    for (let at = held.length - 1; at >= 0; at--) if ((held[at]!.goes ?? now + 1) <= now) held.splice(at, 1);
    for (const item of held) {
      const { start } = item;
      if (start === undefined) continue;
      const d = item.download;
      const elapsed = now - start;
      if (elapsed < CONVERTS) continue;
      if (elapsed < READY) {
        d.state = "converting";
        d.progress = (elapsed - CONVERTS) / (READY - CONVERTS);
        d.left_ms = READY - elapsed;
        continue;
      }
      d.progress = null;
      d.left_ms = null;
      d.ready = start + READY;
      d.bytes ??= 180_000_000;
      if (elapsed < COLLECTS) d.state = "ready";
      else if (elapsed < COLLECTED) {
        d.state = "collecting";
        d.fetched_bytes = Math.floor((d.bytes * (elapsed - COLLECTS)) / (COLLECTED - COLLECTS));
      } else {
        d.state = "on_device";
        d.collected = start + COLLECTED;
        d.fetched_bytes = d.bytes;
        delete item.start;
      }
    }
  }
  /** The profile's downloads that became ready during this visit, not the samples ready before it. */
  function arrivals(profile: string): Arrival[] {
    advance();
    return held.flatMap(({ profile: whose, download: { work, ready } }) =>
      whose === profile && ready != null && ready >= startedAt ? [{ kind: "download_ready", work, time: ready }] : [],
    );
  }
  const nameOf = (profile: string) => profiles.find((p) => p.id === profile)?.name ?? "";
  const manages = (profile: string) => rights[profile]?.manage ?? false;
  const mayOn = (profile: string, device: string) => {
    const to = rights[profile]?.to ?? "any";
    return to === "any" || to.includes(device);
  };
  const deviceName = (d: Device) => d.named ?? d.own;
  const deviceView = (d: Device, viewer: string): Schema["AccountDeviceView"] => {
    const counted = held.filter(
      (h) => h.download.device === d.id && (manages(viewer) || (h.profile === viewer && sees(viewer, h.download.work))),
    );
    const byProfile = [...new Set(counted.map((h) => h.profile))]
      .sort((a, b) => (a === viewer ? -1 : b === viewer ? 1 : nameOf(a).localeCompare(nameOf(b))))
      .map((profile) => {
        const own = counted.filter((h) => h.profile === profile && h.download.state !== "failed");
        return {
          profile,
          name: nameOf(profile),
          count: own.length,
          bytes: own.reduce((sum, h) => sum + (h.download.bytes ?? 0), 0),
        };
      })
      .filter((x) => x.count > 0);
    return {
      id: d.id,
      kind: d.kind,
      name: deviceName(d),
      own_name: d.own,
      app: d.app ?? null,
      seen: d.seen,
      keeps_downloads: d.keeps ?? false,
      may_download: mayOn(viewer, d.id),
      remove_watched: d.removeWatched,
      downloads: byProfile,
    };
  };
  const empty = () => new Response(null, { status: 204 });
  /** The browser the demo runs in, by its own id: recorded as it's first asked about. */
  let thisBrowser: string | undefined;
  const here = (id: string): Device => {
    thisBrowser ??= id;
    let d = devices.find((x) => x.id === id);
    if (!d) {
      d = { id, kind: "browser", own: "This browser", seen: Date.now(), removeWatched: false };
      devices.push(d);
    }
    return d;
  };
  /** Those that hold something on the server: Activity's queue. */
  const queued = () =>
    held.filter((h) => ["queued", "converting", "ready", "collecting", "waiting"].includes(h.download.state));
  const refuse = (status: number, code: string, message: string) => json({ code, message }, { status });

  /** A download asked for now. */
  function queue(profile: string, work: string, device: string, size: Download["size"]): Held {
    const h = made(profile, work, device, "queued", { size, asked: Date.now() });
    if (COLLECTING.includes(device)) h.start = h.download.asked;
    return h;
  }

  /**
   * Cancels a download as `viewer`: its own, or any it manages. One on a sample device goes as that next opens Bosh.
   * Whether there was one, or with `coming`, that it isn't on its way any more: it stays.
   */
  function cancel(viewer: string, id: string, coming: boolean): boolean | "stays" {
    const at = held.findIndex((h) => h.download.id === id && (h.profile === viewer || manages(viewer)));
    const h = held[at];
    if (!h) return false;
    if (coming && ["on_device", "failed"].includes(h.download.state)) return "stays";
    if (h.download.state === "on_device" && COLLECTING.includes(h.download.device)) {
      h.download.removing = true;
      h.goes ??= Date.now() + REMOVED;
    } else held.splice(at, 1);
    return true;
  }

  /** What the demo answers of downloads, for the profile signed in; undefined for anything else. */
  async function request(
    request: Request,
    url: URL,
    viewer: string,
    detailOf: (work: string) => Schema["WorkDetail"] | undefined,
  ): Promise<Response | undefined> {
    const path = url.pathname;
    advance();
    const { method } = request;
    // By the name its page has now: Alex can have edited it since.
    const named = ({ download }: Held): Download => ({
      ...download,
      title: detailOf(download.work)?.title ?? download.title,
    });
    if (method === "GET" && path === "/api/v1/conversions") {
      return json({
        downloads: held.filter((h) => h.profile === viewer && sees(viewer, h.download.work)).map(named),
        others: manages(viewer)
          ? held
              .filter((h) => h.profile !== viewer)
              .map((h) => ({ profile: h.profile, profile_name: nameOf(h.profile), download: named(h) }))
          : [],
      } satisfies Schema["DownloadListView"]);
    }
    // None of the sample files has subtitles in it.
    if (method === "GET" && path === "/api/v1/conversions/usual")
      return json({ subtitles: null } satisfies Schema["DownloadsUsualView"]);
    // The same for every device: the sample ones say nothing of what video they play.
    if (method === "GET" && path === "/api/v1/conversions/sizes") {
      const work = url.searchParams.get("work") ?? "";
      const detail = sees(viewer, work) ? detailOf(work) : undefined;
      if (!detail) return refuse(404, "not_found", "Title not found.");
      return json({
        downloads: detail.downloads,
        downloads_for: detail.downloads_for,
      } satisfies Schema["DownloadSizesView"]);
    }
    if (method === "POST" && path === "/api/v1/conversions") {
      const body = (await request.json()) as Schema["DownloadAskBody"];
      const r = rights[viewer];
      if (!r || !mayOn(viewer, body.device)) return refuse(403, "not_there", "Not one of your download devices.");
      if (!body.works.every((work) => sees(viewer, work) && detailOf(work)?.available))
        return refuse(404, "not_found", "Title not found.");
      const added = body.works.map((work) => queue(viewer, work, body.device, body.size));
      // In place of the profile's failed ones there.
      for (let at = held.length - 1; at >= 0; at--) {
        const { profile, download: d } = held[at]!;
        if (profile === viewer && d.device === body.device && d.state === "failed" && body.works.includes(d.work))
          held.splice(at, 1);
      }
      held.push(...added);
      return json({ downloads: added.map(named) } satisfies Schema["DownloadsView"], { status: 201 });
    }
    const again = /^\/api\/v1\/conversions\/([^/]+)\/again$/.exec(path);
    if (method === "POST" && again) {
      const h = held.find(({ profile, download }) => profile === viewer && download.id === again[1]);
      if (!h || !sees(viewer, h.download.work) || !detailOf(h.download.work)?.available)
        return refuse(404, "not_found", "There's nothing here.");
      const { work, device, size, state } = h.download;
      if (state !== "failed") return refuse(409, "conflict", "That can't change now.");
      if (!mayOn(viewer, device)) return refuse(403, "not_there", "Not one of your download devices.");
      const anew = queue(viewer, work, device, size);
      held.splice(held.indexOf(h), 1, anew);
      return json({ downloads: [named(anew)] } satisfies Schema["DownloadsView"], { status: 201 });
    }
    const conversion = /^\/api\/v1\/conversions\/([^/]+)$/.exec(path);
    if (method === "DELETE" && conversion) {
      const canceled = cancel(viewer, conversion[1]!, url.searchParams.get("coming") === "true");
      if (canceled === "stays") return refuse(409, "conflict", "That can't change now.");
      return canceled ? empty() : refuse(404, "not_found", "There's nothing here.");
    }
    if (method === "GET" && path === "/api/v1/devices") {
      return json({
        devices: devices.filter((d) => d.keeps || d.kind === "app").map((d) => deviceView(d, viewer)),
        any_device: (rights[viewer]?.to ?? "any") === "any",
        may_send: rights[viewer]?.send ?? false,
        may_manage: manages(viewer),
        chosen: manages(viewer)
          ? Object.entries(rights)
              .filter(([, r]) => Array.isArray(r.to))
              .map(([profile, r]) => ({ profile, name: nameOf(profile), devices: r.to as string[] }))
          : [],
      } satisfies Schema["AccountDevicesView"]);
    }
    const device = /^\/api\/v1\/devices\/([^/]+)(\/downloads)?$/.exec(path);
    if (device) {
      const id = device[1]!;
      // This browser: said what it is, and its check-ins collect nothing: only the sample devices do.
      if (method === "PUT") {
        here(id).keeps = true;
        return empty();
      }
      if (method === "GET" && device[2])
        return json({
          downloads: [],
          others: [],
          others_bytes: 0,
          play_until: null,
          offline_days: null,
          remove_watched: false,
        } satisfies Schema["CheckInView"]);
      const d =
        devices.find((x) => x.id === id) ?? (thisBrowser === undefined || id === thisBrowser ? here(id) : undefined);
      if (!d) return refuse(404, "not_found", "There's nothing here.");
      if (method === "GET" && !device[2]) return json(deviceView(d, viewer));
      if (method === "PATCH") {
        const body = (await request.json()) as Schema["AccountDeviceChangeBody"];
        // Any profile names the browser it's using; only a manager anything else.
        const own = id === thisBrowser && body.remove_watched == null;
        if (!manages(viewer) && !own) return refuse(403, "forbidden", "Only a profile that manages downloads can.");
        if (body.name !== undefined) {
          const name = (body.name ?? "").trim().replace(/\s+/g, " ").slice(0, 40);
          d.named = name && name !== d.own ? name : undefined;
        }
        if (body.remove_watched != null) d.removeWatched = body.remove_watched;
        return json(deviceView(d, viewer));
      }
      if (!manages(viewer)) return refuse(403, "forbidden", "Only a profile that manages downloads can.");
      if (method === "DELETE") {
        devices.splice(devices.indexOf(d), 1);
        for (let i = held.length - 1; i >= 0; i--) if (held[i]!.download.device === id) held.splice(i, 1);
        for (const r of Object.values(rights)) if (Array.isArray(r.to)) r.to = r.to.filter((x) => x !== id);
        return empty();
      }
    }
    if (method === "GET" && path === "/api/v1/activity/downloads/count") {
      return json({ count: queued().length } satisfies Schema["ActivityDownloadsCount"]);
    }
    if (method === "GET" && path === "/api/v1/activity/downloads") {
      return json({
        items: queued()
          .sort((a, b) => a.download.asked - b.download.asked)
          .map((h) => {
            const d = devices.find((x) => x.id === h.download.device);
            const work = detailOf(h.download.work);
            const profile = profiles.find((p) => p.id === h.profile);
            return {
              id: h.download.id,
              work: h.download.work,
              title: named(h).title,
              show: work?.show?.title ?? null,
              size: h.download.size,
              state: h.download.state,
              asked: new Date(h.download.asked).toISOString(),
              ready: h.download.ready ? new Date(h.download.ready).toISOString() : null,
              bytes: h.download.bytes ?? null,
              progress: h.download.progress ?? null,
              left_ms: h.download.left_ms ?? null,
              picture: work?.backdrop ?? work?.poster ?? null,
              fetched_bytes: h.download.fetched_bytes ?? null,
              profile: { id: h.profile, name: profile?.name ?? "", picture: profile?.picture ?? null },
              device: d ? { id: d.id, name: deviceName(d), seen: new Date(d.seen).toISOString() } : null,
            } satisfies Schema["ActivityDownload"];
          }),
        // The space isn't measured in the demo, as Settings → Playback doesn't say it.
        in_use_bytes: null,
        budget_bytes: 50e9,
      } satisfies Schema["ActivityDownloads"]);
    }
    return undefined;
  }

  /** A profile's download permissions, as its limits hold them. */
  function limitsOf(profile: string) {
    const r = rights[profile] ?? { to: "any", send: false, manage: false };
    return {
      downloads: true,
      download_devices: r.to === "any" ? null : [...r.to],
      send_downloads: r.send,
      manage_downloads: r.manage,
    };
  }

  /** The account's devices, as the limits editor offers them: browsers first, then apps. */
  function limitsDevices(): Schema["LimitsDeviceView"][] {
    return [...devices]
      .sort((a, b) => (a.kind === b.kind ? 0 : a.kind === "browser" ? -1 : 1))
      .map((d) => ({ id: d.id, kind: d.kind, name: deviceName(d), seen: d.seen }));
  }

  return {
    request,
    cancel,
    limitsOf,
    limitsDevices,
    arrivals,
    moving: () => held.some((item) => item.start !== undefined || item.goes !== undefined),
  };
}
