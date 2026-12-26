// Where a title's or a season's downloads are, as this device sees them:
// one for each device, and what the Download control says of them all
// (DESIGN.md#downloads).
import { t } from "../i18n";
import type { EpisodeInfo } from "../shows/episodes";
import type { Here } from "./collector";
import { goesLater, plainName, seen, type AccountDevice, type Download, type Seen } from "./data";
import { wordsOf, type Words } from "./words";

/** This device's first, where it keeps downloads; the rest as they come. */
const hereFirst = <T>(list: T[], mine: (x: T) => boolean, keeps: boolean): T[] =>
  keeps ? [...list.filter(mine), ...list.filter((x) => !mine(x))] : list;

/**
 * Which of one device's downloads of a work shows, as this device sees
 * them (a copy kept here before the server hears of it counts as there):
 * the one there, else one under way, else a failed one, else one it is to
 * remove.
 */
const rank = (s: Seen) => (s.shown === "on_device" ? 3 : s.shown === "failed" ? 1 : s.shown === "removing" ? 0 : 2);

/** On a device or coming to it: not failed, nor to be removed from it. */
export const isThere = (s: Seen) => s.shown !== "failed" && s.shown !== "removing";

/**
 * The best of each device's downloads, as this device sees them, by
 * `key` (a device, or a device and a work): first listed where two rank
 * the same.
 */
function bestOf(list: Download[], here: Here, key: (d: Download) => string): Seen[] {
  const best = new Map<string, Seen>();
  for (const d of list) {
    const s = seen(d, here);
    // Removed here, the server still to hear of it, or to be, with nothing kept: there no more.
    if (s.kept?.state === "removed" || (s.shown === "removing" && !goesLater(d))) continue;
    const had = best.get(key(d));
    if (!had || rank(s) > rank(had)) best.set(key(d), s);
  }
  return [...best.values()];
}

/**
 * The profile's downloads of `work`, as its menu lists them: one per
 * device (as `rank` has it), this device's first where it keeps them.
 */
export function downloadsOf(work: string, list: Download[] | undefined, here: Here, keeps: boolean): Seen[] {
  return hereFirst(
    bestOf(
      (list ?? []).filter((d) => d.work === work),
      here,
      (d) => d.device,
    ),
    (s) => s.mine,
    keeps,
  );
}

/**
 * What the control says of a work's downloads, this device first: its own
 * under way or done; else one other device's ("On Mac"), or how many
 * ("On 2 devices", "For 2 devices" while some are still coming); else the
 * failed one's; else where it's to be removed from.
 */
export function controlWords(
  of: Seen[],
  devices: AccountDevice[] | undefined,
  freeHere: number | null,
): { words: Words; shown: string } | null {
  if (!of.length) return null;
  const live = of.filter(isThere);
  const where = new Set(live.map((s) => s.download.device));
  const failed = live.length ? undefined : of.find((s) => s.shown === "failed");
  if (!live.length && !failed)
    return {
      words: {
        icon: "device",
        ring: null,
        label: removedFrom(
          of.map((s) => s.download.device),
          devices,
        ),
        short: t("downloads:other.removed"),
        pct: null,
        line: "",
      },
      shown: "removing",
    };
  const one = live.find((s) => s.mine) ?? (where.size === 1 ? live[0] : failed);
  if (one) return { words: wordsOf(one, devices, freeHere), shown: one.shown };
  const all = live.every((s) => s.shown === "on_device");
  return {
    words: {
      icon: all ? "downloaded" : "device",
      ring: null,
      label: t(all ? "downloads:state.onDevices" : "downloads:state.forDevices", { count: where.size }),
      pct: null,
      line: "",
    },
    shown: all ? "on_device" : "several",
  };
}

/** Where all that's left is to be removed: "Removed from iPad", or from how many. */
const removedFrom = (from: string[], devices: AccountDevice[] | undefined) =>
  from.length > 1
    ? t("downloads:state.removedFromDevices", { count: from.length })
    : t("downloads:state.removedFrom", { device: plainName(from[0]!, devices) });

/** The episodes a season's Download takes: aired, in the library, the first of any two in one file. */
export function downloadable(episodes: EpisodeInfo[]): EpisodeInfo[] {
  const seconds = new Set(episodes.flatMap((e) => (e.also ?? []).map((a) => a.id)));
  return episodes.filter((e) => !seconds.has(e.id) && e.available && e.state !== "missing" && e.state !== "to_air");
}

/**
 * A device's share of a season: its downloads of the season's episodes, one
 * each, none failed; or, with none of those, its failed ones; or, with none
 * of those either, only ones it's to remove.
 */
export interface SeasonShare {
  device: string;
  /** For this device. */
  mine: boolean;
  downloads: Download[];
  /** Its failed ones, and those the browser cleared, of episodes with none under way or done there. */
  failed: Download[];
  cleared: Download[];
  /** How many are on the device, and how many still coming. */
  done: number;
  coming: number;
}

/** Cleared here by the browser, whatever the server last heard: as if never asked for. */
const isCleared = (here: Here) => (s: Seen) =>
  s.mine && here.read && s.shown === "on_device" && s.kept?.state !== "on_device";

/** The downloads of `works` the browser cleared here, which new ones take the place of; the server sees to the failed. */
export const clearedOf = (list: Download[] | undefined, works: string[], here: Here): Download[] =>
  (list ?? []).filter((d) => works.includes(d.work) && isCleared(here)(seen(d, here)));

/**
 * Each device's share of a season, this device's first where it keeps
 * them, then as the server lists them, those where every one failed after,
 * and those with only some to be removed last.
 */
export function seasonShares(eps: EpisodeInfo[], list: Download[] | undefined, here: Here, keeps: boolean) {
  const works = new Set(eps.map((e) => e.id));
  // Each episode's best on each device, as a title's menu has it.
  const best = bestOf(
    (list ?? []).filter((d) => works.has(d.work)),
    here,
    (d) => `${d.device} ${d.work}`,
  );
  const cleared = isCleared(here);
  const shares = new Map<string, SeasonShare>();
  const shareOf = ({ download: { device }, mine }: Seen) => {
    const share = shares.get(device) ?? { device, mine, downloads: [], failed: [], cleared: [], done: 0, coming: 0 };
    shares.set(device, share);
    return share;
  };
  for (const s of best) {
    if (cleared(s) || !isThere(s)) continue;
    const share = shareOf(s);
    share.downloads.push(s.download);
    if (s.shown === "on_device") share.done++;
    else share.coming++;
  }
  // Those with none better on their device.
  for (const s of best) if (s.shown === "failed") shareOf(s).failed.push(s.download);
  for (const s of best) if (s.shown === "removing") shareOf(s);
  // With only what the browser cleared there, it's as if never asked for.
  for (const s of best) if (cleared(s)) shares.get(s.download.device)?.cleared.push(s.download);
  return hereFirst([...shares.values()], (x) => x.mine, keeps);
}

/** Whether some of the season is on a share's device or coming to it, rather than all of it failed or to be removed. */
export const isLive = (share: SeasonShare) => share.downloads.length > 0;

/** Whether some is there, coming or failed, rather than only to be removed. */
export const isTaken = (share: SeasonShare) => isLive(share) || share.failed.length > 0;

/**
 * What a season's control says, this device first, as a title's: its own
 * share ("3 of 6 downloaded"); else one other device's ("3 of 6 on iPad",
 * "On iPad"), or how many; else Download failed, where all asked for did;
 * else Removed from iPad, until it's gone from there; else Download season 5.
 */
export function seasonWords(every: SeasonShare[], count: number, number: number, devices: AccountDevice[] | undefined) {
  const shares = every.filter(isLive);
  // This device's share wherever the server lists it, else the one other device's.
  const first = shares.find((x) => x.mine) ?? (shares.length === 1 ? shares[0] : undefined);
  const none: { all: boolean; failed: boolean; coming: number; short?: string } = {
    all: false,
    failed: false,
    coming: 0,
  };
  if (!every.length)
    return {
      ...none,
      text: t("downloads:season.download", { number }),
      icon: { icon: "download", ring: null },
    } as const;
  if (!every.some(isTaken))
    return {
      ...none,
      text: removedFrom(
        every.map((x) => x.device),
        devices,
      ),
      short: t("downloads:other.removed"),
      icon: { icon: "device", ring: null },
    } as const;
  if (!shares.length)
    return {
      ...none,
      text: t("downloads:state.failed"),
      short: t("downloads:state.failedShort"),
      icon: { icon: "alert", ring: null },
      failed: true,
    } as const;
  if (!first) {
    const on = shares.every((x) => x.done === count);
    return {
      ...none,
      text: t(on ? "downloads:state.onDevices" : "downloads:state.forDevices", { count: shares.length }),
      icon: { icon: on ? "downloaded" : "device", ring: null },
      all: on,
    } as const;
  }
  const all = first.done === count;
  const device = first.mine ? null : plainName(first.device, devices);
  let text: string;
  if (all) text = device ? t("downloads:state.on", { device }) : t("downloads:season.allHere", { number });
  else if (device) text = t("downloads:season.someOn", { done: first.done, of: count, device });
  else text = t("downloads:season.someHere", { done: first.done, of: count });
  const icon: Pick<Words, "icon" | "ring"> = all
    ? { icon: "downloaded", ring: null }
    : { icon: null, ring: { pct: Math.round((first.done / count) * 100), arrow: true } };
  return { ...none, text, icon, all, coming: first.coming };
}
