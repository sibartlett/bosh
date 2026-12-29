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
import { api, BACKGROUND, call, Failure, usesServerTransport, type Me } from "../api";
import { begunFor, profileNow, profileTakenUp, takingUp } from "../askedAs";
import { deviceId } from "../profile";
import type { components } from "../schema";
import { sayWhatItIs, type Download } from "./data";
import { FILED, handOver, inBackground, stopBackground } from "./background";
import { collectChunks, downloadLock, Mismatch, verifiedCount } from "./chunks";
import { keepsNone, lastHere, noteLastHere } from "./device";
import { finishedAt } from "./inTurn";
import { OPEN, pathOf } from "./nudges";
import { onWorkerMessage } from "./workerMessages";
import { askPushAfresh, keepSubscribed, leavePush } from "./push";
import {
  ART,
  forget,
  keep,
  keepIfHere,
  keptBytes,
  keptById,
  keptOf,
  keptOfAccount,
  keptOfOthers,
  playedOf,
  removeFiles,
  SHOW_ART,
  sentPlayed,
  tellPlayedCopy,
  subtitleName,
  writeFile,
  type Kept,
} from "./kept";

type CheckIn = components["schemas"]["CheckInView"];
type OtherCheckedIn = components["schemas"]["OtherCheckedInView"];
type FileToCollect = components["schemas"]["DownloadFileView"];

/** What the page shows of this device's downloads: what's kept, and how collecting goes. */
export interface Here {
  /** The profile's kept downloads, the newest asked first. */
  kept: Kept[];
  /** Every profile's of the account kept here: the device keeps them all, each shown only to its own (and to one that manages). */
  all: Kept[];
  /** What each profile's take here, in bytes, by profile. */
  byProfile: Map<string, number>;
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
  all: [],
  byProfile: new Map(),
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

/**
 * This profile's downloads here, read now where nothing has yet: a player
 * opened at its address has no page that collects behind it.
 */
export async function keptBy(me: Pick<Me, "account" | "profile">): Promise<Kept[]> {
  if (here.profile !== me.profile.id) await readHere(me.profile.id, me.account.id);
  return here.kept;
}

/** Who collects: the profile signed in, on this device. */
interface Who {
  account: string;
  profile: string;
  /** For a play's end alone (`playEnded`), with no page behind the player to collect. */
  checksOnly?: boolean;
}
let who: Who | null = null;
let running: Promise<void> | null = null;
let again = false;
/** A play just ended (`playEnded`): the file coming in stops at its next chunk, so the check-in for it isn't put off, then goes on. */
let soon = false;
/** Signing out: nothing checks in until it's done, or has failed. */
let leaving = false;
/** Downloads removed on this device by this page: a check-in begun before doesn't keep them again. */
const removedHere = new Set<string>();
/** Those of them the server is being told of now. */
const telling = new Set<string>();
/** Another profile's removed here, that the server isn't to hear of from the one here now. */
const notTheirs = new Set<string>();
/** Moves on as the page is someone else's: what was being read for the one before isn't shown. */
let turn = 0;
/** The profile whose downloads the page shows, or is about to. */
let showing: string | null = null;
/** The account no other's downloads are kept beside, once this page has looked. */
let aloneHere: string | null = null;
let refresh: ReturnType<typeof setTimeout> | undefined;
/** Progress events need not reach this profile, and a slow transfer can miss the ready event. */
function checkLater(mine: Who, delay = 3000) {
  if (who !== mine || mine.checksOnly) return;
  clearTimeout(refresh);
  refresh = setTimeout(() => {
    if (who === mine) void checkIn();
  }, delay);
}

let retry: ReturnType<typeof setTimeout> | undefined;
/** How long until the server is told again of a removal it hasn't heard of. */
export const TELL_AGAIN_MS = 30_000;
/** Downloads handed to the browser to fetch in the background, this session. */
const handedOver = new Set<string>();

/** Reads the profile's kept downloads, the account's, and the storage again, for the page. */
export async function readHere(profile = who?.profile, account = who?.account): Promise<void> {
  showing = profile ?? null;
  // No one's downloads (opened offline, with no profile used here before): none.
  if (!profile) return show({ ...empty, read: true });
  const mine = turn;
  // The account's, read once; the profile's are among them.
  const all = await (account ? keptOfAccount(account) : keptOf(profile))
    .then((list) => list.sort((a, b) => b.asked - a.asked))
    .catch(() => [] as Kept[]);
  const kept = all.filter((k) => k.profile === profile);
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
  if (mine !== turn) return;
  show({ kept, all, ...usedBy(all), free, persisted, read: true, profile });
}

/** What the account's downloads here take, all told and by profile (those removed offline hold nothing). */
function usedBy(all: Kept[]): { used: number; byProfile: Map<string, number> } {
  const byProfile = new Map<string, number>();
  for (const k of all) byProfile.set(k.profile, (byProfile.get(k.profile) ?? 0) + keptBytes(k));
  return { used: [...byProfile.values()].reduce((sum, n) => sum + n, 0), byProfile };
}

/**
 * Starts collecting for `me` on this device, which keeps downloads: says
 * what it is, and checks in now and whenever it should again. Returns the
 * way to stop.
 */
export function startCollecting(me: Me): () => void {
  who = { account: me.account.id, profile: me.profile.id };
  notTheirs.clear();
  here = empty;
  const mine = who;
  // Kept by the browser when it's short of room, where it agrees; then read, saying whether it did.
  // It may ask the person first: by then the page may be offline, or another's.
  void Promise.resolve(navigator.storage?.persist?.())
    .catch(() => undefined)
    .then(() => (who === mine ? readHere() : undefined));
  // Said once; asked again at the next wake should it not have been heard.
  let registered: Promise<boolean> | null = null;
  let subscribed = false;
  const wake = () => {
    registered ??= sayWhatItIs().then(
      () => true,
      () => false,
    );
    void registered.then((ok) => {
      if (!ok) {
        registered = null;
        return tellAgainLater();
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
  const stopFiled = onWorkerMessage(FILED, wake);
  window.addEventListener(CHANGED, wake);
  return () => {
    window.removeEventListener("online", wake);
    document.removeEventListener("visibilitychange", shown);
    window.removeEventListener(CHANGED, wake);
    stopFiled();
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
  useEffect(
    () =>
      onWorkerMessage(OPEN, ({ link }) => {
        void navigate(pathOf(link));
        window.dispatchEvent(new Event(CHANGED));
      }),
    [navigate],
  );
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
      again = soon = false;
      clearTimeout(refresh);
      const mine = who;
      await checkInOnce().catch(() => {
        if (mine) checkLater(mine, 15000);
      });
    } while (again && who);
  })().finally(() => {
    running = null;
    if (here.collecting) show({ collecting: null });
    void tellAgainLater();
  });
  return running;
}

/**
 * Checks in as a play of `me`'s ends here, so what's kept here knows where
 * each now starts with Bosh out of reach (inTurn.ts). Nothing where the
 * profile keeps none here, or the page is another's by now. Nothing waits
 * for it, and it fails quietly. In the full player no page collects: it
 * checks in alone, the files coming in waiting for one that does.
 */
export async function playEnded(me: { account: { id: string }; profile: { id: string } } | undefined): Promise<void> {
  if (!me || keepsNone()) return;
  const profile = me.profile.id;
  const kept = await keptOf(profile).catch(() => [] as Kept[]);
  if (!kept.length || leaving || (showing ?? profile) !== profile || (who && who.profile !== profile)) return;
  const alone: Who | null = who ? null : { account: me.account.id, profile, checksOnly: true };
  who ??= alone;
  soon = true;
  await checkIn();
  if (alone && who === alone) who = null;
}

/**
 * After a while, tells the server again of what was removed here and it
 * hasn't heard of, those it may take from this profile: by itself, as a
 * check-in collecting files can last hours.
 */
async function tellAgainLater() {
  const mine = who;
  if (!mine) return;
  const kept = await keptOfAccount(mine.account).catch(() => [] as Kept[]);
  if (who !== mine) return;
  clearTimeout(retry);
  const untold = kept.filter((k) => k.state === "removed" && !notTheirs.has(k.id));
  if (!untold.length) return;
  retry = setTimeout(() => {
    void (async () => {
      for (const k of untold) if (who === mine && !(await awaitsCopy(k))) await tellRemoved(mine.profile, k);
      await tellAgainLater();
    })().catch(() => undefined);
  }, TELL_AGAIN_MS);
}

/** Whether `k`, removed here, was played offline before its copy was told: only its own profile's check-in tells it. */
async function awaitsCopy(k: Kept): Promise<boolean> {
  return !k.copy && (await playedOf(k.profile)).some((p) => p.work === k.work && !p.copy);
}

/** Keeps what's changed of a download here, unless it was removed since it was read. */
async function keepStill(k: Kept) {
  if (!removedHere.has(k.id)) await keepIfHere(k);
}

/**
 * The device's check-in. A device removed elsewhere (or forgotten) is
 * unknown to the server: it says so again, as a new one, and checks in.
 */
async function checkedIn(profile: string, device: string): Promise<CheckIn> {
  const ask = () =>
    begunFor(profile, () => call(api.GET("/api/v1/devices/{id}/downloads", { params: { path: { id: device } } })));
  try {
    return await ask();
  } catch (error) {
    if (!(error instanceof Failure && error.status === 404)) throw error;
    await begunFor(profile, () => sayWhatItIs(device));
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
  const answer = await checkedIn(mine.profile, device);
  if (who !== mine) return;
  // The account's kept here, read once: the profile's, and the other profiles' for this device.
  const everyone = await keptOfAccount(mine.account);
  const kept = new Map(everyone.filter((k) => k.profile === mine.profile).map((k) => [k.id, k]));
  const told = new Set<string>();
  const toCollect: Collecting[] = [];
  if (answer.downloads.some((d) => d.action === "wait") || answer.others.some((d) => d.action === "wait"))
    checkLater(mine);
  const limit = limitOf(answer.play_until ?? null, answer.offline_days ?? null);
  for (const entry of answer.downloads) {
    const id = entry.download.id;
    told.add(id);
    const mineHere = kept.get(id);
    // Removed here, and the server not told yet: told now.
    if (mineHere?.state === "removed") {
      // Collected from another profile's session and played here before its copy was told: told
      // its copy now, so the play's sent at the next check-in though the download's gone.
      if (!mineHere.copy) await tellPlayedCopy(mine.profile, mineHere.work, entry.download.copy);
      await tellRemoved(mine.profile, mineHere);
      if (who !== mine) return;
      continue;
    }
    switch (entry.action) {
      case "wait":
      case "collect": {
        const partial = entry.action === "wait";
        const file = partial ? entry.prefix : entry.file;
        if (!file) break;
        toCollect.push({
          partial,
          download: entry.download,
          file,
          profile: mine.profile,
          limit,
          watchedFrom: entry.watched_from ?? null,
          own: true,
          told: { title: entry.download.title, about: entry.about ?? null, viewing: entry.viewing ?? null },
        });
        break;
      }
      case "keep":
        if (mineHere?.state === "on_device" || mineHere?.verified) {
          mineHere.state = "on_device";
          // Played on, its offline limit (if it ran out) counted again from now.
          mineHere.keepUntil = limit.until;
          mineHere.limitDays = limit.days;
          mineHere.watchedFrom = entry.watched_from ?? null;
          // Collected for it from another profile's session, which isn't told its title or copy: told now.
          if (!mineHere.title || !mineHere.copy) await describeAgain(mineHere, entry.download);
          if (entry.viewing) note(mineHere, entry.viewing);
          await keepStill(mineHere);
        } else if (!mineHere && !removedHere.has(id)) {
          // The server thinks it's here, but it isn't (the browser cleared the storage).
          await report(mine.profile, id, "failed");
        }
        break;
      case "remove":
        if (mineHere) await forget(id);
        await report(mine.profile, id, "removed");
        break;
      default:
        // Waiting, or failed and ended: nothing kept of it stays.
        if (mineHere && mineHere.state !== "on_device") await forget(id);
    }
  }
  // Kept here, but no longer the server's (canceled, its device forgotten, or ended long ago): gone.
  for (const id of kept.keys()) if (!told.has(id)) await forget(id);
  // The account's other profiles' downloads for this device: kept for each alone, with no title
  // (this profile may not see it), shown to it once it's signed in here.
  const theirs = new Map(everyone.filter((k) => k.profile !== mine.profile).map((k) => [k.id, k] as const));
  for (const other of answer.others) {
    const there = theirs.get(other.id);
    const theirLimit = limitOf(other.play_until ?? null, other.offline_days ?? null);
    // Removed here by one that manages, and the server not told yet: canceled for its profile now.
    // One played before its copy was told waits for its own profile, whose check-in tells it.
    if (there?.state === "removed" && other.action !== "remove") {
      if (!(await awaitsCopy(there))) await tellRemoved(mine.profile, there);
      if (who !== mine) return;
      continue;
    }
    switch (other.action) {
      case "wait":
      case "collect": {
        const partial = other.action === "wait";
        const file = partial ? other.prefix : other.file;
        if (!file) break;
        toCollect.push({
          partial,
          download: otherDownload(other),
          file,
          profile: other.profile,
          limit: theirLimit,
          watchedFrom: other.watched_from ?? null,
          own: false,
          told: null,
        });
        break;
      }
      case "keep":
        if (there?.state === "on_device" || there?.verified) {
          there.state = "on_device";
          there.keepUntil = theirLimit.until;
          there.limitDays = theirLimit.days;
          there.watchedFrom = other.watched_from ?? null;
          await keepStill(there);
        }
        break;
      case "remove":
        // Its own profile tells the server, at its next check-in here.
        if (there) await forget(other.id);
        break;
      default:
        if (there && there.state !== "on_device") await forget(other.id);
    }
  }
  // Theirs no longer named (canceled, or its device forgotten): gone, removed here offline too, as
  // there's nothing left to tell.
  const named = new Set(answer.others.map((o) => o.id));
  for (const id of theirs.keys()) if (!named.has(id)) await forget(id);
  if (who !== mine) return;
  await readHere(mine.profile);
  // The profile's own first, then the others', each the oldest asked first: one file at a time.
  for (const entry of toCollect) {
    if (who !== mine) return;
    if (soon || mine.checksOnly) return;
    if (removedHere.has(entry.download.id)) continue;
    // A second tab must not overwrite a newer attempt or fetch the same chunk.
    const run = async () => {
      try {
        const known = await keptById(entry.download.id);
        if (who === mine && known?.state !== "removed") await collect(mine, entry, known);
      } catch {
        // A failure storing this download must not prevent the rest from arriving.
        checkLater(mine, 15000);
      }
    };
    try {
      if (navigator.locks) {
        const busy = await navigator.locks.request(
          downloadLock(entry.download.id),
          { ifAvailable: true },
          async (lock) => {
            if (!lock) return true;
            await run();
            return false;
          },
        );
        if (busy) {
          checkLater(mine);
          break;
        }
        continue;
      }
    } catch {
      // Storage policies can expose the lock manager but reject a request.
    }
    if (!entry.partial) await run();
  }
  if (who !== mine) return;
  show({ collecting: null });
  await readHere(mine.profile);
}

/**
 * Until when what's here plays: a profile's offline limit from this
 * check-in, or, without one, as long as it's kept; and the days it gives
 * at a time, as the server says, to say once it's past.
 */
function limitOf(playUntil: number | null, days: number | null): { until: number; days: number | null } {
  return playUntil === null ? { until: Number.MAX_SAFE_INTEGER, days: null } : { until: playUntil, days };
}

/** A download to collect: this profile's, or another's of the account for this device. */
interface Collecting {
  download: Pick<Download, "id" | "work" | "copy" | "size" | "asked">;
  file: FileToCollect;
  partial: boolean;
  /** Whose it is. */
  profile: string;
  limit: { until: number; days: number | null };
  watchedFrom: number | null;
  /** The profile's own, told its title; another's isn't. */
  own: boolean;
  /** The profile's own: its title, and what's kept beside it to show it offline, as the check-in says. */
  told: Told | null;
}

/** What its profile has seen of a download, as the server says at a check-in. */
type Viewing = components["schemas"]["OfflineViewingView"];

/** Keeps `viewing` with `k`: where its play starts with Bosh out of reach (inTurn.ts). */
function note(k: Kept, viewing: Viewing) {
  k.resumeMs = viewing.resume_ms ?? null;
  k.finishedFrom = viewing.watched_from_ms ?? null;
  k.watched = viewing.watched;
  k.oldRewatch = viewing.begins_in_turn;
}

/** What the server tells of a download of the profile's own about to be collected. */
interface Told {
  title: string;
  about: components["schemas"]["OfflineAboutView"] | null;
  viewing: Viewing | null;
}

/** Another profile's download, as collecting needs it: no title, which this profile isn't told. */
function otherDownload(other: OtherCheckedIn): Collecting["download"] {
  // The oldest asked first among them: the server lists them so; asked is unknown, so each keeps its place.
  return { id: other.id, work: other.work, copy: "", size: other.size, asked: 0 };
}

/** Sends what `profile` played offline, the oldest 500 at a time. */
async function sendPlayed(profile: string) {
  const all = (await playedOf(profile)).slice(0, 500);
  if (!all.length) return;
  // One collected for this profile from another's session, played before its copy was told: its copy
  // from what's kept, once a check-in told it; until then it waits here. With nothing kept left to
  // tell it, the server can't take it: dropped.
  const kept = await keptOf(profile);
  const copies = new Map(kept.filter((k) => k.copy).map((k) => [k.work, k.copy]));
  const waiting = new Set(kept.map((k) => k.work));
  const told = all.map((p) => (p.copy ? p : { ...p, copy: copies.get(p.work) ?? "" }));
  const lost = told.filter((p) => !p.copy && !waiting.has(p.work));
  if (lost.length) await sentPlayed(lost);
  const plays = told.filter((p) => p.copy);
  if (!plays.length) return;
  // Theirs alone: refused once the session is on another profile, they stay here for this one's next
  // check-in. Taken, they're sent, though the page has another profile by the time it's told so.
  const { response } = await begunFor(profile, () =>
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
  if (!response.ok) throw new Error(`what was played offline answered ${response.status}`);
  // Where each got to stays with its download, so the player starts there once the play's sent,
  // till the check-in says what the server makes of it.
  const last = new Map(plays.map((p) => [p.work, p.positionMs]));
  const counted = new Set<string>();
  for (const k of await keptOf(profile)) {
    const at = last.get(k.work);
    if (at === undefined) continue;
    const finished = finishedAt(k, at);
    if (finished) counted.add(k.work);
    await keepStill({
      ...k,
      resumeMs: finished ? null : at,
      watched: finished || k.watched,
      oldRewatch: false,
    });
  }
  await sentPlayed(plays, counted);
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
  leaving = true;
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
    leaving = false;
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
    await forgetAll(await keptOfAccount(account).catch(() => [] as Kept[]));
  };
  await forgetAccount();
  leaving = false;
  // A chunk still coming when it was waited for: forgotten again once it's in.
  void late?.finally(forgetAccount);
  // Someone may have signed in in another tab by now.
  if (!account || lastHere()?.account === account) noteLastHere(null);
  noted = null;
  turn += 1;
  show(empty);
  return out;
}

const noteHere = (me: Me, profile: string | null) =>
  noteLastHere({
    account: me.account.id,
    profile,
    owner: me.server?.owner ?? null,
  });

/**
 * The page is `profile`'s now (null: no one's), whichever tab made it so:
 * collecting for another stops, and what's read or being read of another's
 * downloads here isn't shown.
 */
export function showNoOthers(profile: string | null): void {
  if (who?.profile !== profile) who = null;
  if (showing === profile) return;
  showing = profile;
  turn += 1;
  if (here.profile !== profile) show(empty);
}

/** Which taking up of a profile (`takingUp`) this page last noted. */
let noted: number | null = null;

/**
 * `me`'s profile is in use here: chosen, switched to, or the one Bosh
 * opened as, whether or not it downloads. Opened offline later, it's whose
 * downloads show; session.ts's `usedHere` is another note, of the one last
 * chosen, for "Who's watching?" to mark. Noted once each time the page
 * takes one up, so a page yet to hear of another tab's switch, or of
 * someone else signing in there, doesn't undo what that tab noted.
 */
export function inUseHere(me: Me): void {
  if (!usesServerTransport() || noted === takingUp()) return;
  noted = takingUp();
  if (lastHere()?.account === me.account.id) noteHere(me, me.profile.id);
}

/** Each of `kept` gone from this browser. */
async function forgetAll(kept: Kept[]) {
  for (const k of kept) {
    // One the browser's fetching stops first, so the worker files nothing of it after.
    if (k.state === "collecting") await stopBackground(k.id, k.attempt);
    await forget(k.id).catch(() => undefined);
  }
}

/** Whether another account than `me`'s was the last signed in here, and hasn't signed out. */
export function anothersHere(me: Me): boolean {
  const last = usesServerTransport() ? lastHere() : null;
  return !!last && last.account !== me.account.id;
}

/**
 * The server says `me` is signed in here, before anything shows them. Where
 * another account was before, however its session ended, what signing out
 * leaves behind is seen to (specs/web.md#offline-downloads): this one is
 * asked about notifications afresh, sees none of the other's downloads, and
 * those leave the browser. What was played of them offline stays, for its
 * own profile to send.
 */
export function signedInHere(me: Me): void {
  // The demo's people are no one's who was signed in here.
  if (!usesServerTransport()) return;
  const account = me.account.id;
  if (anothersHere(me)) {
    askPushAfresh();
    aloneHere = null;
  }
  const last = lastHere();
  // The session may be on a profile no one has chosen yet, so that's `inUseHere`'s to note; but this
  // page may have it in use already, another tab having signed out and in again since.
  const inUse = noted === takingUp() && profileTakenUp() === me.profile.id ? me.profile.id : null;
  const profile = (last?.account === account ? last.profile : null) ?? inUse;
  if (last?.account !== account || last.profile !== profile) noteHere(me, profile);
  showNoOthers(me.profile.id);
  if (globalThis.isSecureContext && aloneHere !== account) void removeOthers(account);
}

/**
 * The downloads here that are another account's than `account` removed, once
 * the server says again that it's `account`'s session: found before it's
 * asked, so what another tab's sign-in keeps meanwhile isn't among them. Not
 * heard, they stay, unseen, until the next time it says who's signed in.
 */
async function removeOthers(account: string): Promise<void> {
  try {
    const others = await keptOfOthers(account);
    if (others.length) {
      const me = await call(api.GET("/api/v1/me"));
      if (me.account.id !== account) return;
      // Plays of one whose copy was told since are sent without it.
      for (const k of others) if (k.copy) await tellPlayedCopy(k.profile, k.work, k.copy);
      await forgetAll(others);
      // One the storage wouldn't let go is tried again.
      if ((await keptOfOthers(account)).length) return;
    }
    aloneHere = account;
  } catch {
    // Out of reach, or the storage is.
  }
}

/** Tells the server, for `profile`, what became of a download here; a refusal (already ended) is fine. */
async function report(profile: string, download: string, state: "on_device" | "removed" | "failed", attempt?: string) {
  return begunFor(profile, () =>
    api.PUT("/api/v1/devices/{id}/downloads/{download}", {
      params: { path: { id: deviceId(), download } },
      body: { state, attempt },
    }),
  ).then(
    (result) => result.response.ok,
    () => false,
  );
}

/** Room for `bytes` more here, as the browser says; true where it doesn't say. */
async function roomFor(bytes: number, unknown = true): Promise<boolean> {
  try {
    const { quota, usage } = await navigator.storage.estimate();
    if (quota === undefined || usage === undefined) return unknown;
    return quota - usage >= bytes;
  } catch {
    return unknown;
  }
}

/** One download's file, subtitles and pictures, collected; reported once it's whole. */
async function collect(mine: Who, entry: Collecting, known: Kept | undefined) {
  const file = entry.file;
  const d = entry.download;
  const partial = entry.partial;
  let k = known;
  if (k?.state === "on_device") {
    if (!partial) await report(mine.profile, d.id, "on_device", k.attempt);
    return;
  }
  const total = file.bytes;
  if (
    !Number.isSafeInteger(total) ||
    total <= 0 ||
    !Number.isSafeInteger(file.chunk_bytes) ||
    file.chunk_bytes <= 0 ||
    Math.ceil(total / file.chunk_bytes) !== file.chunks.length ||
    (partial && (!file.attempt || total % file.chunk_bytes !== 0))
  )
    return;

  // The last short chunk exists only in the finished file. A prefix may grow,
  // but a different attempt must start at zero even if its first hashes match.
  if (k && partial && (!k.partial || (k.attempt === file.attempt && k.bytes > total))) return;
  if (
    k &&
    (k.attempt !== file.attempt ||
      k.chunkBytes !== file.chunk_bytes ||
      (!k.partial && k.bytes !== total) ||
      k.chunks.some((hash, n) => hash !== file.chunks[n]))
  ) {
    await stopBackground(k.id, k.attempt);
    await forget(k.id);
    k = undefined;
  }
  if (partial && (k?.waitForFile || k?.have === file.chunks.length)) return;
  const need = total - (k ? keptBytes(k) : 0);
  if (!(await roomFor(need, !partial))) {
    if (partial) return;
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
  if (!k || k.partial) {
    k = await describe(mine, entry, k);
    if (!k) return;
  } else {
    // A resumed transfer can span a change of profile or offline limit.
    k.keepUntil = entry.limit.until;
    k.limitDays = entry.limit.days;
    k.watchedFrom = entry.watchedFrom;
    if (entry.own && !k.title) {
      k.copy = d.copy;
      k.asked = d.asked;
      await fillIn(k, entry.told);
    }
    if (entry.told?.viewing) note(k, entry.told.viewing);
    if (!(await keepIfHere(k))) return;
  }
  if (who !== mine) return;
  if (!partial) {
    drawCollecting(k);
    show({ collecting: d.id });
  }
  // Where the browser can carry it on with the app closed, it takes the rest once
  // a session, so one it gave up on is fetched here.
  if (!partial && k.have < k.chunks.length && !handedOver.has(k.id)) {
    handedOver.add(k.id);
    if (await handOver(k, file.url, mine.profile)) {
      // Gone from here before the browser had it.
      if (!(await keptById(k.id))) await stopBackground(k.id, k.attempt);
      return;
    }
  }
  if (!partial && (await inBackground(k.id, k.attempt))) return;
  try {
    const stopped = (arrived = false) => who !== mine || (!arrived && soon) || removedHere.has(d.id);
    if (!partial && k.have) {
      const verified = await verifiedCount(k, stopped);
      if (verified === null || stopped()) return;
      k.have = verified;
    }
    const result = await collectChunks(k, file.url, {
      // Drawn from what's in hand, not read again: a chunk at a time.
      progress: (now) => {
        if (who === mine) drawCollecting(now);
      },
      stopped,
    });
    if (partial || result === "stopped" || who !== mine) return;
    if (!(await finish(mine.profile, k, file))) checkLater(mine);
  } catch (error) {
    if (error instanceof Mismatch) {
      if (partial) {
        await keepStill({ ...k, waitForFile: true });
        return;
      }
      // Another profile's is failed by its own (`not_yours` from here): made again at the next check-in.
      if (entry.own) await report(mine.profile, d.id, "failed");
      await forget(d.id);
    } else if (!partial) checkLater(mine, 15000);
    // Gone (the key ran out) or the network: what came stays, and the next check-in goes on.
  }
}

/** A download coming in, drawn on the page as each chunk is kept. */
function drawCollecting(now: Kept) {
  const swap = (list: Kept[]) => {
    const next = list.map((k) => (k.id === now.id ? { ...now } : k));
    if (!next.some((k) => k.id === now.id)) next.unshift({ ...now });
    return next;
  };
  const all = swap(here.all);
  show({ kept: now.profile === here.profile ? swap(here.kept) : here.kept, all, ...usedBy(all) });
}

/** Its subtitles, then the server told it's whole, for `profile`, which collected it. */
export async function finish(profile: string, k: Kept, file: FileToCollect) {
  try {
    for (const subtitle of file.subtitles) {
      const answer = await fetch(subtitle.url, { cache: "no-store", credentials: "omit" });
      if (!answer.ok) throw new Error(`subtitles answered ${answer.status}`);
      await writeFile(k.id, subtitleName(subtitle.track), await answer.blob());
    }
  } catch (error) {
    // Gone from here meanwhile: what came of them goes too.
    if (!(await keptById(k.id))) await removeFiles(k.id);
    throw error;
  }
  k.verified = true;
  if (!(await keepIfHere(k)) || !(await report(profile, k.id, "on_device", k.attempt))) return false;
  k.state = "on_device";
  if (!(await keepIfHere(k))) return false;
  // Shown, unless they signed out meanwhile.
  if (who?.account === k.account) await readHere(who.profile, who.account);
  return true;
}

/**
 * The record of a download about to be collected: what the page and the
 * player need offline. Another profile's says only what keeping it
 * needs, this profile not being told its title; its own fills in the rest
 * at its next check-in here (`describeAgain`).
 */
async function describe(mine: Who, entry: Collecting, prior?: Kept): Promise<Kept | undefined> {
  const d = entry.download;
  const file = entry.file;
  const k: Kept = {
    id: d.id,
    account: mine.account,
    profile: entry.profile,
    work: d.work,
    copy: d.copy,
    size: d.size,
    bytes: file.bytes,
    chunkBytes: file.chunk_bytes,
    chunks: file.chunks,
    have: prior?.have ?? 0,
    attempt: file.attempt,
    partial: entry.partial,
    state: "collecting",
    asked: d.asked,
    keepUntil: entry.limit.until,
    limitDays: entry.limit.days,
    watchedFrom: entry.watchedFrom,
    subtitles: file.subtitles.map((s) => ({ track: s.track, language: s.language ?? null })),
    audio: null,
    title: "",
    show: null,
    durationMs: null,
    resumeMs: null,
    art: false,
    showArt: false,
  };
  if (!entry.partial && entry.own) await fillIn(k, entry.told);
  // Someone else's page meanwhile: nothing of it is kept.
  if (who !== mine || removedHere.has(k.id)) {
    // Its files too, unless another tab keeps it.
    if (!(await keptById(k.id))) await removeFiles(k.id);
    return;
  }
  if (prior) return (await keepIfHere(k)) ? k : undefined;
  await keep(k);
  return k;
}

/** One collected for this profile from another's session, told its title and pictures now. */
async function describeAgain(k: Kept, d: Download) {
  k.copy = d.copy;
  k.asked = d.asked;
  await fillIn(k).catch(() => undefined);
}

/** A kept download's title, show, length, where it got to and pictures: as the check-in told them, else asked for. */
async function fillIn(k: Kept, told: Told | null = null) {
  const about = told?.about;
  if (told && about) {
    k.title = told.title;
    k.show = keptShow(about.show);
    k.durationMs = about.duration_ms ?? null;
    if (told?.viewing) note(k, told.viewing);
    [k.art, k.showArt] = await Promise.all([
      keepPicture(k.id, ART, about.picture ?? null),
      keepPicture(k.id, SHOW_ART, about.show_poster ?? null),
    ]);
    return;
  }
  const workOf = (id: string) =>
    begunFor(k.profile, () => call(api.GET("/api/v1/works/{id}", { params: { path: { id } } })));
  const work = await workOf(k.work);
  const show = work.show ?? null;
  k.title = work.title;
  k.show = keptShow(show);
  k.durationMs = work.duration_ms ?? null;
  k.resumeMs = work.resume?.position_ms ?? null;
  k.watched = work.watched;
  k.oldRewatch = work.begins_in_turn;
  // The pictures the page shows: a film's poster; an episode's still, and its show's poster.
  let still = show ? null : (work.poster?.address ?? null);
  let showPoster: string | null = null;
  const number = show?.season;
  if (show && number != null) {
    const [season, showWork] = await Promise.all([
      begunFor(k.profile, () =>
        call(api.GET("/api/v1/shows/{id}/seasons/{number}", { params: { path: { id: show.id, number } } })),
      ).catch(() => null),
      workOf(show.id).catch(() => null),
    ]);
    still = season?.episodes.find((e) => e.id === k.work)?.still?.address ?? work.backdrop?.address ?? null;
    showPoster = showWork?.poster?.address ?? null;
  }
  [k.art, k.showArt] = await Promise.all([keepPicture(k.id, ART, still), keepPicture(k.id, SHOW_ART, showPoster)]);
}

/** An episode's show, as kept beside it. */
const keptShow = (
  show:
    | { id: string; title: string; season?: number | null; number?: number | null; also_numbers?: number[] }
    | null
    | undefined,
): Kept["show"] =>
  show
    ? {
        id: show.id,
        title: show.title,
        season: show.season ?? null,
        number: show.number ?? null,
        also_numbers: show.also_numbers,
      }
    : null;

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
 * Tells the server, for `profile`, that the person removed `k`: canceled
 * (so it isn't made again), then reported gone from here. Forgotten here
 * once the server knows, or says it doesn't know the download. Else it's
 * kept, to be told again; another profile's that it doesn't take from this
 * one, for one that manages the account's.
 */
async function tellRemoved(profile: string, k: Kept): Promise<void> {
  if (telling.has(k.id)) return;
  telling.add(k.id);
  try {
    // Kept to be told again, so it isn't a change lost should the session have switched.
    const headers = { [BACKGROUND]: "1" };
    const { response } = await begunFor(profile, () =>
      api.DELETE("/api/v1/conversions/{id}", { params: { path: { id: k.id } }, headers }),
    );
    if (response.ok) await report(profile, k.id, "removed");
    else if (response.status !== 404) return;
    else if (k.profile !== profile) return void notTheirs.add(k.id);
    await forget(k.id);
  } catch {
    // Not reached: told again later.
  } finally {
    telling.delete(k.id);
  }
}

/**
 * Try again: the server asks anew for a failed download with what it was
 * first asked with, for its device, and lets the failed one go; where it's
 * this one, it then checks in. What's kept of it here has no say.
 */
export async function askAgain(d: Pick<Download, "id" | "device">): Promise<void> {
  const params = { path: { id: d.id } };
  await call(api.POST("/api/v1/conversions/{id}/again", { params, body: { from: deviceId() } }));
  if (d.device === deviceId()) void checkIn();
}

/**
 * Removed on this device by the person: its files go at once; the server
 * is told now, for the profile that removed it (`by`), or, when it can't
 * be reached or doesn't take it, at a later check-in, however long that is
 * and though the page is loaded again meanwhile.
 */
export async function removeHere(k: Kept, reachable: boolean, by = profileNow() ?? k.profile): Promise<void> {
  const mine = turn;
  removedHere.add(k.id);
  await removeFiles(k.id);
  // Noted before it's told, so it's known here until the server has it.
  await keep({ ...k, state: "removed", have: 0 });
  if (reachable) await tellRemoved(by, k);
  // Not where someone else has the page by now.
  if (mine === turn) await readHere(here.profile ?? k.profile, k.account);
  void tellAgainLater();
}

/**
 * Played here past where this device counts a download as watched (its
 * `watchedFrom`, given only where it removes downloads once watched):
 * removed, and the server told at the next check-in. The next
 * episode's is left alone. Finished and not removed, it's kept as watched
 * (inTurn.ts).
 */
export async function watchedHere(profile: string, work: string, positionMs: number): Promise<boolean> {
  const kept = await keptOf(profile).catch(() => [] as Kept[]);
  const k = kept.find((x) => x.work === work && x.state === "on_device");
  if (!k || !finishedAt(k, positionMs)) return false;
  if (k.watchedFrom == null) {
    if (!k.watched) await keepStill({ ...k, watched: true });
    return false;
  }
  // Played offline: Bosh can't be reached, so it's told at the next check-in.
  await removeHere(k, false);
  return true;
}

/** For tests: this device's downloads, as reading them would show them. */
export function seeHere(kept: Kept[]) {
  showing = kept[0]?.profile ?? null;
  show({ kept, all: kept, read: true, profile: showing });
}

/** For tests: forgets who collects and what was shown. */
export function forgetCollecting() {
  who = null;
  running = null;
  again = soon = leaving = false;
  here = empty;
  removedHere.clear();
  handedOver.clear();
  telling.clear();
  notTheirs.clear();
  aloneHere = null;
  noted = null;
  showing = null;
  clearTimeout(retry);
  clearTimeout(refresh);
}
