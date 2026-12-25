import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forgetTakenUp, isDropped, SWITCHED, takeUp } from "../askedAs";
import { serve } from "../testing";

// The device kept for the worker, in memory rather than IndexedDB.
const noted = vi.hoisted(() => ({ device: null as string | null }));
vi.mock("./nudges", async (actual) => ({
  ...(await actual<typeof import("./nudges")>()),
  notePushDevice: async (device: string | null) => void (noted.device = device),
}));

const {
  allowPush,
  askPushAfresh,
  keepSubscribed,
  leavePush,
  pushAnswer,
  pushRefusal: refusedNow,
} = await import("./push");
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
  forgetTakenUp();
});

describe("nudges, from the page", () => {
  it("Allow answered once another tab switched profile subscribes no one", async () => {
    browser();
    const requestPermission = async () => {
      takeUp("kid", true);
      return "granted";
    };
    vi.stubGlobal("Notification", { permission: "granted", requestPermission });
    const sent = server();
    takeUp("p");
    expect(await allowPush()).toBe("switched");
    expect(sent).toEqual([]);
    // Nor are they on for the next profile, which allowed nothing.
    expect(pushAnswer()).toBe("unasked");
    expect(isDropped()).toBe(true);
    await keepSubscribed();
    expect(sent).toEqual([]);
  });

  it.each([
    ["not heard by the server", { status: 409, body: { code: SWITCHED, message: "" } }],
    ["refused by it", { status: 429, body: { reason: "limit_reached", message: "" } }],
  ])("Allow %s, as another tab switched profile, is taken back before the next one's is sent", async (_, answer) => {
    browser();
    let kept: Promise<void> | undefined;
    const sent = serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: () => {
        takeUp("kid", true);
        // The page, the kid's now, sends what's on in this browser again.
        kept = keepSubscribed();
        return answer;
      },
    });
    takeUp("p");
    expect(await allowPush()).toBe("switched");
    await kept;
    expect(sent.map((s) => s.route)).toEqual([`GET ${route}`, `POST ${route}`]);
    expect(pushAnswer()).toBe("unasked");
    expect(refusedNow()).toBeNull();
    expect(isDropped()).toBe(true);
  });

  it("Allow the server took just before another tab switched stands", async () => {
    browser();
    serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: () => {
        takeUp("kid", true);
        return { status: 204 };
      },
    });
    takeUp("p");
    expect(await allowPush()).toBe("switched");
    expect(pushAnswer()).toBe("on");
    // That downloads being ready is told wasn't saved for them, though.
    expect(isDropped()).toBe(true);
  });

  it("Allow subscribes this browser for the profile on this device", async () => {
    const { pushManager } = browser();
    const sent = server();
    expect(await allowPush()).toBe("on");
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

  it("where nothing is collected, asks for the other notifications and never claims to keep downloads", async () => {
    browser();
    localStorage.setItem("bosh.downloads.push", "on");
    const device = `PUT /api/v1/devices/${deviceId()}`;
    let known = false;
    const sent = serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: () => (known ? { status: 204 } : { status: 404, body: { code: "not_found", message: "" } }),
      [device]: () => ((known = true), { status: 200, body: {} }),
    });
    await keepSubscribed(false);
    const posts = sent.filter((s) => s.route === `POST ${route}`);
    expect(posts.map((s) => (s.body as { downloads?: boolean }).downloads)).toEqual([false, false]);
    expect(sent.find((s) => s.route === device)?.body).toMatchObject({ keeps_downloads: false });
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

  it("turns back off, saying why, where the server has the profile's on 10 other devices", async () => {
    browser();
    serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: () => ({ status: 429, body: { reason: "limit_reached", message: "" } }),
      [`DELETE ${route}`]: () => ({ status: 204 }),
    });
    expect(await allowPush()).toBe("refused");
    expect(pushAnswer()).toBe("off");
    expect(refusedNow()).toBe("full");
    expect(noted.device).toBeNull();
  });

  it("says what this device is again where the server doesn't know it, and sends it once more", async () => {
    browser();
    let posts = 0;
    const sent = serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: () =>
        ++posts === 1 ? { status: 404, body: { code: "not_found", message: "" } } : { status: 204 },
      [`PUT /api/v1/devices/${deviceId()}`]: () => ({ status: 200, body: {} }),
    });
    expect(await allowPush()).toBe("on");
    expect(sent.map((s) => s.route)).toEqual([
      `GET ${route}`,
      `POST ${route}`,
      `PUT /api/v1/devices/${deviceId()}`,
      `GET ${route}`,
      `POST ${route}`,
    ]);
    expect(refusedNow()).toBeNull();
  });

  it("subscribes a profile that may not download to its other notifications", async () => {
    browser();
    const sent = serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: (body) =>
        (body as { downloads?: boolean }).downloads === false
          ? { status: 204 }
          : { status: 404, body: { code: "not_found", message: "" } },
      [`PUT /api/v1/devices/${deviceId()}`]: () => ({ status: 200, body: {} }),
    });
    expect(await allowPush()).toBe("on");
    expect(refusedNow()).toBeNull();
    expect(sent.filter((s) => s.route === `POST ${route}`)).toHaveLength(3);
  });

  it("turns back off where the server still doesn't know this device", async () => {
    browser();
    serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: () => ({ status: 404, body: { code: "not_found", message: "" } }),
      [`PUT /api/v1/devices/${deviceId()}`]: () => ({ status: 200, body: {} }),
    });
    expect(await allowPush()).toBe("refused");
    expect(refusedNow()).toBe("unknown");
    expect(pushAnswer()).toBe("off");
  });

  it("as the app opens, a profile whose limits leave this device out leaves the browser's answer on", async () => {
    browser();
    localStorage.setItem("bosh.downloads.push", "on");
    serve({
      [`GET ${route}`]: () => ({ status: 200, body: { public_key: key, subscribed: false } }),
      [`POST ${route}`]: () => ({ status: 404, body: { code: "not_found", message: "" } }),
      [`PUT /api/v1/devices/${deviceId()}`]: () => ({ status: 200, body: {} }),
    });
    await keepSubscribed();
    expect(pushAnswer()).toBe("on");
  });

  it("someone else signed in here is asked afresh, the browser's subscription dropped before theirs is made", async () => {
    const { pushManager, subscription } = browser();
    const sent = server();
    await allowPush();
    await vi.waitFor(() => expect(noted.device).toBe(deviceId()));
    sent.length = 0;
    const order: string[] = [];
    subscription.unsubscribe.mockImplementation(async () => (order.push("dropped"), true));
    pushManager.subscribe.mockImplementation(async () => (order.push("made"), subscription));
    pushManager.getSubscription.mockImplementation(async () => (order.includes("dropped") ? null : subscription));
    askPushAfresh();
    expect(pushAnswer()).toBe("unasked");
    // The worker subscribes no one again by itself, and the server isn't told: it dropped the last one's.
    await vi.waitFor(() => expect(order).toEqual(["dropped"]));
    expect(noted.device).toBeNull();
    await keepSubscribed();
    expect(sent).toEqual([]);

    // Allowed at once by the next person.
    order.length = 0;
    askPushAfresh();
    expect(await allowPush()).toBe("on");
    expect(order).toEqual(["dropped", "made"]);
    await vi.waitFor(() => expect(noted.device).toBe(deviceId()));
  });

  it("signing out drops it even where the answer wasn't kept", async () => {
    browser();
    const sent = server();
    await leavePush();
    expect(sent.some((s) => s.route === `DELETE ${route}`)).toBe(true);
  });
});
