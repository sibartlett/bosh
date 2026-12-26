import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import * as api from "../api";
import { deviceId } from "../profile";
import { forgetShellShown } from "../shell/Shell";
import { ARABIC, at, HEBREW, leftToRight, serve, start, type Route } from "../testing";

const ALEX = "pa";
const RILEY = "pr";
const IPHONE = "d1";
const OLD_IPHONE = "d2";
const IPAD = "d3";
const DAY = 86_400_000;
const IPHONE_SAFARI =
  "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Version/18.1 Mobile Safari/604.1";

const alexMe = {
  account: { id: "a", name: "Alex" },
  profile: { id: ALEX, name: "Alex", role: "owner", main: true, downloads: true },
};
const rileyMe = {
  account: { id: "a", name: "Alex" },
  profile: { id: RILEY, name: "Riley", role: "member", main: false, downloads: true },
};

const download = (id: string, device: string, title: string, state: string, more: object = {}) => ({
  id,
  work: `w-${id}`,
  copy: `c-${id}`,
  title,
  device,
  size: "720p",
  state,
  removing: false,
  asked: Date.now() - DAY,
  ...more,
});
const device = (id: string, name: string, seen: number, downloads: object[], more: object = {}) => ({
  id,
  name,
  own_name: name,
  kind: "browser",
  seen,
  keeps_downloads: true,
  may_download: true,
  remove_watched: false,
  downloads,
  ...more,
});

function signedIn(who: typeof alexMe, more: Record<string, Route> = {}) {
  const manages = who === alexMe;
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: {
        downloads: manages
          ? [download("x1", IPHONE, "Arrival", "converting", { progress: 0.4 })]
          : [download("x3", IPAD, "Paddington", "ready", { ready: Date.now() - 3_600_000 })],
        others: manages
          ? [{ profile: RILEY, profile_name: "Riley", download: download("x2", IPAD, "Paddington", "ready") }]
          : [],
      },
    }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: {
        devices: [
          device(IPHONE, "iPhone · Bosh app", Date.now() - 2 * DAY, [
            { profile: ALEX, name: "Alex", count: 1, bytes: 1e9 },
          ]),
          device(OLD_IPHONE, "iPhone · Bosh app", Date.now() - 21 * DAY, []),
          device(IPAD, "iPad · Bosh app", Date.now() - DAY, [
            { profile: RILEY, name: "Riley", count: 2, bytes: 2e9 },
            ...(manages ? [{ profile: ALEX, name: "Alex", count: 1, bytes: 1e9 }] : []),
          ]),
        ],
        may_send: true,
        may_manage: manages,
        chosen: manages ? [{ profile: "pm", name: "Maya", devices: [IPAD] }] : [],
      },
    }),
    ...more,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  vi.stubGlobal("isSecureContext", true);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("where this browser can't keep downloads, the page is the other devices': twins told apart, Mine and Everyone", async () => {
  signedIn(alexMe);
  start("/downloads");
  expect(await screen.findByRole("heading", { name: "This browser can’t keep downloads" })).toBeTruthy();
  // Two iPhones of one name, each said with when it last opened Bosh.
  expect(await screen.findByRole("heading", { name: /iPhone · Bosh app \(opened 2 days ago\)/ })).toBeTruthy();
  expect(screen.getByText("Arrival")).toBeTruthy();
  expect(screen.queryByText("Paddington")).toBeNull();
  await userEvent.click(screen.getByLabelText("Everyone"));
  expect(await screen.findByText("Paddington")).toBeTruthy();
  expect(screen.getByText("Riley")).toBeTruthy();
});

test("retry asks the server again for a failed download, from this device", async () => {
  const sent = signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: {
        downloads: [download("x4", IPAD, "Charge", "failed")],
        others: [{ profile: RILEY, profile_name: "Riley", download: download("x5", IPAD, "Other", "failed") }],
      },
    }),
    "POST /api/v1/conversions/x4/again": () => ({ status: 201, body: { downloads: [] } }),
  });
  start("/downloads");
  await userEvent.click(await screen.findByLabelText("Everyone"));
  const retries = await screen.findAllByRole("button", { name: /Try again/i });
  expect(retries).toHaveLength(1);
  await userEvent.click(retries[0]!);
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/conversions/x4/again")?.body).toEqual({ from: deviceId() }),
  );
});

test("another device's rows say about how long a conversion has left, and a failed one has the alert icon", async () => {
  signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: {
        downloads: [
          download("x1", IPHONE, "Arrival", "converting", { progress: 0.4, left_ms: 12 * 60_000 }),
          download("x4", IPAD, "Charge", "failed", { error: "conversion" }),
        ],
        others: [],
      },
    }),
  });
  start("/downloads");
  expect(await screen.findByText("Converting 40% · about 12 min")).toBeTruthy();
  // The bar's name doesn't change with the time.
  expect(screen.getByRole("progressbar", { name: "Converted so far" })).toBeTruthy();
  expect(screen.getByText("The server couldn’t convert it.").querySelector("svg")).toBeTruthy();
});

test("why Try again was refused shows in another device's row until the row is cleared", async () => {
  signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: { downloads: [download("x4", IPAD, "Charge", "failed", { error: "conversion" })], others: [] },
    }),
    "POST /api/v1/conversions/x4/again": () => ({
      status: 429,
      body: { code: "limit_reached", message: "Too many are waiting." },
    }),
  });
  start("/downloads");
  await userEvent.click(await screen.findByRole("button", { name: /^Try again/ }));
  const why = await screen.findByText("Too many are waiting.", { selector: "li *" });
  // Focus stays on it, to press it again.
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Try again/ }));
  expect(why.className).toContain("is-failed");
  expect(why.querySelector("svg")).toBeTruthy();
  expect(screen.queryByText("The server couldn’t convert it.")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Clear Charge" }));
  await userEvent.click(screen.getByRole("button", { name: /^Undo/ }));
  expect(screen.getByText("The server couldn’t convert it.")).toBeTruthy();
});

test("while a switch is being answered, nothing on Other devices is removed or put back, and nothing says it was", async () => {
  let answer = (_: { status: number; body: object }) => {};
  const asked: unknown[] = [];
  let who = alexMe;
  signedIn(alexMe, {
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: { downloads: ["x1", "x2"].map((id) => download(id, IPAD, `Film ${id}`, "on_device")), others: [] },
    }),
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: [
        { id: ALEX, name: "Alex", main: true, current: true, pin_needed: false },
        { id: RILEY, name: "Riley", main: false, current: false, pin_needed: false },
      ],
    }),
    "POST /api/v1/auth/switch": (body) => {
      asked.push((body as { removed?: string[] }).removed);
      return new Promise<{ status: number; body: object }>((resolve) => (answer = resolve));
    },
  });
  start("/downloads");
  const heard = () => document.getElementById("announce")!.textContent;
  const button = (name: string) => screen.getByRole("button", { name });
  await userEvent.click(await screen.findByRole("button", { name: "Remove Film x1 from iPad" }));
  await waitFor(() => expect(heard()).toMatch(/^Film x1 goes/));
  const before = heard();
  await userEvent.click(button("User menu for Alex"));
  await userEvent.click(await screen.findByRole("button", { name: "Switch to Riley" }));
  await waitFor(() => expect(asked).toEqual([["x1"]]));
  // Pressed while the server has the switch: neither is done, or said.
  const [remove, undo] = [button("Remove Film x2 from iPad"), button("Undo removing Film x1")];
  for (const each of [remove, undo]) {
    expect(each.getAttribute("aria-disabled")).toBe("true");
    await userEvent.click(each);
  }
  expect(screen.queryByRole("button", { name: "Undo removing Film x2" })).toBeNull();
  expect(button("Undo removing Film x1")).toBeTruthy();
  expect(heard()).toBe(before);
  // Not made: they do again.
  await act(async () => answer({ status: 500, body: { code: "internal", message: "It broke." } }));
  await waitFor(() => expect(button("Remove Film x2 from iPad").getAttribute("aria-disabled")).toBeNull());
  await userEvent.click(button("Remove Film x2 from iPad"));
  expect(button("Undo removing Film x2")).toBeTruthy();
  // Asked for again, it takes both with it.
  if (!screen.queryByRole("button", { name: "Switch to Riley" })) await userEvent.click(button("User menu for Alex"));
  await userEvent.click(await screen.findByRole("button", { name: "Switch to Riley" }));
  await waitFor(() => expect(asked[1]).toEqual(["x1", "x2"]));
  who = rileyMe;
  await act(async () => answer({ status: 200, body: rileyMe }));
  expect(await screen.findByRole("button", { name: "User menu for Riley" })).toBeTruthy();
});

test("a failed one whose copy is still there, cleared, says when it goes, before and after leaving the page", async () => {
  let list = [
    download("x4", IPAD, "Charge", "failed", { error: "not_allowed", removing: true }),
    download("x5", IPAD, "Sprite", "failed", { error: "conversion" }),
  ];
  const sent = signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: list, others: [] } }),
    "DELETE /api/v1/conversions/x4": () => {
      list = [download("x4", IPAD, "Charge", "on_device", { removing: true })];
      return { status: 204 };
    },
    "DELETE /api/v1/conversions/x5": () => ({ status: 204 }),
  });
  const heard = () => document.getElementById("announce")!.textContent;
  start("/downloads");
  await userEvent.click(await screen.findByRole("button", { name: "Clear Charge" }));
  const row = within(screen.getByText("Charge").closest("li")!);
  expect(row.getByText("Removed · it goes when Bosh opens there")).toBeTruthy();
  await waitFor(() => expect(heard()).toBe("Charge goes from iPad the next time Bosh opens there."));
  // In the button's place.
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Undo removing Charge" }));
  await userEvent.click(document.activeElement!);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Clear Charge" }));
  await userEvent.click(document.activeElement!);
  // One with nothing there is only cleared.
  await userEvent.click(screen.getByRole("button", { name: "Clear Sprite" }));
  await waitFor(() => expect(heard()).toBe("Cleared Sprite."));
  const main = within(screen.getByRole("navigation", { name: "Main navigation" }));
  await userEvent.click(main.getByRole("link", { name: "Home" }));
  await waitFor(() => expect(sent.filter((s) => s.route.startsWith("DELETE"))).toHaveLength(2));
  await userEvent.click(main.getByRole("link", { name: "Downloads" }));
  expect(await screen.findByText("Removed · it goes when Bosh opens there")).toBeTruthy();
  expect(screen.queryByText("Sprite")).toBeNull();
});

test("a failed one just cleared keeps no color of a failure, whether its device is still to remove it or not", async () => {
  signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: {
        downloads: [
          download("x4", IPAD, "Charge", "failed", { error: "not_allowed", removing: true }),
          download("x5", IPAD, "Sprite", "failed", { error: "conversion" }),
        ],
        others: [],
      },
    }),
  });
  start("/downloads");
  for (const [title, words] of [
    ["Charge", "Removed · it goes when Bosh opens there"],
    ["Sprite", "Removed"],
  ] as const) {
    await userEvent.click(await screen.findByRole("button", { name: `Clear ${title}` }));
    const row = screen.getByText(title).closest("li")!;
    expect([...row.classList]).not.toContain("is-failed");
    expect([...within(row).getByText(words).classList]).not.toContain("is-failed");
    // Undone, it's a failure again.
    await userEvent.click(screen.getByRole("button", { name: `Undo removing ${title}` }));
    expect([...screen.getByText(title).closest("li")!.classList]).toContain("is-failed");
  }
});

test("a browser that can't keep downloads now says its own failed one goes later, as it's then listed", async () => {
  localStorage.setItem("bosh.device", IPAD);
  let list = [download("x4", IPAD, "Charge", "failed", { error: "not_allowed", removing: true })];
  signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: list, others: [] } }),
    "DELETE /api/v1/conversions/x4": () => {
      list = [download("x4", IPAD, "Charge", "on_device", { removing: true })];
      return { status: 204 };
    },
  });
  start("/downloads");
  await userEvent.click(await screen.findByRole("button", { name: "Clear Charge" }));
  expect(screen.getByText("Removed · it goes when Bosh opens there")).toBeTruthy();
  await waitFor(() =>
    expect(document.getElementById("announce")!.textContent).toBe(
      "Charge goes from iPad the next time Bosh opens there.",
    ),
  );
  const main = within(screen.getByRole("navigation", { name: "Main navigation" }));
  await userEvent.click(main.getByRole("link", { name: "Home" }));
  await waitFor(() => expect(list[0]!.state).toBe("on_device"));
  await userEvent.click(main.getByRole("link", { name: "Downloads" }));
  expect(await screen.findByText("Removed · it goes when Bosh opens there")).toBeTruthy();
});

test("removing a device says whose downloads end and where a profile's chosen devices are left", async () => {
  const sent = signedIn(alexMe, { [`DELETE /api/v1/devices/${IPAD}`]: () => ({ status: 204 }) });
  start("/downloads");
  // Behind the device's ⋯, at the end of its heading.
  await userEvent.click(await screen.findByRole("button", { name: "More for iPad · Bosh app" }));
  await userEvent.click(await screen.findByRole("button", { name: "Remove iPad · Bosh app" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove iPad · Bosh app?" });
  expect(
    within(dialog).getByText(
      /Its 3 downloads end: 1 of yours and 2 of Riley’s\. .* Maya then downloads nowhere, until Alex chooses a device\./,
    ),
  ).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Remove device" }));
  await waitFor(() => expect(sent.some((s) => s.route === `DELETE /api/v1/devices/${IPAD}`)).toBe(true));
});

test("removing a device leaves focus on the page's heading, its ⋯ gone with it, and renaming one on its ⋯", async () => {
  let devices = [
    device(IPHONE, "iPhone · Bosh app", Date.now() - 2 * DAY, []),
    device(IPAD, "iPad · Bosh app", Date.now() - DAY, []),
  ];
  signedIn(alexMe, {
    "GET /api/v1/devices": () => ({ status: 200, body: { devices, may_send: true, may_manage: true, chosen: [] } }),
    [`PATCH /api/v1/devices/${IPAD}`]: () => {
      devices = devices.map((d) => (d.id === IPAD ? { ...d, name: "Kitchen" } : d));
      return { status: 200, body: devices[1]! };
    },
    [`DELETE /api/v1/devices/${IPAD}`]: () => {
      devices = devices.filter((d) => d.id !== IPAD);
      return { status: 204 };
    },
  });
  start("/downloads");
  await userEvent.click(await screen.findByRole("button", { name: "More for iPad · Bosh app" }));
  await userEvent.click(await screen.findByRole("button", { name: "Rename iPad · Bosh app" }));
  await userEvent.type(await screen.findByLabelText("Name"), "Kitchen");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  const more = await screen.findByRole("button", { name: "More for Kitchen" });
  await waitFor(() => expect(document.activeElement).toBe(more));
  await userEvent.click(more);
  await userEvent.click(await screen.findByRole("button", { name: "Remove Kitchen" }));
  await userEvent.click(await screen.findByRole("button", { name: "Remove device" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.queryByRole("button", { name: "More for Kitchen" })).toBeNull();
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 })));
});

/** Other devices with two iPhones, one last opened `old` days ago, the other `lately`. */
const twoPhones = (
  who: typeof alexMe,
  old: number,
  lately: number,
  more: object = {},
  routes: Record<string, Route> = {},
) =>
  signedIn(who, {
    ...routes,
    "GET /api/v1/devices": () => ({
      status: 200,
      body: {
        devices: [
          device(IPHONE, "iPhone · Bosh app", Date.now() - lately * DAY, []),
          device(OLD_IPHONE, "iPhone · Bosh app", Date.now() - old * DAY, []),
          device(IPAD, "iPad · Bosh app", Date.now() - 40 * DAY, []),
        ].map((d) => ({ ...d, ...(d.id === OLD_IPHONE && more) })),
        may_send: true,
        may_manage: who === alexMe,
        chosen: [],
      },
    }),
    [`DELETE /api/v1/devices/${OLD_IPHONE}`]: () => ({ status: 204 }),
  });

test("an iPhone unopened for a month beside another in use is suggested for removal, which asks as its menu does", async () => {
  const sent = twoPhones(alexMe, 35, 2);
  start("/downloads");
  const line = await screen.findByText(
    "Another iPhone opened Bosh 2 days ago. If this one isn’t used any more, remove it.",
  );
  // On the older one alone; the iPad, as long unopened, has no other.
  const old = line.closest("section")!;
  expect(within(old).getByRole("heading", { name: /opened last month/ })).toBeTruthy();
  expect(screen.getAllByText(/^Another /)).toHaveLength(1);
  await userEvent.click(within(old).getByRole("button", { name: /^Remove iPhone/ }));
  const dialog = await screen.findByRole("dialog", { name: /^Remove iPhone · Bosh app/ });
  const removed = () => sent.some((s) => s.route === `DELETE /api/v1/devices/${OLD_IPHONE}`);
  expect(removed()).toBe(false);
  await userEvent.click(within(dialog).getByRole("button", { name: "Remove device" }));
  await waitFor(() => expect(removed()).toBe(true));
});

test("it's suggested with nothing downloaded on any of them", async () => {
  twoPhones(
    alexMe,
    35,
    2,
    {},
    { "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [], others: [] } }) },
  );
  start("/downloads");
  expect(await screen.findByText(/^Another iPhone opened Bosh/)).toBeTruthy();
});

test.each([
  ["unopened for less than a month", alexMe, 29, 2, {}],
  ["beside one not opened this week", alexMe, 35, 8, {}],
  ["with a name someone gave it", alexMe, 35, 2, { own_name: "iPhone · Safari" }],
  ["to a profile that doesn't manage devices", rileyMe, 35, 2, {}],
])("no iPhone is suggested for removal %s", async (_, who, old, lately, more) => {
  twoPhones(who, old, lately, more);
  start("/downloads");
  await screen.findAllByRole("heading", { name: /^iPhone/ });
  expect(screen.queryByText(/^Another /)).toBeNull();
});

test("a profile that doesn't manage has no Rename, Remove or Everyone", async () => {
  signedIn(rileyMe);
  start("/downloads");
  expect(await screen.findByText("Paddington")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^Remove iPad/ })).toBeNull();
  expect(screen.queryByRole("button", { name: /^More for/ })).toBeNull();
  expect(screen.queryByRole("button", { name: /^Rename/ })).toBeNull();
  expect(screen.queryByLabelText("Everyone")).toBeNull();
});

test("in Safari on an iPhone, outside the Home Screen app, This device says how to install and Other devices is a tab", async () => {
  Object.defineProperty(navigator, "userAgent", { configurable: true, get: () => IPHONE_SAFARI });
  try {
    signedIn(alexMe);
    start();
    const sidebar = within(await screen.findByRole("navigation", { name: "Main navigation" }));
    await userEvent.click(sidebar.getByRole("link", { name: "Downloads" }));
    expect(await screen.findByRole("heading", { name: "Keep downloads on this iPhone" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "This device" }).getAttribute("aria-current")).toBe("page");
    // Mine and Everyone at the title's end on both tabs.
    expect(await screen.findByLabelText("Everyone")).toBeTruthy();
    expect(screen.queryByText("Arrival")).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Other devices" }));
    expect(await screen.findByText("Arrival")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Keep downloads on this iPhone" })).toBeNull();
    expect(screen.getByLabelText("Everyone")).toBeTruthy();
  } finally {
    Reflect.deleteProperty(navigator, "userAgent");
  }
});

test("in the demo, Downloads opens on Other devices from any link, and This device from its own", async () => {
  vi.spyOn(api, "usesServerTransport").mockReturnValue(false);
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(IPHONE_SAFARI);
  signedIn(alexMe);
  start();
  const sidebar = within(await screen.findByRole("navigation", { name: "Main navigation" }));
  const phone = within(screen.getByRole("navigation", { name: "Main navigation on phones" }));
  const downloads = phone.getByRole("link", { name: "Downloads" });
  await userEvent.click(downloads);
  expect(await screen.findByRole("heading", { name: /iPhone · Bosh app \(opened 2 days ago\)/ })).toBeTruthy();
  expect(screen.getByRole("heading", { name: /^iPad · Bosh app/ })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Other devices" }).getAttribute("aria-current")).toBe("page");
  // Chosen again there, it's no step to go back over.
  await userEvent.click(downloads);
  expect(at.current).toBe("/downloads/other");
  act(() => at.go(-1));
  await waitFor(() => expect(at.current).toBe("/"));
  await userEvent.click(downloads);
  await userEvent.click(await screen.findByRole("link", { name: "This device" }));
  expect(await screen.findByRole("heading", { name: "Keep downloads on this iPhone" })).toBeTruthy();
  expect(downloads.getAttribute("aria-current")).toBe("page");
  await userEvent.click(sidebar.getByRole("link", { name: "Downloads" }));
  expect(await screen.findByRole("heading", { name: /^iPad · Bosh app/ })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Other devices" }).getAttribute("aria-current")).toBe("page");
  // A link that says nothing about the demo.
  cleanup();
  signedIn(alexMe);
  start("/downloads");
  expect(await screen.findByRole("heading", { name: /^iPad · Bosh app/ })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Other devices" }).getAttribute("aria-current")).toBe("page");
});

test("the demo doesn't say this browser can't keep downloads, as a server's page does", async () => {
  signedIn(alexMe);
  start("/downloads");
  expect(await screen.findByRole("heading", { name: "This browser can’t keep downloads" })).toBeTruthy();
  cleanup();
  vi.spyOn(api, "usesServerTransport").mockReturnValue(false);
  signedIn(alexMe);
  start("/downloads");
  expect(await screen.findByRole("heading", { name: /^iPad · Bosh app/ })).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "This browser can’t keep downloads" })).toBeNull();
});

test("canceling another device's download goes through the API transport when leaving Downloads", async () => {
  const sent = signedIn(alexMe, { "DELETE /api/v1/conversions/x1": () => ({ status: 204 }) });
  // The demo's transport, standing in for the server: the cancel must reach it.
  const routed: string[] = [];
  api.setApiTransport((input, init) => {
    const request = input instanceof Request ? input : new Request(input, init);
    routed.push(`${request.method} ${new URL(request.url).pathname}`);
    return globalThis.fetch(request);
  });
  onTestFinished(() => api.setApiTransport(undefined!));
  start("/downloads/other");
  const cancel = await screen.findByRole("button", { name: /Cancel Arrival for iPhone/ });
  expect(screen.queryByRole("heading", { name: "This browser can’t keep downloads" })).toBeNull();
  await userEvent.click(cancel);
  expect(screen.getByRole("button", { name: "Undo canceling Arrival" })).toBeTruthy();
  expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
  const sidebar = within(screen.getByRole("navigation", { name: "Main navigation" }));
  await userEvent.click(sidebar.getByRole("link", { name: "Home" }));
  await waitFor(() => expect(routed).toContain("DELETE /api/v1/conversions/x1"));
});

/** Alex's Arrival on its way to the iPhone, canceled on Other devices with Undo still offered; `arrive` has it get there. */
async function canceledArrival() {
  let arrival = download("x1", IPHONE, "Arrival", "collecting");
  const arrive = (state: typeof arrival.state = "on_device") => void (arrival = { ...arrival, state });
  const sent = signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [arrival], others: [] } }),
    "DELETE /api/v1/conversions/x1": (_, url) => {
      if (url.searchParams.get("coming") === "true" && ["on_device", "failed"].includes(arrival.state))
        return { status: 409, body: { code: "conflict", message: "That can't change now." } };
      arrival = { ...arrival, removing: true };
      return { status: 204 };
    },
  });
  const { client } = start("/downloads/other");
  await userEvent.click(await screen.findByRole("button", { name: /^Cancel Arrival for iPhone/ }));
  await screen.findByRole("button", { name: "Undo canceling Arrival" });
  const said = () => document.getElementById("announce")!.textContent;
  const canceled = () => sent.filter((s) => s.route.startsWith("DELETE")).map((s) => s.url.search);
  return { client, arrive, said, canceled };
}
const ARRIVED = /^Arrival had already reached iPhone/;
const NONE_COMING = /^Arrival was no longer on its way to iPhone/;

test("canceled there but arrived before the page is left, it stays, and that's said", async () => {
  const { arrive, said, canceled } = await canceledArrival();
  // The page hasn't heard.
  arrive();
  await userEvent.click(
    within(screen.getByRole("navigation", { name: "Main navigation" })).getByRole("link", { name: "Home" }),
  );
  await waitFor(() => expect(said()).toMatch(ARRIVED));
  expect(canceled()).toEqual(["?coming=true"]);
});

test("canceled there but failed before the page is left, it isn't said to have arrived", async () => {
  const { arrive, said, canceled } = await canceledArrival();
  // The page hasn't heard.
  arrive("failed");
  await userEvent.click(
    within(screen.getByRole("navigation", { name: "Main navigation" })).getByRole("link", { name: "Home" }),
  );
  await waitFor(() => expect(said()).toMatch(NONE_COMING));
  expect(canceled()).toEqual(["?coming=true"]);
});

test("canceled there, one that arrives while Undo is offered is listed as downloaded again, focus on its trash can", async () => {
  const { client, arrive, said, canceled } = await canceledArrival();
  arrive();
  await act(() => client.invalidateQueries({ queryKey: ["downloads"] }));
  const remove = await screen.findByRole("button", { name: /^Remove Arrival from iPhone/ });
  expect(remove.closest("li")!.textContent).toContain("Downloaded · 720p");
  await waitFor(() => expect(said()).toMatch(ARRIVED));
  expect(document.activeElement).toBe(remove);
  await userEvent.click(
    within(screen.getByRole("navigation", { name: "Main navigation" })).getByRole("link", { name: "Home" }),
  );
  expect(canceled()).toEqual([]);
});

test("one that arrives while Undo is offered takes no focus that wasn't on Undo", async () => {
  const { client, arrive } = await canceledArrival();
  // As Safari has it, where pressing a button doesn't focus it.
  (document.activeElement as HTMLElement).blur();
  arrive();
  await act(() => client.invalidateQueries({ queryKey: ["downloads"] }));
  await screen.findByRole("button", { name: /^Remove Arrival from iPhone/ });
  expect(document.activeElement).toBe(document.body);
});

test("canceled there, one that fails while Undo is offered is cleared, not listed as failed", async () => {
  const { client, arrive, said, canceled } = await canceledArrival();
  arrive("failed");
  await act(() => client.invalidateQueries({ queryKey: ["downloads"] }));
  await screen.findByRole("button", { name: "Undo removing Arrival" });
  await userEvent.click(
    within(screen.getByRole("navigation", { name: "Main navigation" })).getByRole("link", { name: "Home" }),
  );
  await waitFor(() => expect(canceled()).toEqual([""]));
  expect(said()).not.toMatch(ARRIVED);
  expect(said()).not.toMatch(NONE_COMING);
});

test("one its device is to remove says when it goes, with nothing more to do", async () => {
  signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: { downloads: [download("x1", IPAD, "Arrival", "on_device", { removing: true })], others: [] },
    }),
  });
  start("/downloads");
  const row = (await screen.findByText("Arrival")).closest("li")!;
  expect(within(row).getByText("Removed · it goes when Bosh opens there")).toBeTruthy();
  expect(within(row).queryByRole("button")).toBeNull();
  // There until it goes, as what ends with the device counts it.
  expect(screen.getByRole("heading", { name: "iPad · Bosh app 1" })).toBeTruthy();
});

test("devices whose names and last openings match are numbered, the same each time and listed in order, the time said once", async () => {
  const at = Date.now() - 2 * DAY;
  signedIn(alexMe, {
    "GET /api/v1/devices": () => ({
      status: 200,
      body: {
        devices: [
          device("d9", "Android · Chrome", at, []),
          device(IPHONE, "Android · Chrome", at, [{ profile: ALEX, name: "Alex", count: 1, bytes: 1e9 }]),
        ],
        may_send: true,
        may_manage: true,
        chosen: [],
      },
    }),
  });
  start("/downloads");
  await screen.findByText("Arrival");
  const first = await screen.findByRole("heading", { name: "Android · Chrome (1st, opened 2 days ago) 1" });
  const second = screen.getByRole("heading", { name: "Android · Chrome (2nd, opened 2 days ago)" });
  // Listed in that order, though the server listed the 2nd first.
  expect(first.compareDocumentPosition(second) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(first.closest("section")?.textContent).toContain("As it was when Bosh last opened there.");
});

test("a numbered device keeps to its own places in the list, and this device isn't counted among those listed", async () => {
  const at = Date.now() - 2 * DAY;
  localStorage.setItem("bosh.device", "d0");
  const names = async (devices: object[]) => {
    signedIn(alexMe, {
      "GET /api/v1/devices": () => ({ status: 200, body: { devices, may_send: true, may_manage: true, chosen: [] } }),
    });
    start("/downloads");
    await screen.findByText("Arrival");
    const said = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    cleanup();
    return said.filter((name) => /Android|iPhone/.test(name ?? ""));
  };
  // The iPhone was opened after the older of the two.
  expect(
    await names([
      device("d9", "Android · Chrome", at + 2000, []),
      device(IPHONE, "iPhone · Bosh app", at + 1000, []),
      device("d5", "Android · Chrome", at, []),
    ]),
  ).toEqual([
    "Android · Chrome (1st, opened 2 days ago)",
    expect.stringMatching(/^iPhone · Bosh app/),
    "Android · Chrome (2nd, opened 2 days ago)",
  ]);
});

test("this device is numbered with its twins where the profile may not download to it, as it's listed with them", async () => {
  const at = Date.now() - 2 * DAY;
  localStorage.setItem("bosh.device", "d0");
  const devices = [
    {
      ...device("d0", "Android · Chrome", at, [{ profile: "p1", name: "Alex", count: 1, bytes: 1 }]),
      may_download: false,
    },
    device("d5", "Android · Chrome", at, []),
  ];
  signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: { downloads: [download("n1", "d5", "Dune", "on_device")], others: [] },
    }),
    "GET /api/v1/devices": () => ({ status: 200, body: { devices, may_send: true, may_manage: true, chosen: [IPAD] } }),
  });
  start("/downloads");
  await screen.findByRole("heading", { level: 2, name: /^Android · Chrome \(1st/ });
  expect(screen.getByRole("heading", { level: 2, name: /^Android · Chrome \(2nd/ })).toBeTruthy();
});

test("in Safari on an iPhone, a profile that downloads only on chosen devices gets one list, saying where it downloads", async () => {
  Object.defineProperty(navigator, "userAgent", { configurable: true, get: () => IPHONE_SAFARI });
  try {
    signedIn(rileyMe, {
      "GET /api/v1/devices": () => ({
        status: 200,
        body: {
          devices: [
            device(IPHONE, "iPhone · Bosh app", Date.now() - DAY, [], { may_download: false }),
            device(IPAD, "iPad · Bosh app", Date.now() - DAY, [
              { profile: RILEY, name: "Riley", count: 1, bytes: 1e9 },
            ]),
          ],
          any_device: false,
          may_send: false,
          may_manage: false,
          chosen: [],
        },
      }),
    });
    start("/downloads");
    expect(await screen.findByText("Paddington")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Keep downloads on this iPhone" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Other devices" })).toBeNull();
  } finally {
    Reflect.deleteProperty(navigator, "userAgent");
  }
});

test("on Downloads, each name written right to left has its own direction, and what's beside it stays there", async () => {
  signedIn(alexMe, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: {
        downloads: [download("x1", IPAD, HEBREW, "ready", { ready: Date.now() - 3_600_000 })],
        others: [
          {
            profile: RILEY,
            profile_name: ARABIC,
            download: download("x2", IPAD, HEBREW, "ready"),
          },
        ],
      },
    }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: {
        devices: [device(IPAD, ARABIC, Date.now() - DAY, [{ profile: RILEY, name: HEBREW, count: 2, bytes: 2e9 }])],
        may_send: true,
        may_manage: true,
        chosen: [],
      },
    }),
  });
  start("/downloads");
  await userEvent.click(await screen.findByLabelText("Everyone"));
  await screen.findByRole("heading", { name: new RegExp(ARABIC) });
  const main = screen.getByRole("main");
  await waitFor(() => expect(main.textContent).toContain(`${ARABIC} · `));
  for (const row of main.querySelectorAll("li")) expect(leftToRight(row)).toEqual([]);
});
