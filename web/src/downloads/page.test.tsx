import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetShellShown } from "../shell/Shell";
import { serve, start, type Handler } from "../testing";

const ALEX = "pa";
const RILEY = "pr";
const IPHONE = "d1";
const OLD_IPHONE = "d2";
const IPAD = "d3";
const DAY = 86_400_000;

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
  may_download: true,
  remove_watched: false,
  downloads,
  ...more,
});

function signedIn(who: typeof alexMe, more: Record<string, Handler> = {}) {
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
  const ua =
    "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Version/18.1 Mobile Safari/604.1";
  Object.defineProperty(navigator, "userAgent", { configurable: true, get: () => ua });
  try {
    signedIn(alexMe);
    start("/downloads");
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

test("in Safari on an iPhone, a profile that downloads only on chosen devices gets one list, saying where it downloads", async () => {
  const ua =
    "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Version/18.1 Mobile Safari/604.1";
  Object.defineProperty(navigator, "userAgent", { configurable: true, get: () => ua });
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
