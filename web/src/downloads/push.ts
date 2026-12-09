// Nudges (DESIGN.md#downloads, "Nudges"): a notification when downloads
// wait for this device, by web push. The ask comes once, at a person's
// first download to this device, inside the Download menu; the browser's
// own prompt follows Allow, from that tap. Turning it off is the switch on
// the Downloads page. The subscription goes to the server
// (`/api/v1/notifications/push`) for the profile on this device, again
// each time the app opens, and is dropped at signing out; the worker's
// side is nudges.ts.
import { useSyncExternalStore } from "react";
import { fetchApi } from "../api";
import { deviceId } from "../profile";
import { notePushDevice, subscribeHere, unsubscribeHere, type Subscribing } from "./nudges";

/** The person's answer, in this browser: unasked, on or off. */
export type PushAnswer = "unasked" | "on" | "off";

const KEY = "bosh.downloads.push";
const watchers = new Set<() => void>();

export function pushAnswer(): PushAnswer {
  try {
    const kept = localStorage.getItem(KEY);
    return kept === "on" || kept === "off" ? kept : "unasked";
  } catch {
    return "unasked";
  }
}

function setAnswer(answer: PushAnswer) {
  try {
    localStorage.setItem(KEY, answer);
  } catch {
    // Storage refused: asked again next time.
  }
  watchers.forEach((changed) => changed());
}

export function usePushAnswer(): PushAnswer {
  return useSyncExternalStore((changed) => {
    watchers.add(changed);
    return () => void watchers.delete(changed);
  }, pushAnswer);
}

/** Whether this browser could show a nudge: notifications and push both (an iPhone's only in the Home Screen app). */
export function pushPossible(): boolean {
  return typeof Notification !== "undefined" && "PushManager" in globalThis && "serviceWorker" in navigator;
}

/** Whether the browser's settings block notifications for Bosh. */
export function pushBlocked(): boolean {
  return typeof Notification !== "undefined" && Notification.permission === "denied";
}

/** Allow: the browser's prompt, from the tap that asked; on only if it agrees. */
export async function allowPush(): Promise<boolean> {
  let permission: NotificationPermission = "denied";
  try {
    permission = await Notification.requestPermission();
  } catch {
    // Refused outright.
  }
  const on = permission === "granted";
  setAnswer(on ? "on" : "off");
  // Sent in the background: the answer is the person's at once, while a worker may still be installing.
  if (on) void subscribe();
  return on;
}

/** Not now, or the switch turned off. */
export async function refusePush(): Promise<void> {
  setAnswer("off");
  await unsubscribe();
}

/** How long Allow waits for a worker still installing: there may never be one (none registered, storage refused). */
const WORKER_WITHIN = 10_000;

/** The worker's push manager, once a worker is active, or null when none is within a while. */
async function here(): Promise<Subscribing | null> {
  let late: ReturnType<typeof setTimeout> | undefined;
  const registration = await Promise.race([
    navigator.serviceWorker.ready,
    new Promise<null>((resolve) => (late = setTimeout(() => resolve(null), WORKER_WITHIN))),
  ]);
  clearTimeout(late);
  if (!registration) return null;
  return { pushManager: registration.pushManager, fetch: fetchApi, origin: location.origin };
}

/**
 * The browser's subscription, sent to the server for the profile on this
 * device. Where the server can't take it (no push yet, a device it
 * doesn't know), or there's no worker yet, nothing more is done.
 */
async function subscribe(): Promise<void> {
  const device = deviceId();
  try {
    const place = await here();
    if (place && (await subscribeHere(place, device))) await notePushDevice(device);
  } catch {
    // The browser refused, or the server couldn't be reached: sent again at the next opening.
  }
}

/**
 * As the app opens, once this device is known to the server, where nudges
 * are on and allowed: sent again, as the server expects, so one that
 * lapsed there (expired, the server's keys made anew, another profile of
 * this browser's renewing the browser's) holds again; the same one sent
 * again changes nothing there.
 */
export function keepSubscribed(): Promise<void> {
  if (!pushPossible() || pushAnswer() !== "on" || Notification.permission !== "granted") return Promise.resolve();
  return subscribe();
}

/**
 * Signing out, while the session still lasts: the profile's subscription
 * dropped, and the browser's, and the next person to sign in here asked
 * afresh, so no one's nudges come to a browser they left. Dropped whatever
 * the answer kept says, as storage may have refused to keep it. Returns
 * the way back, should signing out fail.
 */
export async function leavePush(): Promise<() => Promise<void>> {
  const was = pushAnswer();
  if (!pushPossible()) return async () => undefined;
  setAnswer("unasked");
  await unsubscribe();
  return async () => {
    setAnswer(was);
    await keepSubscribed();
  };
}

/** The profile's subscription dropped on the server, and the browser's own. */
async function unsubscribe(): Promise<void> {
  await notePushDevice(null);
  await unsubscribeHere({ fetch: fetchApi, origin: location.origin }, deviceId()).catch(() => undefined);
  try {
    const registration = await navigator.serviceWorker.getRegistration("/");
    await (await registration?.pushManager.getSubscription())?.unsubscribe();
  } catch {
    // None.
  }
}
