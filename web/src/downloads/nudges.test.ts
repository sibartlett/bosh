import { describe, expect, it, vi } from "vitest";
import {
  base64Url,
  DOWNLOADS,
  linkOf,
  OPEN,
  openAt,
  pathOf,
  readNudge,
  renewSubscription,
  showNudge,
  subscribeHere,
  type Subscribing,
} from "./nudges";

const origin = "https://bosh.example";
const device = "0193a000-0000-7000-8000-000000000001";
/** A VAPID public key's bytes, and the server's text of them. */
const key = Uint8Array.from({ length: 65 }, (_, i) => i + 1);
const keyText = btoa(String.fromCharCode(...key))
  .replace(/\+/g, "-")
  .replace(/\//g, "_")
  .replace(/=+$/, "");
const otherKey = Uint8Array.from({ length: 65 }, () => 7);

/** The server's message for a device, as specs/api.md#web-push-messages has it. */
const message = {
  kind: "download_ready",
  reason: "ready",
  title: "Bosh",
  body: "3 downloads are ready for iPhone. Open Bosh to download them.",
  link: "/downloads",
  tag: "downloads-0193a-0193b",
  device,
  profile: "0193b000-0000-7000-8000-000000000002",
  count: 3,
  bytes: 3_400_000_000,
  why: null,
};
const pushed = (data: unknown) => ({ json: () => (typeof data === "string" ? JSON.parse(data) : data) });

describe("a nudge pushed", () => {
  it("shows the server's words, replacing the one before for its device and profile", async () => {
    const showNotification = vi.fn(async () => undefined);
    await showNudge({ showNotification }, readNudge(pushed(message)));
    expect(showNotification).toHaveBeenCalledWith("Bosh", {
      body: "3 downloads are ready for iPhone. Open Bosh to download them.",
      tag: "downloads-0193a-0193b",
      renotify: true,
      icon: "/brand/app-icon-any-192.png",
      data: { link: "/downloads" },
    });
  });

  it("still shows one, opening Downloads, when the message can't be read", () => {
    for (const data of [null, pushed("not json"), pushed(42), pushed({ title: 7, link: "https://elsewhere.example/" })])
      expect(readNudge(data)).toEqual({ title: "Bosh", body: "", link: DOWNLOADS, tag: "downloads" });
  });

  it("opens only a page of the client's", () => {
    expect(pathOf("/downloads")).toBe("/downloads");
    expect(pathOf("/downloads?dl=1#x")).toBe("/downloads?dl=1#x");
    for (const elsewhere of [
      "https://elsewhere.example/",
      "//elsewhere.example/x",
      "/\\elsewhere.example",
      "javascript:alert(1)",
      "downloads",
      "/api/v1/me",
      "/api",
      "/health",
      "/Items/1",
      "//[",
      "/\\[",
      "/../api/v1/me",
      null,
      undefined,
      5,
    ])
      expect(pathOf(elsewhere)).toBe(DOWNLOADS);
    expect(linkOf({ data: { link: "/works/1" } })).toBe("/works/1");
    expect(linkOf({ data: null })).toBe(DOWNLOADS);
  });
});

describe("a nudge tapped", () => {
  const window = (focused: boolean, url = `${origin}/`) => ({
    focused,
    url,
    focus: vi.fn(async () => undefined),
    postMessage: vi.fn(),
  });

  it("shows Bosh open already, the focused window first, and tells it to go to Downloads", async () => {
    const [behind, front] = [window(false), window(true)];
    const openWindow = vi.fn(async () => null);
    await openAt({ matchAll: async () => [behind, front], openWindow }, "/downloads");
    expect(front.focus).toHaveBeenCalled();
    expect(front.postMessage).toHaveBeenCalledWith({ type: OPEN, link: "/downloads" });
    expect(behind.postMessage).not.toHaveBeenCalled();
    expect(openWindow).not.toHaveBeenCalled();
  });

  it("tells it even when it can't be focused", async () => {
    const open = { ...window(false), focus: vi.fn(() => Promise.reject(new Error("no"))) };
    await openAt({ matchAll: async () => [open], openWindow: vi.fn() }, "/downloads");
    expect(open.postMessage).toHaveBeenCalledWith({ type: OPEN, link: "/downloads" });
  });

  it("passes over the demo's windows, the server's and files opened in a tab", async () => {
    const others = ["/demo/", "/api/v1/me", "/Items/1", "/assets/index-abc.js", "/brand/icon.svg", "/poster.jpg"].map(
      (path) => window(true, `${origin}${path}`),
    );
    const bosh = window(false, `${origin}/works/1`);
    const openWindow = vi.fn(async () => null);
    await openAt({ matchAll: async () => others, openWindow }, "/downloads");
    for (const other of others) expect(other.postMessage).not.toHaveBeenCalled();
    expect(openWindow).toHaveBeenCalledWith("/downloads");
    await openAt({ matchAll: async () => [...others, bosh], openWindow }, "/downloads");
    expect(bosh.postMessage).toHaveBeenCalledWith({ type: OPEN, link: "/downloads" });
  });

  it("opens Bosh at Downloads when it isn't open", async () => {
    const openWindow = vi.fn(async () => null);
    await openAt({ matchAll: async () => [], openWindow }, "/downloads");
    expect(openWindow).toHaveBeenCalledWith("/downloads");
  });
});

/** The browser's subscription, as the push manager gives it. */
function subscription(made = key, endpoint = "https://fcm.googleapis.com/fcm/send/abc") {
  return {
    endpoint,
    options: { applicationServerKey: made.buffer, userVisibleOnly: true },
    unsubscribe: vi.fn(async () => true),
    toJSON: () => ({ endpoint, expirationTime: null, keys: { p256dh: "p", auth: "a" } }),
  } as unknown as PushSubscription & { unsubscribe: ReturnType<typeof vi.fn> };
}

/** The browser and the server: what's subscribed in each, and what was sent. */
function place({
  had = null as PushSubscription | null,
  subscribed = false,
  getStatus = 200,
  permission = "granted" as PermissionState,
} = {}) {
  const sent: { method: string; url: string; body: unknown; headers: Headers }[] = [];
  const made = subscription(key, "https://fcm.googleapis.com/fcm/send/new");
  const pushManager = {
    getSubscription: vi.fn(async () => had),
    subscribe: vi.fn(async () => made),
    permissionState: vi.fn(async () => permission),
  };
  const fetch = vi.fn(async (request: Request) => {
    const body = request.method === "POST" ? await request.json() : null;
    sent.push({ method: request.method, url: request.url, body, headers: request.headers });
    if (request.method === "GET") return Response.json({ public_key: keyText, subscribed }, { status: getStatus });
    return new Response(null, { status: 204 });
  });
  const here = { pushManager, fetch, origin } as unknown as Subscribing & {
    pushManager: typeof pushManager;
  };
  return { here, sent, pushManager, made };
}

describe("subscribing", () => {
  it("reads the server's key, subscribes with it, and sends the subscription for this device", async () => {
    const { here, sent, pushManager } = place();
    expect(await subscribeHere(here, device)).toBe("sent");
    expect(sent[0]).toMatchObject({ method: "GET", url: `${origin}/api/v1/notifications/push?device=${device}` });
    expect(pushManager.subscribe).toHaveBeenCalledWith({ userVisibleOnly: true, applicationServerKey: key });
    expect(sent[1]).toMatchObject({
      method: "POST",
      url: `${origin}/api/v1/notifications/push`,
      body: {
        device,
        subscription: {
          endpoint: "https://fcm.googleapis.com/fcm/send/new",
          expirationTime: null,
          keys: { p256dh: "p", auth: "a" },
        },
      },
    });
    expect(sent[1]?.headers.get("X-Requested-With")).toBe("web");
  });

  it("subscribes again where the browser's was made with another key (the server's made anew)", async () => {
    const had = subscription(otherKey);
    const { here, pushManager } = place({ had });
    await subscribeHere(here, device);
    expect(had.unsubscribe).toHaveBeenCalled();
    expect(pushManager.subscribe).toHaveBeenCalled();
  });

  it("sends the browser's own where its key is the server's", async () => {
    const { here, sent, pushManager } = place({ had: subscription() });
    await subscribeHere(here, device);
    expect(pushManager.subscribe).not.toHaveBeenCalled();
    expect((sent[1]?.body as { subscription: { endpoint: string } }).subscription.endpoint).toBe(
      "https://fcm.googleapis.com/fcm/send/abc",
    );
  });

  it("does nothing more where the server has no push", async () => {
    const { here, sent, pushManager } = place({ getStatus: 503 });
    expect(await subscribeHere(here, device)).toBe("no");
    expect(pushManager.subscribe).not.toHaveBeenCalled();
    expect(sent).toHaveLength(1);
  });

  it("sends it again where the server has one already, as it can't say which", async () => {
    const { here, sent, pushManager } = place({ had: subscription(), subscribed: true });
    expect(await subscribeHere(here, device)).toBe("sent");
    expect(pushManager.subscribe).not.toHaveBeenCalled();
    expect(sent.map((s) => s.method)).toEqual(["GET", "POST"]);
  });

  it("subscribes the browser again where it lost its own, though the server has one", async () => {
    const { here, sent, pushManager } = place({ had: null, subscribed: true });
    expect(await subscribeHere(here, device)).toBe("sent");
    expect(pushManager.subscribe).toHaveBeenCalled();
    expect((sent[1]?.body as { subscription: { endpoint: string } }).subscription.endpoint).toBe(
      "https://fcm.googleapis.com/fcm/send/new",
    );
  });
});

describe("a subscription that changed in the worker", () => {
  it("is made again and sent for the device nudges are on for", async () => {
    const { here, sent, pushManager } = place();
    expect(await renewSubscription(here, async () => device)).toBe(true);
    expect(pushManager.subscribe).toHaveBeenCalled();
    expect(sent.map((s) => s.method)).toEqual(["GET", "POST"]);
  });

  it("isn't where nudges are off", async () => {
    const { here, sent } = place();
    expect(await renewSubscription(here, async () => null)).toBe(false);
    expect(sent).toHaveLength(0);
  });

  it("isn't where notifications are no longer allowed", async () => {
    const { here, sent } = place({ permission: "denied" });
    expect(await renewSubscription(here, async () => device)).toBe(false);
    expect(sent).toHaveLength(0);
  });

  it("gives up quietly when the server can't be reached", async () => {
    const { here } = place();
    here.fetch = () => Promise.reject(new TypeError("offline"));
    expect(await renewSubscription(here, async () => device)).toBe(false);
  });
});

it("reads base64url, unpadded", () => {
  expect(base64Url(keyText)).toEqual(key);
});

it("opens security, administrator and move destinations while downloads stay with Downloads", async () => {
  for (const [kind, link, to] of [
    ["security", "/account/sessions", "/account/sessions"],
    ["invitation_used", "/settings/accounts", "/settings/users"],
    ["move_finished", "/settings/moving-in/report", "/settings/moving-in/report"],
    ["move_finished", "/settings/moving-in", "/settings/moving-in"],
    ["download_ready", "/notifications", DOWNLOADS],
  ]) {
    const showNotification = vi.fn(async () => undefined);
    await showNudge({ showNotification }, readNudge(pushed({ ...message, kind, link })));
    expect(showNotification).toHaveBeenCalledWith("Bosh", expect.objectContaining({ data: { link: to } }));
  }
  expect(pathOf("/x/..//outside.invalid")).toBe(DOWNLOADS);
});
