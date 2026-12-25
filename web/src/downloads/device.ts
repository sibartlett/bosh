// This device, as downloads see it (specs/web.md#offline-downloads):
// whether it can keep downloads, what it's called, and what it last knew
// of who was signed in, for opening offline.
import { useEffect, useSyncExternalStore } from "react";
import { onTv } from "../shell/tv";

/** Why this device can't keep downloads, if it can't. */
export type CantKeep =
  /** A plain `http://` address: other devices still, and a link to Bosh's address. */
  | "insecure"
  /** A TV's browser keeps nothing. */
  | "tv"
  /** Safari on an iPhone or iPad, outside the Home Screen app: Safari clears a site's storage. */
  | "homeScreen"
  /** A browser without the private storage, or a worker to open offline with. */
  | "browser";

type Nav = Navigator & { standalone?: boolean; userAgentData?: { platform?: string; mobile?: boolean } };

const agent = () => globalThis.navigator?.userAgent ?? "";

/** An iPhone or iPad (an iPad says it's a Mac, but has a touch screen). */
export function apple(): "iPhone" | "iPad" | null {
  const ua = agent();
  if (/iPhone|iPod/.test(ua)) return "iPhone";
  if (/iPad/.test(ua) || (/Macintosh/.test(ua) && (globalThis.navigator?.maxTouchPoints ?? 0) > 1)) return "iPad";
  return null;
}

/** Opened as the installed app (the Home Screen's, the dock's), not in a browser's tab. */
export function installed(): boolean {
  const nav = globalThis.navigator as Nav | undefined;
  return nav?.standalone === true || !!globalThis.matchMedia?.("(display-mode: standalone)").matches;
}

/** What the browser itself can do: the private storage, files written in it, hashes and a worker. */
function browserCan(): boolean {
  const handle = (globalThis as { FileSystemFileHandle?: { prototype: object } }).FileSystemFileHandle;
  return (
    typeof globalThis.navigator?.storage?.getDirectory === "function" &&
    !!handle &&
    "createWritable" in handle.prototype &&
    typeof globalThis.indexedDB !== "undefined" &&
    !!globalThis.crypto?.subtle &&
    "serviceWorker" in (globalThis.navigator ?? {})
  );
}

/**
 * Why this device can't keep downloads, or null when it can: not a TV, a
 * secure address, the browser able to, and on an iPhone or iPad only the
 * Home Screen app. A TV comes first: Bosh's address wouldn't help it, so
 * it isn't sent there. Whether its worker runs is the hook's to say.
 */
export function cantKeep(): CantKeep | null {
  if (onTv()) return "tv";
  if (!globalThis.isSecureContext) return "insecure";
  if (apple() && !installed()) return "homeScreen";
  if (!browserCan()) return "browser";
  return null;
}

/** Whether the service worker is there to open the app offline with (not under the development server). */
async function workerRuns(): Promise<boolean> {
  try {
    const registration = await navigator.serviceWorker.getRegistration("/");
    return !!(registration?.active ?? registration?.waiting ?? registration?.installing);
  } catch {
    return false;
  }
}

/** Whether the worker is there: null until it's looked for. Found, it stays. */
let workerThere: boolean | null = null;
const watching = new Set<() => void>();
const watchWorker = (changed: () => void) => {
  watching.add(changed);
  return () => void watching.delete(changed);
};
/** Every control on a page shares one look. */
let looking = false;
function lookForWorker() {
  if (workerThere || looking) return;
  looking = true;
  void workerRuns().then((found) => {
    looking = false;
    workerThere = found;
    watching.forEach((changed) => changed());
  });
}

/** Whether this device is known to keep no downloads now, as `useKeeps` says it: it doesn't check in then. */
export const keepsNone = (): boolean => cantKeep() !== null || workerThere === false;

/**
 * Whether this device keeps downloads now: null while it's found out,
 * then true, or why not. The worker is looked for again a little after,
 * as it registers once the first page has loaded.
 */
export function useKeeps(): { keeps: boolean | null; why: CantKeep | null } {
  const why = cantKeep();
  const runs = useSyncExternalStore(watchWorker, () => workerThere);
  useEffect(() => {
    if (why || workerThere) return;
    lookForWorker();
    const again = setTimeout(lookForWorker, 3000);
    return () => clearTimeout(again);
  }, [why]);
  if (why) return { keeps: false, why };
  if (runs === null) return { keeps: null, why: null };
  return { keeps: runs, why: runs ? null : "browser" };
}

/** This device's name, as the person sees it in For: "iPhone · Bosh app", "Mac · Chrome". */
export function deviceName(): string {
  const ua = agent();
  const nav = globalThis.navigator as Nav | undefined;
  const platform =
    apple() ??
    (/Android/.test(ua)
      ? "Android"
      : /CrOS/.test(ua)
        ? "Chromebook"
        : /Windows/.test(ua)
          ? "Windows"
          : /Macintosh|Mac OS X/.test(ua) || nav?.userAgentData?.platform === "macOS"
            ? "Mac"
            : /Linux/.test(ua)
              ? "Linux"
              : "Browser");
  if (installed()) return `${platform} · Bosh app`;
  const browser = /Edg\//.test(ua)
    ? "Edge"
    : /OPR\//.test(ua)
      ? "Opera"
      : /SamsungBrowser/.test(ua)
        ? // eslint-disable-next-line bosh/no-literal-words -- a browser's own name
          "Samsung Internet"
        : /(Firefox|FxiOS)\//.test(ua)
          ? "Firefox"
          : /(Chrome|CriOS)\//.test(ua)
            ? "Chrome"
            : /Safari\//.test(ua)
              ? "Safari"
              : null;
  return browser ? `${platform} · ${browser}` : platform;
}

/** A device's short name, for a button: "iPhone" of "iPhone · Bosh app". */
export const shortName = (name: string) => name.split(" · ")[0] ?? name;

// ---- What opening offline needs: the last profile here, and the server's owner ----

const LAST = "bosh.downloads.last";

/**
 * Who was last signed in here, and whose what the browser keeps is, until
 * they sign out (collector.ts's `signedInHere`). And the profile last used
 * (`inUseHere`), for the app opened offline: its downloads alone show.
 */
export interface LastHere {
  account: string;
  /** Null until one's used, as at "Who's watching?" after signing in: opened offline, it shows no one's. */
  profile: string | null;
  /** The owner's name, for "Simon's server can't be reached." */
  owner: string | null;
  /** Noted as the server said they're signed in: older builds noted only who collected here, so another may have signed in since. */
  signedIn?: boolean;
}

export function lastHere(): LastHere | null {
  try {
    const kept = JSON.parse(localStorage.getItem(LAST) ?? "null") as Partial<LastHere> | null;
    if (typeof kept?.account !== "string") return null;
    return {
      account: kept.account,
      profile: typeof kept.profile === "string" ? kept.profile : null,
      owner: typeof kept.owner === "string" ? kept.owner : null,
      signedIn: kept.signedIn === true,
    };
  } catch {
    return null;
  }
}

export function noteLastHere(last: LastHere | null) {
  try {
    if (last) localStorage.setItem(LAST, JSON.stringify(last));
    else localStorage.removeItem(LAST);
  } catch {
    // Storage refused: the app opened offline shows no one's.
  }
}
