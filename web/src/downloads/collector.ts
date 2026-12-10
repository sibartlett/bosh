// Collecting (specs/web.md#offline-downloads): this device says what it is
// (`PUT /devices/{id}`), checks in (`GET /devices/{id}/downloads`) as the
// app opens, comes back online or is shown again, and when the server says
// a download changed; then does what the check-in says, oldest asked
// first, one file at a time: collects, keeps, removes. What was played
// offline goes back first. Chunks are fetched and checked as chunks.ts
// says; Background Fetch carries a file on with the app closed where the
// browser has it (background.ts).
import { useEffect, useSyncExternalStore } from "react";
import { useNavigate } from "react-router";
import { api, call, Failure, type Me } from "../api";
import { deviceId } from "../profile";
import type { components } from "../schema";
import { FILED, handOver, inBackground, stopBackground } from "./background";
import { collectChunks, Mismatch } from "./chunks";
import { deviceName, noteLastHere } from "./device";
import { OPEN, pathOf } from "./nudges";
import { keepSubscribed, leavePush } from "./push";
import {
  ART,
  forget,
  keep,
  keptBytes,
  keptOf,
  keptOfAccount,
  playedOf,
  removeFiles,
  SHOW_ART,
  sentPlayed,
  subtitleName,
  writeFile,
  type Kept,
} from "./kept";

type CheckIn = components["schemas"]["CheckInView"];
type CheckedIn = components["schemas"]["CheckedInDownloadView"];
type FileToCollect = components["schemas"]["DownloadFileView"];

/** What the page shows of this device's downloads: what's kept, and how collecting goes. */
export interface Here {
  /** The profile's kept downloads, the newest asked first. */
  kept: Kept[];
  /** Downloads waiting for room here, by id, with the bytes they need. */
  room: Map<string, number>;
  /** The one coming now, if any. */
  collecting: string | null;
  /** Free here, as the browser says, in bytes; null where it doesn't. */
  free: number | null;
  /** Bosh's own use here, in bytes. */
  used: number;
  /** Whether the browser promised to keep the site's storage. */
  persisted: boolean | null;
  /** Read at least once. */
  read: boolean;
  /** Whose they are, once read. */
  profile: string | null;
}

const empty: Here = {
  kept: [],
  room: new Map(),
  collecting: null,
  free: null,
  used: 0,
  persisted: null,
  read: false,
  profile: null,
};

let here: Here = empty;
const watchers = new Set<() => void>();
const show = (next: Partial<Here>) => {
  here = { ...here, ...next };
  watchers.forEach((changed) => changed());
};

const watch = (changed: () => void) => {
  watchers.add(changed);
  return () => void watchers.delete(changed);
};

/** This device's downloads now, drawn again as they change. */
export function useHere(): Here {
  return useSyncExternalStore(watch, () => here);
}

/** One thing of them, drawn again only when it changes; `of` gives a value compared by identity. */
export function useHereOf<T>(of: (here: Here) => T): T {
  return useSyncExternalStore(watch, () => of(here));
}

/** Who collects: the profile signed in, on this device. */
interface Who {
  account: string;
  profile: string;
}
let who: Who | null = null;
let running: Promise<void> | null = null;
let again = false;
/** Downloads handed to the browser to fetch in the background, this session. */
const handedOver = new Set<string>();

/** Reads the profile's kept downloads and the storage again, for the page. */
export async function readHere(profile = who?.profile): Promise<void> {
  // No one's downloads (opened offline, with no one signed in here before): none.
  if (!profile) return show({ ...empty, read: true });
  const kept = await keptOf(profile).catch(() => [] as Kept[]);
  let free: number | null = null;
  try {
    const estimate = await navigator.storage.estimate();
    if (estimate.quota !== undefined && estimate.usage !== undefined)
      free = Math.max(0, estimate.quota - estimate.usage);
  } catch {
    // Not said.
  }
  let persisted: boolean | null = null;
  try {
    persisted = await navigator.storage.persisted();
  } catch {
    // Not said.
  }
  const used = kept.reduce((sum, k) => sum + keptBytes(k), 0);
  show({ kept, free, used, persisted, read: true, profile });
}

/**
 * Starts collecting for `me` on this device, which keeps downloads: says
 * what it is, and checks in now and whenever it should again. Returns the
 * way to stop.
 */
export function startCollecting(me: Me): () => void {
  who = { account: me.account.id, profile: me.profile.id };
  // Opened offline later, these are the downloads to show, and whose server it is.
  noteLastHere({ account: me.account.id, profile: me.profile.id, owner: me.server.owner ?? null });
  here = empty;
  // Kept by the browser when it's short of room, where it agrees; then read, saying whether it did.
  void Promise.resolve(navigator.storage?.persist?.())
    .catch(() => undefined)
    .then(() => readHere());
  // Said once; asked again at the next wake should it not have been heard.
  let registered: Promise<boolean> | null = null;
  let subscribed = false;
  const wake = () => {
    registered ??= call(
      api.PUT("/api/v1/devices/{id}", {
        params: { path: { id: deviceId() } },
        body: { name: deviceName(), keeps_downloads: true },
      }),
    ).then(
      () => true,
      () => false,
    );
    void registered.then((ok) => {
      if (!ok) {
        registered = null;
        return;
      }
      // Nudges, subscribed again should they have lapsed: once a start, now the server knows the device.
      if (!subscribed) {
        subscribed = true;
        void keepSubscribed();
      }
      return checkIn();
    });
  };
  wake();
  const shown = () => {
    if (document.visibilityState === "visible") wake();
  };
  window.addEventListener("online", wake);
  document.addEventListener("visibilitychange", shown);
  // The worker filed a file fetched in the background (background.ts).
  const filed = (event: MessageEvent<unknown>) => {
    if ((event.data as { type?: unknown } | null)?.type === FILED) wake();
  };
  navigator.serviceWorker?.addEventListener("message", filed);
  window.addEventListener(CHANGED, wake);
  const mine = who;
  return () => {
    window.removeEventListener("online", wake);
    document.removeEventListener("visibilitychange", shown);
    window.removeEventListener(CHANGED, wake);
    navigator.serviceWorker?.removeEventListener("message", filed);
    if (who === mine) who = null;
  };
}

/**
 * A nudge tapped while Bosh is open (nudges.ts's `openAt`): the worker
 * shows this window and asks it to go to the nudge's page, Downloads,
 * where it checks in and collects.
 */
export function useOpenedFromNudges() {
  const navigate = useNavigate();
  useEffect(() => {
    const worker = globalThis.navigator?.serviceWorker;
    if (!worker) return;
    const opened = (event: MessageEvent<unknown>) => {
      const data = event.data as { type?: unknown; link?: unknown } | null;
      if (data?.type !== OPEN) return;
      void navigate(pathOf(data.link));
      window.dispatchEvent(new Event(CHANGED));
    };
    worker.addEventListener("message", opened);
    return () => worker.removeEventListener("message", opened);
  }, [navigate]);
}

/** The event the shell's stream sends on `conversion_changed`: a check-in follows. */
export const CHANGED = "bosh-downloads-changed";

/** Asks for a check-in: one at a time, and one more if asked meanwhile. */
export function checkIn(): Promise<void> {
  if (running) {
    again = true;
    return running;
  }
  running = (async () => {
    do {
      again = false;
      await checkInOnce().catch(() => undefined);
    } while (again && who);
  })().finally(() => {
    running = null;
  });
  return running;
}

/**
 * The device's check-in. A device removed elsewhere (or forgotten) is
 * unknown to the server: it says so again, as a new one, and checks in.
 */
async function checkedIn(device: string): Promise<CheckIn> {
  const ask = () => call(api.GET("/api/v1/devices/{id}/downloads", { params: { path: { id: device } } }));
  try {
    return await ask();
  } catch (error) {
    if (!(error instanceof Failure && error.status === 404)) throw error;
    await call(
      api.PUT("/api/v1/devices/{id}", {
        params: { path: { id: device } },
        body: { name: deviceName(), keeps_downloads: true },
      }),
    );
    return ask();
  }
}

async function checkInOnce() {
  const mine = who;
  if (!mine) return;
  const device = deviceId();
  // The session may be another profile's now (switched in another tab): its check-in isn't ours.
  const me = await call(api.GET("/api/v1/me"));
  if (me.account.id !== mine.account || me.profile.id !== mine.profile || who !== mine) return;
  // What was played offline, first.
  await sendPlayed(mine.profile);
  const answer = await checkedIn(device);
  if (who !== mine) return;
  const kept = new Map((await keptOf(mine.profile)).map((k) => [k.id, k]));
  const told = new Set<string>();
  const toCollect: CheckedIn[] = [];
  for (const entry of answer.downloads) {
    const id = entry.download.id;
    told.add(id);
    const mineHere = kept.get(id);
    // Removed here while Bosh couldn't be reached: told now.
    if (mineHere?.state === "removed") {
      await removedEverywhere(id);
      await forget(id);
      continue;
    }
    switch (entry.action) {
      case "collect":
        toCollect.push(entry);
        break;
      case "keep":
        if (mineHere?.state === "on_device") {
          // Played on, its offline limit (if it ran out) counted again from now.
          mineHere.keepUntil = playsUntil(answer);
          await keep(mineHere);
        } else if (!mineHere) {
          // The server thinks it's here, but it isn't (the browser cleared the storage).
          await report(id, "failed");
        }
        break;
      case "remove":
        if (mineHere) await forget(id);
        await report(id, "removed");
        break;
      default:
        // Waiting, or failed and ended: nothing kept of it stays.
        if (mineHere && mineHere.state !== "on_device") await forget(id);
    }
  }
  // Kept here, but no longer the server's (canceled, its device forgotten, or ended long ago): gone.
  for (const id of kept.keys()) if (!told.has(id)) await forget(id);
  if (who !== mine) return;
  await readHere(mine.profile);
  for (const entry of toCollect) {
    if (who !== mine) return;
    await collect(mine, entry, playsUntil(answer), kept.get(entry.download.id));
  }
  if (who !== mine) return;
  show({ collecting: null });
  await readHere(mine.profile);
}

/**
 * Until when what's here plays: the profile's offline limit from this
 * check-in, or, without one, as long as it's kept. (DL4c shows it.)
 */
function playsUntil(answer: CheckIn): number {
  return answer.play_until ?? Number.MAX_SAFE_INTEGER;
}

/** Sends what `profile` played offline, the oldest 500 at a time. */
async function sendPlayed(profile: string) {
  const plays = (await playedOf(profile)).slice(0, 500);
  if (!plays.length) return;
  await call(
    api.POST("/api/v1/devices/{id}/played", {
      params: { path: { id: deviceId() } },
      body: {
        plays: plays.map((p) => ({
          work: p.work,
          copy: p.copy,
          position_ms: Math.round(p.positionMs),
          played_ms: Math.round(p.playedMs),
          at: Math.min(p.at, Date.now()),
        })),
      },
    }),
  );
  // Where each got to stays with its download, so the player starts there once the play's sent.
  const last = new Map(plays.map((p) => [p.work, p.positionMs]));
  for (const k of await keptOf(profile)) {
    const at = last.get(k.work);
    if (at !== undefined && k.resumeMs !== at) await keep({ ...k, resumeMs: at });
  }
  await sentPlayed(plays);
}

/**
 * Signing out here (specs/web.md#offline-downloads): collecting stops,
 * what was played offline is sent while the session lasts, then `signOut`
 * runs; once it has, the account's downloads leave this browser, and
 * opened offline it shows none. Should it fail, collecting goes on.
 */
export async function leaveHere<T>(account: string | undefined, signOut: () => Promise<T>): Promise<T> {
  const mine = who;
  who = null;
  // The file coming in stops at its next chunk; signing out waits a few seconds for it at most.
  const late = running;
  let timer: ReturnType<typeof setTimeout> | undefined;
  await Promise.race([late?.catch(() => undefined), new Promise((done) => (timer = setTimeout(done, 3000)))]);
  clearTimeout(timer);
  if (mine) await sendPlayed(mine.profile).catch(() => undefined);
  const pushBack = await leavePush().catch(() => null);
  let out: T;
  try {
    out = await signOut();
  } catch (error) {
    // Put back without holding up the error: sent again in the background.
    void pushBack?.().catch(() => undefined);
    if (mine && !who) {
      who = mine;
      void checkIn();
    }
    throw error;
  }
  const forgetAccount = async () => {
    if (!account || who?.account === account) return;
    for (const k of await keptOfAccount(account).catch(() => [] as Kept[])) {
      // One the browser's fetching stops first, so the worker files nothing of it after.
      if (k.state === "collecting") await stopBackground(k.id);
      await forget(k.id).catch(() => undefined);
    }
  };
  await forgetAccount();
  // A chunk still coming when it was waited for: forgotten again once it's in.
  void late?.finally(forgetAccount);
  noteLastHere(null);
  here = empty;
  show({});
  return out;
}

/** Tells the server what became of a download here; a refusal (already ended) is fine. */
async function report(download: string, state: "on_device" | "removed" | "failed") {
  await api
    .PUT("/api/v1/devices/{id}/downloads/{download}", {
      params: { path: { id: deviceId(), download } },
      body: { state },
    })
    .catch(() => undefined);
}

/** Room for `bytes` more here, as the browser says; true where it doesn't say. */
async function roomFor(bytes: number): Promise<boolean> {
  try {
    const { quota, usage } = await navigator.storage.estimate();
    if (quota === undefined || usage === undefined) return true;
    return quota - usage >= bytes;
  } catch {
    return true;
  }
}

/** One download's file, subtitles and pictures, collected; reported once it's whole. */
async function collect(mine: Who, entry: CheckedIn, keepUntil: number, known: Kept | undefined) {
  const file = entry.file;
  const d = entry.download;
  if (!file) return;
  let k = known;
  if (k?.state === "on_device") return report(d.id, "on_device");
  const total = file.bytes;
  const need = total - (k ? Math.min(total, k.have * k.chunkBytes) : 0);
  if (!(await roomFor(need))) {
    const room = new Map(here.room);
    room.set(d.id, need);
    show({ room });
    return;
  }
  if (here.room.has(d.id)) {
    const room = new Map(here.room);
    room.delete(d.id);
    show({ room });
  }
  // A file whose chunks changed (made again) starts again.
  if (k && (k.bytes !== total || k.chunkBytes !== file.chunk_bytes || k.chunks.join() !== file.chunks.join())) {
    await forget(k.id);
    k = undefined;
  }
  if (!k) {
    try {
      k = await describe(mine, d, file, keepUntil);
    } catch {
      return;
    }
  }
  if (who !== mine) return;
  show({ collecting: d.id });
  // Where the browser can carry it on with the app closed, it does, from the start; once
  // a session, so one it gave up on is fetched here.
  if (k.have === 0 && !handedOver.has(k.id)) {
    handedOver.add(k.id);
    if (await handOver(k, file.url, total)) return;
  }
  if (await inBackground(k.id)) return;
  try {
    const result = await collectChunks(k, file.url, {
      // Drawn from what's in hand, not read again: a chunk at a time.
      progress: (now) => {
        if (who === mine) drawCollecting(now);
      },
      stopped: () => who !== mine,
    });
    if (result === "stopped") return;
    await finish(k, file);
  } catch (error) {
    if (error instanceof Mismatch) {
      await report(d.id, "failed");
      await forget(d.id);
    }
    // Gone (the key ran out) or the network: what came stays, and the next check-in goes on.
  }
}

/** A download coming in, drawn on the page as each chunk is kept. */
function drawCollecting(now: Kept) {
  const kept = here.kept.map((k) => (k.id === now.id ? { ...now } : k));
  if (!kept.some((k) => k.id === now.id)) kept.unshift({ ...now });
  show({ kept, used: kept.reduce((sum, k) => sum + keptBytes(k), 0) });
}

/** Its subtitles, then the server told it's whole. */
export async function finish(k: Kept, file: FileToCollect) {
  for (const subtitle of file.subtitles) {
    const answer = await fetch(subtitle.url, { cache: "no-store", credentials: "omit" });
    if (!answer.ok) throw new Error(`subtitles answered ${answer.status}`);
    await writeFile(k.id, subtitleName(subtitle.track), await answer.blob());
  }
  k.state = "on_device";
  await keep(k);
  await report(k.id, "on_device");
  // Shown, unless they signed out meanwhile.
  if (who?.profile === k.profile) await readHere(k.profile);
}

/** The record of a download about to be collected: what the page and the player need offline. */
async function describe(
  mine: Who,
  d: components["schemas"]["DownloadView"],
  file: FileToCollect,
  keepUntil: number,
): Promise<Kept> {
  const work = await call(api.GET("/api/v1/works/{id}", { params: { path: { id: d.work } } }));
  const show = work.show ?? null;
  const k: Kept = {
    id: d.id,
    account: mine.account,
    profile: mine.profile,
    work: d.work,
    copy: d.copy,
    size: d.size,
    bytes: file.bytes,
    chunkBytes: file.chunk_bytes,
    chunks: file.chunks,
    have: 0,
    state: "collecting",
    asked: d.asked,
    keepUntil,
    subtitles: file.subtitles.map((s) => ({ track: s.track, language: s.language ?? null })),
    audio: null,
    title: work.title,
    show: show ? { id: show.id, title: show.title, season: show.season ?? null, number: show.number ?? null } : null,
    durationMs: work.duration_ms ?? null,
    resumeMs: work.resume?.position_ms ?? null,
    art: false,
    showArt: false,
  };
  // The pictures the page shows: a film's poster; an episode's still, and its show's poster.
  let still = show ? null : (work.poster?.address ?? null);
  let showPoster: string | null = null;
  if (show && show.season != null) {
    const [season, showWork] = await Promise.all([
      call(
        api.GET("/api/v1/shows/{id}/seasons/{number}", { params: { path: { id: show.id, number: show.season } } }),
      ).catch(() => null),
      call(api.GET("/api/v1/works/{id}", { params: { path: { id: show.id } } })).catch(() => null),
    ]);
    still = season?.episodes.find((e) => e.id === d.work)?.still?.address ?? work.backdrop?.address ?? null;
    showPoster = showWork?.poster?.address ?? null;
  }
  [k.art, k.showArt] = await Promise.all([keepPicture(k.id, ART, still), keepPicture(k.id, SHOW_ART, showPoster)]);
  await keep(k);
  return k;
}

async function keepPicture(id: string, name: string, address: string | null): Promise<boolean> {
  if (!address) return false;
  try {
    const answer = await fetch(address, { credentials: "same-origin" });
    if (!answer.ok) return false;
    await writeFile(id, name, await answer.blob());
    return true;
  } catch {
    return false;
  }
}

/**
 * The person removed a download: canceled on the server (so it isn't
 * made again), then reported gone from here.
 */
async function removedEverywhere(id: string) {
  await api.DELETE("/api/v1/conversions/{id}", { params: { path: { id } } }).catch(() => undefined);
  await report(id, "removed");
}

/**
 * Try again: asked anew with its copy (unless that went),
 * size and device, and the subtitles kept with it where it was here; then
 * the ended one goes, and this device checks in.
 */
export async function askAgain(d: components["schemas"]["DownloadView"], kept: Kept | null): Promise<void> {
  const subtitles = [...new Set((kept?.subtitles ?? []).flatMap((s) => (s.language ? [s.language] : [])))];
  const ask = (copy: string | undefined) =>
    call(
      api.POST("/api/v1/conversions", {
        body: {
          works: [d.work],
          ...(copy ? { copy } : {}),
          size: d.size,
          device: d.device,
          from: deviceId(),
          subtitles,
        },
      }),
    );
  // Its copy, unless that went (replaced, or gone from the library): then the server chooses.
  const copy = d.error === "copy_gone" ? undefined : d.copy;
  await ask(copy).catch((error: unknown) => {
    if (copy && error instanceof Failure && error.status === 404) return ask(undefined);
    throw error;
  });
  // Asked anew either way; the ended one goes where it can.
  await api.DELETE("/api/v1/conversions/{id}", { params: { path: { id: d.id } } }).catch(() => undefined);
  void checkIn();
}

/**
 * Removed on this device by the person: its files go at once; the server
 * is told now, or at the next check-in when it can't be reached.
 */
export async function removeHere(k: Kept, reachable: boolean): Promise<void> {
  if (reachable) {
    await forget(k.id);
    await removedEverywhere(k.id);
  } else {
    await removeFiles(k.id);
    await keep({ ...k, state: "removed", have: 0 });
  }
  await readHere(k.profile);
}

/** For tests: forgets who collects and what was shown. */
export function forgetCollecting() {
  who = null;
  running = null;
  again = false;
  here = empty;
}
