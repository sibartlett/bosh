// What this device keeps of its downloads (specs/web.md#offline-downloads):
// a record of each in IndexedDB, and its file, subtitles and pictures in
// the Origin Private File System, the browser's private storage for the
// site, which the person reaches only through Bosh. Nothing is ever handed
// to the device as a file.
//
// The file is kept as its chunks, one stored file each, written as each
// arrives and is checked: a cut resumes from the last whole chunk, and no
// chunk is ever written twice. Played, the chunks are one Blob of the
// stored files, which the browser reads from storage as it plays.
//
// Written against what pages and workers share (IndexedDB, the storage
// manager), so the service worker can keep what a Background Fetch
// brought, and the tests can stand fakes in.

/** A size from the ladder. */
export type Rung = "1080p" | "720p" | "540p" | "360p";
/** A download's size: from the ladder, or the copy's own video as it is. */
export type Size = Rung | "original";

/** Where a kept download is, on this device. */
export type KeptState =
  /** Its chunks are coming. */
  | "collecting"
  /** All of it is here, checked, and the server told. */
  | "on_device"
  /** Removed here, its files gone: kept until the server has heard of it. */
  | "removed";

/** A text subtitle kept beside the file. */
export interface KeptSubtitle {
  track: number;
  /** Its language, as an ISO 639 code, where it says. */
  language: string | null;
}

/** A download kept on this device: what the Downloads page and the offline player need, with no server. */
export interface Kept {
  /** The server's download id. */
  id: string;
  /** Whose it is: only that profile sees it (and one that manages the account's downloads). */
  account: string;
  profile: string;
  work: string;
  copy: string;
  size: Size;
  /** Absent on downloads from an older server. */
  attempt?: string;
  /** Only the hash-covered prefix is known. Its length is never a final size. */
  partial?: boolean;
  /** Repeated bad hashes on this prefix. Retry only on a new attempt or the finished file. */
  waitForFile?: boolean;
  /** The report may have reached the server even if its answer never arrived. */
  verified?: boolean;
  /** The file's size, in bytes, or the available prefix while converting. */
  bytes: number;
  chunkBytes: number;
  /** Each chunk's SHA-256, lowercase hex, in order. */
  chunks: string[];
  /** How many chunks are here and checked, from the first. */
  have: number;
  state: KeptState;
  /** When it was asked for, in ms since 1970: newest first on the page. */
  asked: number;
  /** Until when it plays with no check-in, in ms since 1970: its profile's offline limit, else for good. */
  keepUntil: number;
  /** The days its profile's offline limit gives at a time, where it has one. */
  limitDays?: number | null;
  /** Where this device removes downloads once watched: the position, in ms, past which it's watched. */
  watchedFrom?: number | null;
  /** Where it counts as watched, in ms, whether or not it's removed then. */
  finishedFrom?: number | null;
  subtitles: KeptSubtitle[];
  /** The audio's language, as asked for. */
  audio: string | null;
  /** The work's title; an episode's own. Empty for one collected from another profile's session, which isn't told it: filled in at its own profile's next check-in. */
  title: string;
  /** An episode's show, season and number, and the numbers of the others in its row, for two in one file. */
  show: {
    id: string;
    title: string;
    season: number | null;
    number: number | null;
    also_numbers?: number[];
  } | null;
  durationMs: number | null;
  /** Where the profile had got to, in ms. */
  resumeMs: number | null;
  /** Whether it was watched before, as the server last said, or here since. */
  watched?: boolean;
  /** Whether that place is an old rewatch's, as the server last said, which an episode come to in turn doesn't go on from (inTurn.ts). */
  oldRewatch?: boolean;
  /** Whether a picture is kept: a film's poster, an episode's still. */
  art: boolean;
  /** For an episode, whether its show's poster is kept. */
  showArt: boolean;
}

/** What was played offline, to send once Bosh answers (`POST /devices/{id}/played`). */
export interface Played {
  profile: string;
  work: string;
  copy: string;
  positionMs: number;
  /** How long it played, in ms, all told. */
  playedMs: number;
  /** When it was last watched, in ms since 1970. */
  at: number;
}

const DB = "bosh-downloads";
const DOWNLOADS = "downloads";
const PLAYED = "played";

let opening: Promise<IDBDatabase> | null = null;

/** The database, opened once. */
function db(): Promise<IDBDatabase> {
  opening ??= new Promise((resolve, reject) => {
    const asked = indexedDB.open(DB, 1);
    asked.onupgradeneeded = () => {
      const made = asked.result;
      made.createObjectStore(DOWNLOADS, { keyPath: "id" }).createIndex("profile", "profile");
      made.createObjectStore(PLAYED, { keyPath: ["profile", "work"] }).createIndex("profile", "profile");
    };
    asked.onsuccess = () => {
      // Another tab's newer build may ask to upgrade it: this one lets go.
      asked.result.onversionchange = () => {
        asked.result.close();
        opening = null;
      };
      resolve(asked.result);
    };
    asked.onerror = () => {
      opening = null;
      reject(asked.error ?? new Error("IndexedDB refused"));
    };
  });
  return opening;
}

/** A request's answer, as a promise. */
export function done<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("IndexedDB refused"));
  });
}

async function store(name: string, mode: IDBTransactionMode = "readonly"): Promise<IDBObjectStore> {
  return (await db()).transaction(name, mode).objectStore(name);
}

/** A profile's kept downloads, the newest asked first. */
export async function keptOf(profile: string): Promise<Kept[]> {
  const all = await done((await store(DOWNLOADS)).index("profile").getAll(profile));
  return (all as Kept[]).sort((a, b) => b.asked - a.asked);
}

/** Every kept download of an account's, whichever profile's. */
export async function keptOfAccount(account: string): Promise<Kept[]> {
  return ((await done((await store(DOWNLOADS)).getAll())) as Kept[]).filter((k) => k.account === account);
}

/** Every kept download that isn't `account`'s. */
export async function keptOfOthers(account: string): Promise<Kept[]> {
  return ((await done((await store(DOWNLOADS)).getAll())) as Kept[]).filter((k) => k.account !== account);
}

export async function keptById(id: string): Promise<Kept | undefined> {
  return (await done((await store(DOWNLOADS)).get(id))) as Kept | undefined;
}

export async function keep(kept: Kept): Promise<void> {
  await done((await store(DOWNLOADS, "readwrite")).put(kept));
}

/**
 * What's changed of a download, kept while it's kept here still: gone since
 * (removed, or its account's no longer the browser's), it stays gone, and
 * what was written of it meanwhile goes too. Whether it was there; one transaction.
 */
export async function keepIfHere(kept: Kept): Promise<boolean> {
  const downloads = await store(DOWNLOADS, "readwrite");
  const now = (await done(downloads.get(kept.id))) as Kept | undefined;
  if (now && now.state !== "removed") {
    if (now.attempt !== kept.attempt) return false;
    await done(downloads.put(kept));
    return true;
  }
  await removeFolder(kept.id);
  return false;
}

/** A kept download gone: its record, its files. */
export async function forget(id: string): Promise<void> {
  await done((await store(DOWNLOADS, "readwrite")).delete(id));
  await removeFolder(id);
}

/** What a profile played offline, still to send. */
export async function playedOf(profile: string): Promise<Played[]> {
  return (await done((await store(PLAYED)).index("profile").getAll(profile))) as Played[];
}

/** Keeps where a play got to, adding to how long it played: one transaction. */
export async function notePlayed(played: Played): Promise<void> {
  const plays = await store(PLAYED, "readwrite");
  const was = (await done(plays.get([played.profile, played.work]))) as Played | undefined;
  await done(plays.put({ ...played, playedMs: (was?.playedMs ?? 0) + played.playedMs }));
}

/** A play's copy, told once its download's check-in says it: where the play had none. */
export async function tellPlayedCopy(profile: string, work: string, copy: string): Promise<void> {
  const plays = await store(PLAYED, "readwrite");
  const now = (await done(plays.get([profile, work]))) as Played | undefined;
  if (now && !now.copy) await done(plays.put({ ...now, copy }));
}

/**
 * What's left to send of `now` once `play` was: null when that was all of
 * it. Played again since (a later `at`), it goes in whole, without the time
 * the server `counted` already, which it does only for a play that finished.
 */
export function leftToSend(now: Played, play: Played, counted: boolean): Played | null {
  if (now.at <= play.at) return null;
  return counted ? { ...now, playedMs: Math.max(0, now.playedMs - play.playedMs) } : now;
}

/** Sent, those of `counted` works finished: what's left of each stays ({@link leftToSend}); one transaction. */
export async function sentPlayed(sent: Played[], counted?: Set<string>): Promise<void> {
  const plays = await store(PLAYED, "readwrite");
  for (const play of sent) {
    const now = (await done(plays.get([play.profile, play.work]))) as Played | undefined;
    if (!now) continue;
    const left = leftToSend(now, play, !!counted?.has(play.work));
    if (left) await done(plays.put(left));
    else await done(plays.delete([play.profile, play.work]));
  }
}

// ---- Files, in the Origin Private File System ----

/** Every download's folder, under one of the site's own. */
const ROOT = "downloads";

async function root(): Promise<FileSystemDirectoryHandle> {
  return (await navigator.storage.getDirectory()).getDirectoryHandle(ROOT, { create: true });
}

async function folder(id: string, create = true): Promise<FileSystemDirectoryHandle | null> {
  try {
    return await (await root()).getDirectoryHandle(id, { create });
  } catch {
    return null;
  }
}

/** A download's files gone, its record kept. */
export async function removeFiles(id: string): Promise<void> {
  await removeFolder(id);
}

async function removeFolder(id: string) {
  try {
    await (await root()).removeEntry(id, { recursive: true });
  } catch {
    // Never made, or gone already.
  }
}

/** Writes a file of a download's (a chunk, a subtitle, a picture) whole, replacing any before. */
export async function writeFile(id: string, name: string, data: BufferSource | Blob): Promise<void> {
  const dir = await folder(id);
  if (!dir) throw new Error("storage refused");
  const handle = await dir.getFileHandle(name, { create: true });
  const writable = await handle.createWritable();
  try {
    await writable.write(data);
    await writable.close();
  } catch (error) {
    await writable.abort().catch(() => undefined);
    throw error;
  }
}

/** One of a download's stored files, if it's there. */
export async function readFile(id: string, name: string): Promise<File | null> {
  try {
    const dir = await folder(id, false);
    return dir ? await (await dir.getFileHandle(name)).getFile() : null;
  } catch {
    return null;
  }
}

/** A chunk's file name. */
export const chunkName = (n: number) => `${String(n).padStart(6, "0")}.part`;

/** A subtitle track's file name. */
export const subtitleName = (track: number) => `subtitles-${track}.vtt`;

export const ART = "art";
export const SHOW_ART = "show-art";

/**
 * The whole file, as the player reads it: its chunks, one after another,
 * each read from storage as it's needed. Null when one's missing (the
 * browser cleared the storage).
 */
export async function wholeFile(kept: Kept): Promise<Blob | null> {
  const parts = await Promise.all(kept.chunks.map((_, n) => readFile(kept.id, chunkName(n))));
  if (parts.some((part) => !part)) return null;
  const blob = new Blob(parts as File[], { type: "video/mp4" });
  return blob.size === kept.bytes ? blob : null;
}

/** How many bytes a kept download holds here now. */
export const keptBytes = (kept: Kept) => Math.min(kept.bytes, kept.have * kept.chunkBytes);

/** Whether it plays here: all of it here, and not past its time. */
export function playable(kept: Kept, now = Date.now()): boolean {
  return kept.state === "on_device" && kept.keepUntil > now;
}

/** Whether it's past its profile's offline limit: it stays listed, unplayable, until Bosh is reached. */
export function locked(kept: Kept, now = Date.now()): boolean {
  return kept.state === "on_device" && kept.keepUntil <= now;
}

/** Until when what's here plays, where an offline limit holds it: the earliest of the profile's. */
export function limitOf(kept: Kept[]): { until: number; days: number | null } | null {
  const held = kept.filter((k) => k.state === "on_device" && k.keepUntil < Number.MAX_SAFE_INTEGER);
  if (!held.length) return null;
  const first = held.reduce((a, b) => (a.keepUntil <= b.keepUntil ? a : b));
  return { until: first.keepUntil, days: first.limitDays ?? null };
}
