// Nudges (DESIGN.md#downloads, "Nudges"): a notification when downloads
// wait for this device, by web push. The ask comes once, at a person's
// first download to this device, inside the Download menu; the browser's
// own prompt follows Allow, from that tap. Turning it off is the switch on
// the Downloads page. The subscription goes to the server
// (`/api/v1/notifications/push`) for the profile on this device, and again
// as the app opens should it have lapsed; the worker's side is nudges.ts.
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
  if (on) await subscribe();
  return on;
}

/** Not now, or the switch turned off. */
export async function refusePush(): Promise<void> {
  setAnswer("off");
  await unsubscribe();
}

async function here(): Promise<Subscribing> {
  const registration = await navigator.serviceWorker.ready;
  return { pushManager: registration.pushManager, fetch: fetchApi, origin: location.origin };
}

/**
 * The browser's subscription, sent to the server for the profile on this
 * device; with `lapsed`, only where the server or the browser no longer
 * has it. Where the server can't take it (no push yet, a device it
 * doesn't know), nothing more is done.
 */
export async function subscribe(lapsed = false): Promise<void> {
  const device = deviceId();
  try {
    if (await subscribeHere(await here(), device, lapsed)) await notePushDevice(device);
  } catch {
    // The browser refused, or the server couldn't be reached: asked again at the next opening.
  }
}

/**
 * As the app opens, once this device is known to the server: subscribed
 * again where nudges are on and allowed, but the server or the browser
 * lost the subscription (expired, the server's keys made anew, the
 * browser's site data cleared), or another profile has it here.
 */
export function keepSubscribed(): Promise<void> {
  if (!pushPossible() || pushAnswer() !== "on" || Notification.permission !== "granted") return Promise.resolve();
  return subscribe(true);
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
