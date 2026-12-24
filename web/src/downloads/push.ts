// Nudges (DESIGN.md#downloads, "Nudges"): a notification when downloads
// wait for this device, by web push. The ask comes once, at a person's
// first download to this device, inside the Download menu; the browser's
// own prompt follows Allow, from that tap. Account → Notifications turns off this browser.
// Downloads controls just download reminders. The subscription goes to the server
// (`/api/v1/notifications/push`) for the profile on this device, again
// each time the app opens, and is dropped at signing out; the worker's
// side is nudges.ts.
import { useSyncExternalStore } from "react";
import { fetchApi } from "../api";
import { forNow } from "../askedAs";
import { deviceId } from "../profile";
import { sayWhatItIs } from "./data";
import { cantKeep } from "./device";
import { notePushDevice, subscribeHere, unsubscribeHere, type Subscribed, type Subscribing } from "./nudges";

/** The person's answer, in this browser: unasked, on or off. */
export type PushAnswer = "unasked" | "on" | "off";

/** Why the server last refused this browser's subscription, turning nudges back off; null once one is kept. */
export type PushRefusal = "full" | "unknown";

const KEY = "bosh.downloads.push";
const watchers = new Set<() => void>();
const watch = (changed: () => void) => {
  watchers.add(changed);
  return () => void watchers.delete(changed);
};
let refusal: PushRefusal | null = null;

/** Why the server refused the subscription, this visit: said under the switch. */
export function usePushRefusal(): PushRefusal | null {
  return useSyncExternalStore(watch, () => refusal);
}

export const pushRefusal = () => refusal;

function setRefusal(why: PushRefusal | null) {
  refusal = why;
  watchers.forEach((changed) => changed());
}

/** Another profile has the page: why the last one was refused isn't for it. */
export const forgetRefusal = () => setRefusal(null);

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
  return useSyncExternalStore(watch, pushAnswer);
}

/** Whether this browser could show a nudge: notifications and push both (an iPhone's only in the Home Screen app). */
export function pushPossible(): boolean {
  return typeof Notification !== "undefined" && "PushManager" in globalThis && "serviceWorker" in navigator;
}

/** Whether the browser's settings block notifications for Bosh. */
export function pushBlocked(): boolean {
  return typeof Notification !== "undefined" && Notification.permission === "denied";
}

/** Whether push notifications are on in this browser. */
export function usePushHere(): boolean {
  return usePushAnswer() === "on" && !pushBlocked();
}

/** How long Allow waits to hear whether the server took the subscription, before saying it's on. */
const HEARD_WITHIN = 4_000;

/**
 * Allow: the browser's prompt, from the tap that asked; on only if it
 * agrees, and `refused` where the server refuses the subscription (said
 * on Downloads). Sent in the background past a moment: the answer is the
 * person's at once, while a worker may still be installing.
 */
export async function allowPush(): Promise<"on" | "off" | "refused"> {
  // For the profile that asked, however long the prompt stays open.
  const ask = forNow(subscribe);
  let permission: NotificationPermission = "denied";
  try {
    permission = await Notification.requestPermission();
  } catch {
    // Refused outright.
  }
  const on = permission === "granted";
  setAnswer(on ? "on" : "off");
  if (!on) return "off";
  setRefusal(null);
  const heard = await Promise.race([
    ask(true),
    new Promise<null>((resolve) => setTimeout(() => resolve(null), HEARD_WITHIN)),
  ]);
  return heard === "full" || heard === "unknown" ? "refused" : "on";
}

/** Not now, or the switch turned off. */
export async function refusePush(): Promise<void> {
  setAnswer("off");
  setRefusal(null);
  await unsubscribe();
}

/** How long Allow waits for a worker still installing: there may never be one (none registered, storage refused). */
const WORKER_WITHIN = 10_000;

/** The worker's push manager, once a worker is active, or null when none is within a while. */
async function here(): Promise<Subscribing | null> {
  // For the profile now, however long the worker takes.
  const send = forNow(fetchApi);
  let late: ReturnType<typeof setTimeout> | undefined;
  const registration = await Promise.race([
    navigator.serviceWorker.ready,
    new Promise<null>((resolve) => (late = setTimeout(() => resolve(null), WORKER_WITHIN))),
  ]);
  clearTimeout(late);
  if (!registration) return null;
  return { pushManager: registration.pushManager, fetch: send, origin: location.origin };
}

/**
 * The browser's subscription, sent to the server for the profile on this
 * device. A device the server doesn't know (removed elsewhere) says what
 * it is again, and the subscription goes once more, then without download
 * reminders, for a profile that may not download here. Refused (a device
 * still unknown, or 10 others with one already), nudges turn back off,
 * with why; where the server can't take it (no push yet), or there's no
 * worker yet, nothing more is done. Still unknown as the app opens
 * (`asked` false), it's this profile's alone (its limits leave this
 * device out): the browser's answer stays, for the others. Without
 * `downloads`, only the profile's other notifications are asked for.
 */
async function subscribe(asked: boolean, downloads = true): Promise<Subscribed | null> {
  const device = deviceId();
  const say = forNow(sayWhatItIs);
  try {
    const place = await here();
    if (!place) return null;
    let sent = await subscribeHere(place, device, downloads);
    if (sent === "unknown") {
      await say(device, !cantKeep());
      sent = await subscribeHere(place, device, downloads);
      // Known now, so it's downloads this profile may not have here.
      if (sent === "unknown" && downloads) sent = await subscribeHere(place, device, false);
    }
    if (sent === "sent") {
      await notePushDevice(device);
      setRefusal(null);
    } else if (sent === "full" || (sent === "unknown" && asked)) {
      setAnswer("off");
      setRefusal(sent);
      await notePushDevice(null);
    }
    return sent;
  } catch {
    // The browser refused, or the server couldn't be reached: sent again at the next opening.
    return null;
  }
}

/**
 * As the app opens, once this device is known to the server, where nudges
 * are on and allowed: sent again, as the server expects, so one that
 * lapsed there (expired, the server's keys made anew, another profile of
 * this browser's renewing the browser's) holds again; the same one sent
 * again changes nothing there. Without `downloads`, where this device
 * doesn't collect the profile's.
 */
export function keepSubscribed(downloads = true): Promise<void> {
  if (!pushPossible() || pushAnswer() !== "on" || Notification.permission !== "granted") return Promise.resolve();
  return subscribe(false, downloads).then(() => undefined);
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
  const send = forNow(fetchApi);
  await notePushDevice(null);
  await unsubscribeHere({ fetch: send, origin: location.origin }, deviceId()).catch(() => undefined);
  try {
    const registration = await navigator.serviceWorker.getRegistration("/");
    await (await registration?.pushManager.getSubscription())?.unsubscribe();
  } catch {
    // None.
  }
}
