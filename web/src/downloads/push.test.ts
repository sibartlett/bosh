import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { serve } from "../testing";

// The device kept for the worker, in memory rather than IndexedDB.
const noted = vi.hoisted(() => ({ device: null as string | null }));
vi.mock("./nudges", async (actual) => ({
  ...(await actual<typeof import("./nudges")>()),
  notePushDevice: async (device: string | null) => void (noted.device = device),
}));

const { allowPush, keepSubscribed, leavePush, pushAnswer } = await import("./push");
const { deviceId } = await import("../profile");

const key = btoa(String.fromCharCode(...Array.from({ length: 65 }, (_, i) => i + 1)))
  .replace(/\+/g, "-")
  .replace(/\//g, "_")
  .replace(/=+$/, "");
const route = "/api/v1/notifications/push";

/** A browser that can push: notifications allowed, a worker active, and its subscription. */
function browser() {
  const subscription = {
    endpoint: "https://fcm.googleapis.com/fcm/send/abc",
    options: { applicationServerKey: null },
    unsubscribe: vi.fn(async () => true),
    toJSON: () => ({ endpoint: "https://fcm.googleapis.com/fcm/send/abc", keys: { p256dh: "p", auth: "a" } }),
  };
  let had: typeof subscription | null = null;
  const pushManager = {
    getSubscription: vi.fn(async () => had),
    subscribe: vi.fn(async () => (had = subscription)),
  };
  const registration = { active: {}, pushManager };
  vi.stubGlobal("Notification", { permission: "granted", requestPermission: async () => "granted" });
  vi.stubGlobal("PushManager", class {});
  Object.defineProperty(navigator, "serviceWorker", {
    configurable: true,
    value: { ready: Promise.resolve(registration), getRegistration: async () => registration },
  });
  return { pushManager, subscription };
}

const server = () =>
  serve({
    [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: true } }),
    [`POST ${route}`]: () => ({ status: 204 }),
    [`DELETE ${route}`]: () => ({ status: 204 }),
  });

beforeEach(() => {
  localStorage.clear();
  noted.device = null;
});
afterEach(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "serviceWorker");
});

describe("nudges, from the page", () => {
  it("Allow subscribes this browser for the profile on this device", async () => {
    const { pushManager } = browser();
    const sent = server();
    expect(await allowPush()).toBe(true);
    expect(pushAnswer()).toBe("on");
    await vi.waitFor(() => expect(noted.device).toBe(deviceId()));
    expect(pushManager.subscribe).toHaveBeenCalled();
    expect(sent.find((s) => s.route === `POST ${route}`)?.body).toMatchObject({ device: deviceId() });
  });

  it("sends it again as the app opens, only where nudges are on", async () => {
    browser();
    const sent = server();
    await keepSubscribed();
    expect(sent).toHaveLength(0);
    localStorage.setItem("bosh.downloads.push", "on");
    await keepSubscribed();
    expect(sent.map((s) => s.route)).toEqual([`GET ${route}`, `POST ${route}`]);
  });

  it("signing out drops the subscription and asks the next person afresh; a failed sign-out puts it back", async () => {
    const { subscription } = browser();
    const sent = server();
    await allowPush();
    await vi.waitFor(() => expect(noted.device).toBe(deviceId()));
    const back = await leavePush();
    expect(pushAnswer()).toBe("unasked");
    expect(sent.some((s) => s.route === `DELETE ${route}` && s.url.searchParams.get("device") === deviceId())).toBe(
      true,
    );
    expect(subscription.unsubscribe).toHaveBeenCalled();
    expect(noted.device).toBeNull();
    await back();
    expect(pushAnswer()).toBe("on");
    expect(noted.device).toBe(deviceId());
  });

  it("signing out drops it even where the answer wasn't kept", async () => {
    browser();
    const sent = server();
    await leavePush();
    expect(sent.some((s) => s.route === `DELETE ${route}`)).toBe(true);
  });
});
