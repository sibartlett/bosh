// The server's side of downloads, as the control, its menu and the
// Downloads page read it (DESIGN.md#downloads): the profile's downloads
// and the account's devices that keep them, each download's state as this
// device sees it, and the ladder's sizes.
import { api, call } from "../api";
import { t } from "../i18n";
import { deviceId } from "../profile";
import type { components } from "../schema";
import type { Here } from "./collector";
import { expired, type Kept, type Size } from "./kept";

export type Download = components["schemas"]["DownloadView"];
export type DownloadDevice = components["schemas"]["DownloadDeviceView"];

export const downloadsQuery = {
  queryKey: ["downloads", "list"],
  queryFn: () => call(api.GET("/api/v1/conversions")),
  // Converting moves on its own: the stream says when, and this keeps the bar going meanwhile.
  refetchInterval: (query: { state: { data?: { downloads: { state: string }[] } } }) =>
    query.state.data?.downloads.some((d) => d.state === "converting") ? 15_000 : false,
} as const;

export const devicesQuery = {
  queryKey: ["downloads", "devices"],
  queryFn: () => call(api.GET("/api/v1/devices")),
  // An app's device keeps its own copies: never a target here, nor among the others.
  select: (data: { devices: DownloadDevice[] }) => ({ ...data, devices: data.devices.filter((d) => d.kind !== "app") }),
  staleTime: 60_000,
} as const;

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
export type Shown = "queued" | "converting" | "waiting" | "collecting" | "room" | "on_device" | "expired" | "failed";

/** A download's state as this device sees it, its own collecting and storage beside the server's. */
export interface Seen {
  download: Download;
  shown: Shown;
  /** Its own. */
  mine: boolean;
  /** How far, 0 to 100, where it moves. */
  pct: number | null;
  /** What's kept of it here. */
  kept: Kept | null;
  /** For room: the bytes it needs. */
  needs: number | null;
}

export function seen(d: Download, here: Here, device = deviceId()): Seen {
  const mine = forHere(d, device);
  const kept = mine ? (here.kept.find((k) => k.id === d.id) ?? null) : null;
  const base = { download: d, mine, kept, pct: null, needs: null };
  if (d.state === "failed") return { ...base, shown: "failed" };
  if (kept && expired(kept)) return { ...base, shown: "expired" };
  if (kept?.state === "on_device") return { ...base, shown: "on_device" };
  if (mine && here.room.has(d.id)) return { ...base, shown: "room", needs: here.room.get(d.id) ?? null };
  if (mine && (d.state === "ready" || d.state === "collecting"))
    return {
      ...base,
      shown: "collecting",
      pct: kept ? Math.floor((kept.have / Math.max(1, kept.chunks.length)) * 100) : 0,
    };
  if (d.state === "on_device") return { ...base, shown: "on_device" };
  if (d.state === "ready" || d.state === "collecting") return { ...base, shown: "waiting" };
  if (d.state === "waiting") return { ...base, shown: mine ? "queued" : "waiting" };
  if (d.state === "converting") return { ...base, shown: "converting", pct: Math.floor((d.progress ?? 0) * 100) };
  return { ...base, shown: "queued" };
}

/** A device's name, by its id, from the account's. */
export function nameOf(device: string, devices: DownloadDevice[] | undefined): string {
  return devices?.find((d) => d.id === device)?.name ?? t("downloads:anotherDevice");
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
