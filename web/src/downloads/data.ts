// The server's side of downloads, as the control, its menu and the
// Downloads page read it (DESIGN.md#downloads): the profile's downloads
// (and, for one that manages the account's, every profile's), the
// account's devices that keep them, each download's state as this device
// sees it, the devices' names, and the ladder's sizes.
import { api, call } from "../api";
import { ago } from "../format";
import { t } from "../i18n";
import { deviceId } from "../profile";
import { deviceName } from "./device";
import type { components } from "../schema";
import type { Here } from "./collector";
import type { Kept, Size } from "./kept";

export type Download = components["schemas"]["DownloadView"];
export type OtherDownload = components["schemas"]["OtherDownloadView"];
export type DownloadDevice = components["schemas"]["DownloadDeviceView"];
export type Devices = components["schemas"]["DownloadDevicesView"];

/** A state whose progress moves without anyone asking. */
export const moving = (state: string) => state === "converting" || state === "collecting";

export const downloadsQuery = {
  queryKey: ["downloads", "list"],
  queryFn: () => call(api.GET("/api/v1/conversions")),
  // Converting and collecting move on their own: the stream says when a conversion
  // ends, and this keeps the bars going meanwhile.
  refetchInterval: (query: {
    state: { data?: { downloads: { state: string }[]; others: { download: { state: string } }[] } };
  }) =>
    query.state.data?.downloads.some((d) => moving(d.state)) ||
    query.state.data?.others.some((o) => moving(o.download.state))
      ? 15_000
      : false,
} as const;

/** The account's devices: those that keep downloads, and Jellyfin apps' (`kind: app`). */
export const devicesQuery = {
  queryKey: ["downloads", "devices"],
  queryFn: () => call(api.GET("/api/v1/devices")),
  staleTime: 60_000,
} as const;

/** The devices that keep Bosh's downloads: never an app's, which keeps its own. */
export const keepers = (devices: DownloadDevice[] | undefined): DownloadDevice[] =>
  (devices ?? []).filter((d) => d.kind === "browser");

/** Says to the server what this device is, and that it keeps downloads: as it opens, and again where the server forgot it. */
export const sayWhatItIs = (id = deviceId()) =>
  call(
    api.PUT("/api/v1/devices/{id}", { params: { path: { id } }, body: { name: deviceName(), keeps_downloads: true } }),
  );

/** The ladder, largest first. */
export const LADDER: Size[] = ["1080p", "720p", "540p", "360p"];

const lines: Record<Size, number> = { "1080p": 1080, "720p": 720, "540p": 540, "360p": 360 };

/** Each size's video bitrate, in kbit/s: the server's ladder (transcoder-api's `default_video_kbps`). */
const videoKbps: Record<Size, number> = { "1080p": 8000, "720p": 4000, "540p": 2000, "360p": 700 };
/** Stereo AAC's. */
const audioKbps = 160;

/** A size's file, estimated from its bitrate and the length, in bytes. */
export function estimate(size: Size, durationMs: number): number {
  return ((videoKbps[size] + audioKbps) * 1000 * (durationMs / 1000)) / 8;
}

/** The sizes a copy offers: none bigger than its picture (its lines as a 16:9 picture's), the smallest at least. */
export function sizesFor(width: number | null | undefined, height: number | null | undefined): Size[] {
  if (!width || !height) return LADDER;
  const most = Math.max(height, Math.floor((width * 9) / 16));
  const fits = LADDER.filter((size) => lines[size] <= most);
  return fits.length ? fits : ["360p"];
}

/** The sizes this device decodes smoothly as H.264 MP4, as the browser says (Media Capabilities). */
export async function smoothHere(): Promise<Set<Size>> {
  const smooth = new Set<Size>();
  for (const size of LADDER) {
    const height = lines[size];
    try {
      const info = await navigator.mediaCapabilities.decodingInfo({
        type: "file",
        video: {
          contentType: 'video/mp4; codecs="avc1.640028"',
          width: Math.round((height * 16) / 9),
          height,
          bitrate: videoKbps[size] * 1000,
          framerate: 30,
        },
      });
      if (info.supported && info.smooth) smooth.add(size);
    } catch {
      // Not said: taken as smooth.
      smooth.add(size);
    }
  }
  return smooth;
}

/**
 * The size suggested for a device: the largest offered that fits its
 * screen's long side and decodes smoothly, one step smaller where it has
 * room for fewer than five such files. For another device, from what its
 * name says: a phone 720p, else 1080p.
 */
export function suggest(options: {
  offered: Size[];
  /** This device's screen's long side in real pixels; null for another device. */
  screen: number | null;
  /** The sizes this device decodes smoothly; null for another device. */
  smooth: Set<Size> | null;
  /** Free room on this device, in bytes, and the length, to count how many fit. */
  free: number | null;
  durationMs: number;
  /** Another device's name. */
  name?: string;
}): Size {
  const { offered } = options;
  const fit = (size: Size) => {
    if (options.screen === null) return lines[size] <= (/^(iPhone|Android)/.test(options.name ?? "") ? 720 : 1080);
    return lines[size] <= options.screen && (options.smooth?.has(size) ?? true);
  };
  let at = offered.findIndex(fit);
  if (at < 0) at = offered.length - 1;
  const chosen = offered[at]!;
  if (
    options.free !== null &&
    options.durationMs > 0 &&
    options.free < estimate(chosen, options.durationMs) * 5 &&
    at < offered.length - 1
  )
    return offered[at + 1]!;
  return chosen;
}

/** This device's screen's long side, in real pixels. */
export function screenHere(): number {
  const ratio = globalThis.devicePixelRatio || 1;
  return Math.round(Math.max(screen.width, screen.height) * ratio);
}

/** Whether a download is this device's: for it. */
export const forHere = (d: Download, device = deviceId()) => d.device === device;

/** How a download shows, as this device knows it. */
export type Shown = "queued" | "converting" | "ready" | "waiting" | "collecting" | "room" | "on_device" | "failed";

/** Whose a download is, when it's another profile's (shown to one that manages). */
export interface Owner {
  profile: string;
  name: string;
}

/** A download's state as this device sees it, its own collecting and storage beside the server's. */
export interface Seen {
  download: Download;
  shown: Shown;
  /** For this device. */
  mine: boolean;
  /** Another profile's, for one that manages; null for the profile's own. */
  owner: Owner | null;
  /** How far, 0 to 100, where it moves. */
  pct: number | null;
  /** What's kept of it here. */
  kept: Kept | null;
  /** For room: the bytes it needs. */
  needs: number | null;
}

/**
 * A download's state as this device sees it. `ready` is a file ready on
 * the server: for this device, waiting its turn to come in; for another,
 * waiting for that device to open Bosh. `waiting` is one whose file was
 * cleared before its device came for it.
 */
export function seen(d: Download, here: Here, owner: Owner | null = null, device = deviceId()): Seen {
  const mine = forHere(d, device);
  const kept = mine ? (here.all.find((k) => k.id === d.id) ?? null) : null;
  const base = { download: d, mine, owner, kept, pct: null, needs: null };
  if (d.state === "failed") return { ...base, shown: "failed" };
  if (kept?.state === "on_device") return { ...base, shown: "on_device" };
  if (mine && here.room.has(d.id)) return { ...base, shown: "room", needs: here.room.get(d.id) ?? null };
  const fetching = d.state === "ready" || d.state === "collecting";
  if (mine && (here.collecting === d.id || (fetching && kept?.state === "collecting")))
    return {
      ...base,
      shown: "collecting",
      pct: kept ? Math.floor((kept.have / Math.max(1, kept.chunks.length)) * 100) : 0,
    };
  if (d.state === "on_device") return { ...base, shown: "on_device" };
  if (d.state === "collecting" && !mine)
    return {
      ...base,
      shown: "collecting",
      pct: fetchedPct(d),
    };
  if (d.state === "ready" || d.state === "collecting") return { ...base, shown: "ready" };
  if (d.state === "waiting") return { ...base, shown: "waiting" };
  if (d.state === "converting") return { ...base, shown: "converting", pct: Math.floor((d.progress ?? 0) * 100) };
  return { ...base, shown: "queued" };
}

/** How much of a download its device has fetched, in whole percent. */
export const fetchedPct = (d: { bytes?: number | null; fetched_bytes?: number | null }) =>
  d.bytes ? Math.min(100, Math.floor(((d.fetched_bytes ?? 0) / d.bytes) * 100)) : 0;

// ---- Devices' names ----

/** A device's short name, for a sentence: "iPhone" of "iPhone · Bosh app"; an app's "Swiftfin on iPad"; one chosen as it is. */
export function shortOf(d: { name: string; own_name?: string; kind: DownloadDevice["kind"] }): string {
  if (d.own_name !== undefined && d.name !== d.own_name) return d.name;
  const [first, second] = d.name.split(" · ");
  // A name with no " · " in it was given by someone: as it is.
  if (second === undefined) return d.name;
  return d.kind === "app" ? t("downloads:device.appOn", { app: first, device: second }) : (first ?? d.name);
}

/** Whether another device has the same name, so each is told apart by when it last opened Bosh. */
export function hasTwin<D extends { id: string; name: string }>(
  d: D,
  devices: D[],
  of: (d: D) => string = (x) => x.name,
) {
  return devices.some((o) => o.id !== d.id && of(o) === of(d));
}

/**
 * Another of the same name, told apart by when it last opened Bosh; where
 * that's the same too, numbered: by id, so each keeps its number from one
 * look to the next (there's no record of when a device was added).
 */
function twinNote(d: DownloadDevice, devices: DownloadDevice[], of: (d: DownloadDevice) => string): string | null {
  if (!hasTwin(d, devices, of)) return null;
  const when = ago(d.seen);
  const same = devices.filter((o) => of(o) === of(d) && ago(o.seen) === when).map((o) => o.id);
  if (same.length < 2) return t("downloads:device.opened", { when });
  const count = same.sort().indexOf(d.id) + 1;
  return t("downloads:device.openedNth", { when, count, ordinal: true });
}

/** A device's name as the person knows it, by its id: "iPhone · Bosh app (opened 3 weeks ago)" beside another of its name. */
export function longName(device: string, devices: DownloadDevice[] | undefined): string {
  const d = devices?.find((x) => x.id === device);
  if (!d) return t("downloads:anotherDevice");
  const note = twinNote(d, devices ?? [], (x) => x.name);
  return note ? `${d.name} (${note})` : d.name;
}

/**
 * What tells a device from another of its name, as a line of its own:
 * "Opened 23 minutes ago", "2nd, opened this minute"; null where no other
 * has its name.
 */
export function twinLine(device: string, devices: DownloadDevice[] | undefined): string | null {
  const d = devices?.find((x) => x.id === device);
  const note = d ? twinNote(d, devices ?? [], (x) => x.name) : null;
  return note ? note.charAt(0).toLocaleUpperCase() + note.slice(1) : null;
}

/**
 * A device's short name by its id, with nothing to tell it from another of
 * its name: for the control's few words ("On Mac"), where the menu under
 * it says which.
 */
export function plainName(device: string, devices: DownloadDevice[] | undefined): string {
  const d = devices?.find((x) => x.id === device);
  return d ? shortOf(d) : t("downloads:anotherDevice");
}

/** A device's short name by its id, for a sentence: "iPad", "iPhone (opened 3 weeks ago)". */
export function shortName(device: string, devices: DownloadDevice[] | undefined): string {
  const d = devices?.find((x) => x.id === device);
  if (!d) return t("downloads:anotherDevice");
  const note = twinNote(d, devices ?? [], shortOf);
  return note ? `${shortOf(d)} (${note})` : shortOf(d);
}

/**
 * Where else the profile downloads: whether it may on every device that
 * keeps them, and the short names of the others it may, this one left out.
 */
export function whereElse(devices: DownloadDevice[] | undefined): { anyDevice: boolean; names: string[] } {
  const all = keepers(devices);
  const me = deviceId();
  return {
    anyDevice: all.every((d) => d.may_download),
    names: all.filter((d) => d.id !== me && d.may_download).map((d) => shortName(d.id, devices)),
  };
}

/** Why a download failed, in a sentence, from the server's reason. */
export function whyFailed(error: string | null | undefined): string {
  switch (error) {
    case "conversion":
      return t("downloads:failed.conversion");
    case "gave_up":
      return t("downloads:failed.gaveUp");
    case "no_room":
      return t("downloads:failed.noRoom");
    case "copy_gone":
      return t("downloads:failed.copyGone");
    case "not_allowed":
      return t("downloads:failed.notAllowed");
    case "device":
      return t("downloads:failed.device");
    default:
      return t("downloads:failed.other");
  }
}

/** "Alex’s", as English says whose. */
export const whose = (name: string) => t("downloads:whose", { name });
