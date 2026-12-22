// Nudges by web push (specs/notifications.md#downloads-by-web-push,
// DESIGN.md#downloads "Nudges"), the service worker's side and what it
// shares with the page: showing the server's message, a tap opening the
// story’s destination, and subscribing, again when the browser's subscription lapses.
//
// Written against what pages and workers share (fetch, IndexedDB, the push
// manager), with nothing of the page's (React, the typed API client,
// localStorage), so the worker can run it and the tests can stand fakes in.
import { servers } from "../offline/keep";
import { done } from "./kept";

/** What the worker tells a page open on a tap: go to `link`, and check in. */
export const OPEN = "bosh-open";
/** Where a tap opens Bosh when the message says nowhere of its own. */
export const DOWNLOADS = "/downloads";
const ROUTE = "/api/v1/notifications/push";

/** The server's message (specs/api.md#web-push-messages), as much of it as the worker uses. */
export interface Nudge {
  title: string;
  body: string;
  /** Where a tap opens: a path of the client's. */
  link: string;
  /** The same for each device and profile: a newer one replaces the one before. */
  tag: string;
}

const text = (value: unknown, most: number) => (typeof value === "string" ? value.slice(0, most) : "");

/**
 * The message pushed, read. Anything unreadable still makes a
 * notification, as the browser requires one for each push: "Bosh",
 * opening Downloads.
 */
export function readNudge(data: { json(): unknown } | null): Nudge {
  let message: Record<string, unknown> = {};
  try {
    const read = data?.json();
    if (read && typeof read === "object") message = read as Record<string, unknown>;
  } catch {
    // Not JSON: the plain notification.
  }
  return {
    title: text(message.title, 200) || "Bosh",
    body: text(message.body, 500),
    link: message.kind === "download_ready" ? DOWNLOADS : pathOf(message.link),
    tag: text(message.tag, 200) || "downloads",
  };
}

/** A path of the client's, never another site's or the server's (the API, Jellyfin's): else Downloads. */
export function pathOf(link: unknown): string {
  if (typeof link !== "string" || !link.startsWith("/")) return DOWNLOADS;
  const base = "https://bosh.invalid";
  let url: URL;
  try {
    url = new URL(link, base);
  } catch {
    return DOWNLOADS;
  }
  if (url.origin !== base || servers(url) || url.pathname.startsWith("//")) return DOWNLOADS;
  // Also handle administrator alerts queued before the Users route was corrected.
  if (url.pathname === "/settings/accounts") return "/settings/users";
  return url.pathname + url.search + url.hash;
}

/** A page of the client's: not the demo's, the server's, or a file opened in a tab (`/assets/…`, a picture). */
function isPage(url: URL): boolean {
  if (servers(url) || /^\/(demo|assets|brand)(\/|$)/.test(url.pathname)) return false;
  return !/\.[a-z0-9]+$/i.test(url.pathname.slice(url.pathname.lastIndexOf("/")));
}

/** Shows the nudge: the server's words, the app's icon, replacing the one before for this device and profile. */
export function showNudge(registration: Pick<ServiceWorkerRegistration, "showNotification">, nudge: Nudge) {
  return registration.showNotification(nudge.title, {
    body: nudge.body,
    tag: nudge.tag,
    // A newer one alerts again, rather than replacing the last silently.
    renotify: true,
    icon: "/brand/app-icon-any-192.png",
    data: { link: nudge.link },
  } as NotificationOptions);
}

/** Where a tapped notification opens: what it holds, else Downloads. */
export function linkOf(notification: Pick<Notification, "data">): string {
  return pathOf((notification.data as { link?: unknown } | null)?.link);
}

/** An open window of the worker's, as `clients.matchAll` gives it. */
interface WindowLike {
  focused: boolean;
  focus(): Promise<unknown>;
  postMessage(message: unknown): void;
}
interface ClientsLike {
  matchAll(options: { type: "window"; includeUncontrolled: true }): Promise<readonly (WindowLike & { url: string })[]>;
  openWindow(url: string): Promise<unknown>;
}

/**
 * A tap: Bosh open already is shown, the focused window first, and told to
 * go to `link`, where it checks in and collects; else it's opened there,
 * and checks in as it opens. A page not yet the worker's (the first a
 * browser loaded) counts too; the demo's, the API's and a file's opened in
 * a tab of their own don't.
 */
export async function openAt(clients: ClientsLike, link: string): Promise<void> {
  const windows = (await clients.matchAll({ type: "window", includeUncontrolled: true })).filter((w) =>
    isPage(new URL(w.url)),
  );
  const open = windows.find((w) => w.focused) ?? windows[0];
  if (!open) {
    await clients.openWindow(link);
    return;
  }
  await open.focus().catch(() => undefined);
  open.postMessage({ type: OPEN, link });
}

/** What subscribing needs: the browser's push manager, and the server reached with the session. */
export interface Subscribing {
  pushManager: Pick<PushManager, "getSubscription" | "subscribe">;
  fetch: (request: Request) => Promise<Response>;
  /** The server's address. */
  origin: string;
}

/**
 * This browser subscribed for the signed-in profile on `device`, where
 * the server takes subscriptions: with the server's key, the browser's
 * subscription made again where it was made with another (the server's
 * keys made anew); then sent, each time, as the server's `subscribed`
 * says only that it has one for the profile here, not which. Says
 * whether the server has it, or why it refused it: `full`, the profile's
 * subscriptions on 10 other devices already; `unknown`, a device it
 * doesn't know (removed, or this profile may not download to it). Without
 * `downloads`, for the profile's other notifications alone.
 */
export async function subscribeHere(place: Subscribing, device: string, downloads = true): Promise<Subscribed> {
  const [asked, had] = await Promise.all([
    place.fetch(
      new Request(`${place.origin}${ROUTE}?device=${encodeURIComponent(device)}`, { credentials: "same-origin" }),
    ),
    place.pushManager.getSubscription(),
  ]);
  if (!asked.ok) return "no";
  const { public_key: publicKey } = (await asked.json()) as { public_key?: string };
  if (!publicKey) return "no";
  const key = base64Url(publicKey);
  let subscription = had;
  const made = subscription?.options.applicationServerKey;
  if (subscription && !(made && sameBytes(made, key))) {
    await subscription.unsubscribe().catch(() => false);
    subscription = null;
  }
  subscription ??= await place.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  const sent = await place.fetch(
    new Request(`${place.origin}${ROUTE}`, {
      method: "POST",
      credentials: "same-origin",
      // Changes need it: the server refuses another site's (specs/api.md#signing-in).
      headers: { "Content-Type": "application/json", "X-Requested-With": "web" },
      body: JSON.stringify({ device, subscription: subscription.toJSON(), ...(downloads ? {} : { downloads }) }),
    }),
  );
  if (sent.ok) return "sent";
  if (sent.status === 429) return "full";
  if (sent.status === 404) return "unknown";
  return "no";
}

/** What became of a subscription sent: kept, refused (and why), or not taken. */
export type Subscribed = "sent" | "full" | "unknown" | "no";

/** The signed-in profile's subscription on `device` dropped on the server. */
export async function unsubscribeHere(place: Omit<Subscribing, "pushManager">, device: string): Promise<void> {
  await place.fetch(
    new Request(`${place.origin}${ROUTE}?device=${encodeURIComponent(device)}`, {
      method: "DELETE",
      credentials: "same-origin",
      headers: { "X-Requested-With": "web" },
    }),
  );
}

function sameBytes(a: ArrayBuffer | ArrayBufferView, b: Uint8Array): boolean {
  const left = ArrayBuffer.isView(a) ? new Uint8Array(a.buffer, a.byteOffset, a.byteLength) : new Uint8Array(a);
  return left.length === b.length && left.every((byte, i) => byte === b[i]);
}

/** A base64url text's bytes. */
export function base64Url(text: string): Uint8Array<ArrayBuffer> {
  const padded = text
    .replace(/-/g, "+")
    .replace(/_/g, "/")
    .padEnd(Math.ceil(text.length / 4) * 4, "=");
  return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0));
}

// The device nudges are on for, kept where the worker reads it (the page's
// is in localStorage, which a worker can't reach): there only while the
// person has them on, so a subscription that lapses is made again for it,
// and only then.
const DB = "bosh-push";
const STORE = "this";
const KEY = "device";

function db(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const asked = indexedDB.open(DB, 1);
    asked.onupgradeneeded = () => asked.result.createObjectStore(STORE);
    asked.onsuccess = () => resolve(asked.result);
    asked.onerror = () => reject(asked.error ?? new Error("IndexedDB refused"));
  });
}

async function inStore<T>(mode: IDBTransactionMode, work: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const opened = await db();
  try {
    return await done(work(opened.transaction(STORE, mode).objectStore(STORE)));
  } finally {
    opened.close();
  }
}

/** Nudges are on for `device`, in this browser; null forgets it (off). */
export async function notePushDevice(device: string | null): Promise<void> {
  try {
    if (device) await inStore("readwrite", (store) => store.put(device, KEY));
    else await inStore("readwrite", (store) => store.delete(KEY));
  } catch {
    // Storage refused: a lapsed subscription waits for the app's next opening.
  }
}

/** The device nudges are on for, in this browser, if they are. */
export async function pushDevice(): Promise<string | null> {
  try {
    const device = await inStore("readonly", (store) => store.get(KEY) as IDBRequest<unknown>);
    return typeof device === "string" ? device : null;
  } catch {
    return null;
  }
}

/**
 * The browser's subscription lapsed or changed (`pushsubscriptionchange`):
 * made again and sent, where nudges are on and still allowed. The session's
 * profile is the one sent for; another profile using this browser
 * subscribes again when it next opens Bosh.
 */
export async function renewSubscription(
  place: Subscribing & { pushManager: Pick<PushManager, "permissionState"> },
  kept: () => Promise<string | null> = pushDevice,
): Promise<boolean> {
  const device = await kept();
  if (!device) return false;
  const allowed = await place.pushManager.permissionState({ userVisibleOnly: true }).catch(() => "denied");
  if (allowed !== "granted") return false;
  try {
    let sent = await subscribeHere(place, device);
    if (sent === "unknown") sent = await subscribeHere(place, device, false);
    return sent === "sent";
  } catch {
    return false;
  }
}
