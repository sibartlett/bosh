// Nudges (DESIGN.md#downloads, "Nudges"): a notification when downloads
// wait for this device, by web push. The ask comes once, at a person's
// first download to this device, inside the Download menu; the browser's
// own prompt follows Allow, from that tap. Turning it off is the switch on
// the Downloads page.
//
// The server half is DL5's: until the server has its push routes
// (`/api/v1/push/…`), the subscription is made nowhere, and the ask and the
// switch only remember the answer. Once they exist, `subscribe` sends the
// browser's subscription, and `unsubscribe` takes it back.
import { useSyncExternalStore } from "react";
import { fetchApi } from "../api";
import { deviceId } from "../profile";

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

/**
 * The browser's subscription, sent to the server for this device, where
 * the server takes them (DL5). A server without the route answers 404,
 * and nothing more is done.
 */
export async function subscribe(): Promise<void> {
  try {
    const key = await fetchApi(new Request("/api/v1/push/key", { credentials: "same-origin" }));
    if (!key.ok) return;
    const { key: publicKey } = (await key.json()) as { key?: string };
    if (!publicKey) return;
    const registration = await navigator.serviceWorker.ready;
    const subscription = await registration.pushManager.subscribe({
      userVisibleOnly: true,
      applicationServerKey: base64Url(publicKey),
    });
    await fetchApi(
      new Request(`/api/v1/push/devices/${deviceId()}`, {
        method: "PUT",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json", "X-Requested-With": "web" },
        body: JSON.stringify(subscription.toJSON()),
      }),
    );
  } catch {
    // Nowhere to send it yet, or the browser refused: no nudges.
  }
}

async function unsubscribe(): Promise<void> {
  try {
    const registration = await navigator.serviceWorker.getRegistration("/");
    await (await registration?.pushManager.getSubscription())?.unsubscribe();
  } catch {
    // None.
  }
}

function base64Url(text: string): Uint8Array<ArrayBuffer> {
  const padded = text
    .replace(/-/g, "+")
    .replace(/_/g, "/")
    .padEnd(Math.ceil(text.length / 4) * 4, "=");
  return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0));
}
