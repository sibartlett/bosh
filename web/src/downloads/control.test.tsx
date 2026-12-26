import { act, cleanup, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetTakenUp, goingHere, isDropped } from "../askedAs";
import { forgetShellShown } from "../shell/Shell";
import { nowWatching } from "../signin/session";
import { kid, me, serve, settled, start, type Handler, type Route, noFacts } from "../testing";
import { askAgain, forgetCollecting, readHere, type Here } from "./collector";
import { menuTitle } from "./Control";
import { seen, type Download, type AccountDevice } from "./data";
import { deviceId } from "../profile";
import * as thisDevice from "./device";
import { clearedOf, controlWords, downloadsOf, seasonShares, seasonWords } from "./states";
import { endsAs } from "./words";
import { forgetStored, keptDownload, stored, storeKept } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

// The player isn't tested here.
vi.mock("hls.js", () => ({ default: class {} }));

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));

const MAC = "d-mac";
const OLD_MAC = "d-mac-old";
const IPAD = "d-ipad";
const IPHONE = "d-iphone";
const DAY = 86_400_000;

const nothingHere: Here = {
  kept: [],
  all: [],
  byProfile: new Map(),
  room: new Map(),
  collecting: null,
  free: null,
  used: 0,
  persisted: null,
  read: true,
  profile: "p",
};

const download = (id: string, device: string, state: Download["state"], more: Partial<Download> = {}): Download => ({
  id,
  work: "w1",
  title: "Tenet",
  copy: "c1",
  device,
  size: "720p",
  state,
  progress: null,
  bytes: 3e9,
  error: null,
  removing: false,
  asked: 1,
  ready: null,
  collected: null,
  ...more,
});

const device = (id: string, name: string, more: Partial<AccountDevice> = {}): AccountDevice => ({
  id,
  name,
  own_name: name,
  kind: "browser",
  seen: Date.now() - DAY,
  keeps_downloads: true,
  may_download: true,
  remove_watched: false,
  downloads: [],
  ...more,
});

// Two Macs of one name, last opened at the same time: the Downloads page numbers them.
const twins = [
  device(MAC, "Mac · Bosh app", { seen: Date.now() - 60_000 }),
  device(OLD_MAC, "Mac · Bosh app", { seen: Date.now() - 60_000 }),
  device(IPAD, "iPad · Bosh app"),
  device(IPHONE, "iPhone · Bosh app"),
];

beforeEach(() => {
  localStorage.clear();
  forgetTakenUp();
});

describe("the control's words", () => {
  it("name another device by its short name alone, its twins told apart only in the menu", () => {
    const said = controlWords([seen(download("x1", MAC, "on_device"), nothingHere)], twins, null);
    expect(said?.words.label).toBe("On Mac");
  });

  it("put this device first: its own download, though another device has one", () => {
    const of = downloadsOf(
      "w1",
      [download("x1", MAC, "on_device"), download("x2", deviceId(), "converting", { progress: 0.4 })],
      nothingHere,
      true,
    );
    expect(of.map((s) => s.download.id)).toEqual(["x2", "x1"]);
    const said = controlWords(of, twins, null);
    expect(said?.words.label).toBe("Converting");
    expect(said?.words.pct).toBe(40);
  });

  it("count the devices it's on, or for while some are still coming", () => {
    const on = [download("x1", MAC, "on_device"), download("x2", IPAD, "on_device")].map((d) => seen(d, nothingHere));
    expect(controlWords(on, twins, null)?.words.label).toBe("On 2 devices");
    const coming = [download("x1", MAC, "on_device"), download("x2", IPAD, "queued")].map((d) => seen(d, nothingHere));
    expect(controlWords(coming, twins, null)?.words.label).toBe("For 2 devices");
  });

  it("say another device's download over this device's failed one", () => {
    const of = downloadsOf(
      "w1",
      [download("x1", deviceId(), "failed"), download("x2", IPAD, "on_device")],
      nothingHere,
      true,
    );
    expect(controlWords(of, twins, null)?.words.label).toBe("On iPad");
    expect(controlWords(of.slice(0, 1), twins, null)?.words).toMatchObject({
      label: "Download failed",
      short: "Failed",
    });
  });
});

describe("the words where the narrowest phones cut the usual ones", () => {
  it.each([
    ["collecting", IPAD, "Downloading on iPad", "Coming"],
    ["on_device", null, "Downloaded", "On device"],
  ] as const)("a download %s has fewer there, which its name says whole", (state, on, label, narrow) => {
    const of = downloadsOf("w1", [download("x1", on ?? deviceId(), state)], nothingHere, true);
    const words = controlWords(of, twins, null)?.words;
    expect(words).toMatchObject({ label, narrow });
    expect(words?.short).toBeUndefined();
  });

  it("one short of room has fewer there too", () => {
    const here = { ...nothingHere, room: new Map([["x1", 1e9]]) };
    const of = downloadsOf("w1", [download("x1", deviceId(), "ready")], here, true);
    expect(controlWords(of, twins, null)?.words).toMatchObject({ label: "Needs room", narrow: "No room" });
  });
});

describe("a copy its device is to remove", () => {
  const going = (id: string, on: string, more = {}) => download(id, on, "on_device", { removing: true, ...more });
  const said = (...list: Download[]) => controlWords(downloadsOf("w1", list, nothingHere, true), twins, null);

  it("is removed from there, unless the title is on another device, coming to one, or failed", () => {
    expect(said(going("x1", IPAD))?.words.label).toBe("Removed from iPad");
    expect(said(going("x1", IPAD), going("x2", MAC))?.words.label).toBe("Removed from 2 devices");
    expect(said(going("x1", IPAD), download("x2", MAC, "on_device"))?.words.label).toBe("On Mac");
    expect(said(going("x1", IPAD), download("x2", MAC, "failed"))?.words.label).toBe("Download failed");
    // Asked for there again.
    expect(said(going("x1", IPAD), download("x2", IPAD, "queued"))?.words.label).toBe("Queued for iPad");
    expect(said(going("x1", IPAD), download("x2", IPAD, "failed"))?.words.label).toBe("Download failed");
  });

  it("is there no more on this device, which removes it as it hears, unless it can't keep downloads now", () => {
    const keepsNone = vi.spyOn(thisDevice, "keepsNone").mockReturnValue(false);
    onTestFinished(() => keepsNone.mockRestore());
    expect(said(going("x1", deviceId()))).toBeNull();
    keepsNone.mockReturnValue(true);
    expect(said(going("x1", deviceId()), going("x2", IPAD))?.words.label).toBe("Removed from 2 devices");
    keepsNone.mockReturnValue(false);
    // Until it has, it's still there.
    const here = { ...nothingHere, all: [{ id: "x1", state: "on_device", bytes: 1 } as never] };
    const of = downloadsOf("w1", [going("x1", deviceId())], here, true);
    expect(of.map((s) => s.shown)).toEqual(["on_device"]);
  });

  it("is said to go as it will be listed: at once from this device, unless it can't keep downloads now", () => {
    const keepsNone = vi.spyOn(thisDevice, "keepsNone").mockReturnValue(false);
    onTestFinished(() => keepsNone.mockRestore());
    const mine = (state: Download["state"], more = {}) =>
      endsAs(seen(download("x1", deviceId(), state, more), nothingHere));
    const each = () => [
      mine("on_device"),
      mine("failed", { removing: true }),
      mine("failed"),
      mine("queued"),
      endsAs(seen(download("x2", IPAD, "on_device"), nothingHere)),
      endsAs(seen(download("x2", IPAD, "failed", { removing: true }), nothingHere)),
    ];
    expect(each()).toEqual(["removed", "cleared", "cleared", "canceled", "goes", "goes"]);
    keepsNone.mockReturnValue(true);
    expect(each()).toEqual(["goes", "goes", "cleared", "canceled", "goes", "goes"]);
  });

  it("isn't counted in a season", () => {
    const ep = (id: string) => ({ id, available: true, state: "available" }) as never;
    const season = (...list: Download[]) => seasonShares([ep("e1"), ep("e2")], list, nothingHere, false);
    const words = (...list: Download[]) => seasonWords(season(...list), 2, 5, twins).text;
    const both = [going("x1", IPAD, { work: "e1" }), going("x2", IPAD, { work: "e2" })];
    expect(words(...both)).toBe("Removed from iPad");
    // Its name alone, as a title's: the menu tells two of one name apart.
    const old = [going("x1", OLD_MAC, { work: "e1" })];
    expect(words(...old)).toBe(controlWords(downloadsOf("e1", old, nothingHere, false), twins, null)!.words.label);
    expect(words(both[0]!, download("x3", IPAD, "on_device", { work: "e2" }))).toBe("1 of 2 on iPad");
    expect(words(...both, download("x3", MAC, "failed", { work: "e2" }))).toBe("Download failed");
    expect(words(...both, download("x3", MAC, "queued", { work: "e2" }))).toBe("0 of 2 on Mac");
  });
});

describe("a work's downloads in its menu", () => {
  it("are one per device: the one under way or done over a failed one", () => {
    const of = downloadsOf(
      "w1",
      [download("x1", IPAD, "failed"), download("x2", IPAD, "queued"), download("x3", MAC, "failed")],
      nothingHere,
      false,
    );
    expect(of.map((s) => s.download.id)).toEqual(["x2", "x3"]);
  });

  it("show the copy that's there over a newer one asked for, as this device sees it", () => {
    // Collected here before the server heard: there, though the server still says collecting.
    const here = { ...nothingHere, all: [{ id: "x2", state: "on_device", bytes: 1 } as never] };
    const of = downloadsOf(
      "w1",
      [download("x1", deviceId(), "queued"), download("x2", deviceId(), "collecting")],
      here,
      true,
    );
    expect(of.map((s) => [s.download.id, s.shown])).toEqual([["x2", "on_device"]]);
  });
});

describe("a menu's title", () => {
  const at = (device: string, done: boolean, mine = false) => ({ device, mine, done });
  test("counts the devices, as the control does: on them all, for them while some are coming", () => {
    expect(menuTitle("Tenet", [at(MAC, true, true), at(IPAD, true), at(IPHONE, true)], twins)).toBe(
      "Tenet · on 3 devices",
    );
    expect(menuTitle("Tenet", [at(MAC, true), at(IPAD, false)], twins)).toBe("Tenet · for 2 devices");
  });
  test("names one device by its short name, this device as such, and is the title alone with none", () => {
    expect(menuTitle("Tenet", [at(IPAD, true)], twins)).toBe("Tenet · on iPad");
    expect(menuTitle("Tenet", [at(IPAD, false)], twins)).toBe("Tenet · for iPad");
    expect(menuTitle("Tenet", [at(MAC, true, true)], twins)).toBe("Tenet · on this device");
    expect(menuTitle("Tenet", [], twins)).toBe("Tenet");
  });
});

describe("a season's words", () => {
  const ep = (id: string) => ({ id, available: true, state: "available" }) as never;
  it("take this device's share wherever it's listed", () => {
    const shares = seasonShares(
      [ep("e1"), ep("e2")],
      [download("x1", IPAD, "on_device", { work: "e1" }), download("x2", deviceId(), "queued", { work: "e1" })],
      nothingHere,
      false,
    );
    expect(shares[1]!.mine).toBe(true);
    expect(seasonWords(shares, 2, 5, twins).text).toBe("0 of 2 downloaded");
  });

  it("say On 2 devices only once each device has all of it", () => {
    const of = (e2: Download["state"]) =>
      seasonShares(
        [ep("e1"), ep("e2")],
        [
          download("x1", IPAD, "on_device", { work: "e1" }),
          download("x2", IPAD, "on_device", { work: "e2" }),
          download("x3", MAC, "on_device", { work: "e1" }),
          ...(e2 === "on_device" ? [download("x4", MAC, "on_device", { work: "e2" })] : []),
        ],
        nothingHere,
        false,
      );
    expect(seasonWords(of("on_device"), 2, 5, twins).text).toBe("On 2 devices");
    expect(seasonWords(of("queued"), 2, 5, twins).text).toBe("For 2 devices");
  });
});

describe("a season's shares", () => {
  const ep = (id: string) => ({ id, available: true, state: "available" }) as never;
  it("are one per device, this device's first, failed ones left out", () => {
    const shares = seasonShares(
      [ep("e1"), ep("e2")],
      [
        download("x1", IPAD, "on_device", { work: "e1" }),
        download("x2", deviceId(), "queued", { work: "e1" }),
        download("x3", IPAD, "failed", { work: "e2" }),
        download("x4", IPAD, "converting", { work: "e2" }),
      ],
      nothingHere,
      true,
    );
    expect(shares.map((s) => [s.device === deviceId() ? "here" : s.device, s.done, s.coming])).toEqual([
      ["here", 0, 1],
      [IPAD, 1, 1],
    ]);
    // The failed one is replaced by the converting one: none left to go with Download the other N.
    expect(shares[1]!.failed).toEqual([]);
  });

  it("asks again in place of what the browser cleared here, never another device's or one still coming", () => {
    const list = [
      download("cleared", deviceId(), "on_device", { work: "e1" }),
      download("failed", IPAD, "failed", { work: "e1" }),
      download("theirs", IPAD, "on_device", { work: "e2" }),
      download("coming", deviceId(), "queued", { work: "e2" }),
      download("elsewhere", deviceId(), "failed", { work: "e9" }),
    ];
    const ids = (here: Here) => clearedOf(list, ["e1", "e2"], here).map((d) => d.id);
    expect(ids({ ...nothingHere, read: true })).toEqual(["cleared"]);
    // Not read yet, nothing is known to be cleared.
    expect(ids({ ...nothingHere, read: false })).toEqual([]);
  });

  it("count as there on this device only what's kept here, as its size does", () => {
    const eps = [ep("e1"), ep("e2")];
    const list = ["e1", "e2"].map((work, i) => download(`x${i}`, deviceId(), "on_device", { work }));
    // The browser cleared the second: the server hears of it at the next check-in.
    const kept = [keptDownload({ id: "x0", work: "e1" }), keptDownload({ id: "x1", work: "e2", state: "removed" })];
    const done = (here: Here) => seasonShares(eps, list, here, true)[0]?.done;
    const some = { ...nothingHere, kept: kept.slice(0, 1), all: kept.slice(0, 1) };
    expect(done(some)).toBe(1);
    // It's among the rest to download, its old record replaced then, as a failed one's.
    const share = seasonShares(eps, list, some, true)[0]!;
    expect([share.downloads, share.cleared].map((of) => of.map((d) => d.work))).toEqual([["e1"], ["e2"]]);
    // Until what's here is read, the server's word stands.
    expect(done({ ...nothingHere, read: false })).toBe(2);
  });
});

// ---- A film's page ----

const movies = { id: "l1", name: "Movies", kind: "movies" };
const tenet = {
  id: "w1",
  kind: "movie",
  title: "Tenet",
  year: 2020,
  genres: [],
  origin: "provider",
  available: true,
  watched: false,
  library: movies,
  duration_ms: 9_000_000,
  ids: [],
  credits: [],
  copies: [
    {
      id: "c1",
      available: true,
      width: 1920,
      height: 1080,
      audio_tracks: [{ id: 1, codec: "aac", language: "en", channels: 2, title: null, default: true, label_marks: [] }],
      subtitle_tracks: [],
      subtitles: null,
      download_subtitles: [] as { language: string; burned: boolean }[],
      download_usual: [] as {
        audio?: string | null;
        subtitles: { language?: string | null; forced: boolean; burned: boolean };
      }[],
      files: [],
    },
  ],
  downloads: [
    { size: "1080p", copy: "c1", kbps: 8_192 },
    { size: "720p", copy: "c1", kbps: 4_192 },
    { size: "540p", copy: "c1", kbps: 2_192 },
    { size: "360p", copy: "c1", kbps: 892 },
  ],
  downloads_for: [],
  ...noFacts,
};

function signedIn(downloads: Download[], more: Record<string, Route> = {}, devices = twins) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { ...me.profile, downloads: true } } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: tenet }),
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads, others: [] } }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: { devices, may_send: true, may_manage: false, chosen: [] },
    }),
    ...more,
  });
}

describe("a film's Download menu", () => {
  beforeEach(() => vi.stubGlobal("isSecureContext", true));
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
  });

  test("on the narrowest phones the control's name starts with the fewer words read on it", async () => {
    const width = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.className === "dl-narrow" ? 50 : 0;
    });
    onTestFinished(() => width.mockRestore());
    signedIn([download("x1", IPAD, "collecting")]);
    start("/works/w1");
    expect(await screen.findByRole("button", { name: "Coming, Downloading on iPad, 0%: Tenet" })).toBeTruthy();
  });

  test("a row per device: its name, its state under it, its actions as icon buttons named in full, then Download to another device", async () => {
    signedIn([download("x1", MAC, "on_device"), download("x2", IPAD, "converting", { progress: 0.5 })]);
    const user = userEvent.setup();
    start("/works/w1");
    // Two devices: the control counts them, one still coming.
    const control = await screen.findByRole("button", { name: "For 2 devices: Tenet" });
    await user.click(control);
    const menu = await screen.findByRole("dialog", { name: "For 2 devices: Tenet" });
    // The title says it too, as the control does; focus starts there, not on a row's trash can.
    const title = within(menu).getByRole("heading", { name: "Tenet · for 2 devices" });
    await vi.waitFor(() => expect(document.activeElement).toBe(title));
    // Each row headed by its device's name alone; a twin's note is a line of its own, naming its group.
    expect(within(menu).getByRole("heading", { name: "Mac · Bosh app" })).toBeTruthy();
    const mac = within(menu).getByRole("group", { name: "Mac · Bosh app 1st, opened 1 minute ago" });
    expect(within(mac).getByText(/^Downloaded · 720p · [0-9.]+ GB$/)).toBeTruthy();
    expect(within(mac).getByText("1st, opened 1 minute ago")).toBeTruthy();
    // Renaming is for one who manages.
    expect(within(mac).queryByRole("button", { name: /^Rename/ })).toBeNull();
    // The trash can removes the copy that's there; × cancels the one coming.
    expect(
      within(mac).getByRole("button", { name: "Remove Tenet from Mac · Bosh app (1st, opened 1 minute ago)" }),
    ).toBeTruthy();
    const ipad = within(menu).getByRole("group", { name: "iPad · Bosh app" });
    expect(within(ipad).getByText("Converting 50% · 720p")).toBeTruthy();
    expect(within(ipad).getByRole("button", { name: "Cancel Tenet for iPad · Bosh app" })).toBeTruthy();
    // No Play: the page's own Play plays it as well.
    expect(within(menu).queryByRole("link", { name: /Play/ })).toBeNull();
    await user.click(within(menu).getByRole("button", { name: "Download to another device" }));
    // For: the other Mac and the iPhone, not the two it's on or coming to.
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    const options = within(choose)
      .getAllByRole("option")
      .map((o) => o.textContent);
    expect(options).toContain("iPhone · Bosh app");
    expect(options).toContain("Mac · Bosh app (2nd, opened 1 minute ago)");
    expect(options).not.toContain("iPad · Bosh app");
    expect(options).not.toContain("Mac · Bosh app (1st, opened 1 minute ago)");
  });

  test("a failed one keeps Try again and clears with ×; with no twin there's no note", async () => {
    const devices = [twins[0]!, twins[2]!];
    signedIn([download("x1", IPAD, "failed", { error: "conversion_failed" })], {}, devices);
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: /^Download failed: Tenet/ }));
    const menu = await screen.findByRole("dialog");
    // Every one failed: the title alone.
    expect(within(menu).getByRole("heading", { name: "Tenet" })).toBeTruthy();
    const ipad = within(menu).getByRole("group", { name: "iPad · Bosh app" });
    expect(within(ipad).getByRole("button", { name: "Try again: Tenet for iPad · Bosh app" }).textContent).toBe(
      "Try again",
    );
    expect(within(ipad).getByRole("button", { name: "Clear Tenet for iPad · Bosh app" })).toBeTruthy();
    expect(within(ipad).queryByText(/opened/)).toBeNull();
  });

  test("two devices of one name: the one who manages renames one from its row, the menu closing for the dialog", async () => {
    signedIn([download("x1", MAC, "on_device"), download("x2", OLD_MAC, "on_device")], {
      "GET /api/v1/devices": () => ({
        status: 200,
        body: { devices: twins, may_send: true, may_manage: true, chosen: [] },
      }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On 2 devices: Tenet" }));
    const menu = await screen.findByRole("dialog", { name: "On 2 devices: Tenet" });
    expect(within(menu).getByRole("heading", { name: "Tenet · on 2 devices" })).toBeTruthy();
    await user.click(within(menu).getByRole("button", { name: "Rename Mac · Bosh app (2nd, opened 1 minute ago)" }));
    expect(
      await screen.findByRole("dialog", { name: "Rename Mac · Bosh app (2nd, opened 1 minute ago)" }),
    ).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "On 2 devices: Tenet" })).toBeNull();
    // Done with it, focus is back on the Download control.
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "On 2 devices: Tenet" })),
    );
  });

  test("saved from the menu's Rename, the name is sent and focus is back on the Download control", async () => {
    const sent = signedIn([download("x1", MAC, "on_device"), download("x2", OLD_MAC, "on_device")], {
      "GET /api/v1/devices": () => ({
        status: 200,
        body: { devices: twins, may_send: true, may_manage: true, chosen: [] },
      }),
      "PATCH /api/v1/devices/d-mac-old": () => ({
        status: 200,
        body: { ...twins[1]!, name: "Old Mac" },
      }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On 2 devices: Tenet" }));
    const menu = await screen.findByRole("dialog", { name: "On 2 devices: Tenet" });
    await user.click(within(menu).getByRole("button", { name: /^Rename Mac · Bosh app \(2nd/ }));
    const dialog = await screen.findByRole("dialog", { name: /^Rename Mac/ });
    expect(within(dialog).getByRole("button", { name: "Save" }).getAttribute("aria-disabled")).toBe("true");
    await user.clear(within(dialog).getByLabelText("Name"));
    await user.type(within(dialog).getByLabelText("Name"), "Old Mac");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "PATCH /api/v1/devices/d-mac-old")?.body).toEqual({ name: "Old Mac" }),
    );
    await vi.waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "On 2 devices: Tenet" })),
    );
  });

  test("on one other device it says that device's short name, and with every device taken there's no Download to another device", async () => {
    const devices = [twins[0]!, twins[2]!];
    signedIn([download("x1", MAC, "on_device"), download("x2", IPAD, "on_device")], {}, devices);
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On 2 devices: Tenet" }));
    const menu = await screen.findByRole("dialog", { name: "On 2 devices: Tenet" });
    expect(within(menu).queryByRole("button", { name: "Download to another device" })).toBeNull();
    cleanup();
    signedIn([download("x1", MAC, "on_device")], {}, twins);
    start("/works/w1");
    expect(await screen.findByRole("button", { name: "On Mac: Tenet" })).toBeTruthy();
  });

  test("sends the chosen device's download from the chooser opened from the menu", async () => {
    const sent = signedIn([download("x1", MAC, "on_device")], {
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({ device: IPHONE }),
    );
    // Audio and subtitles not picked are left to the server, which follows the profile work by work.
    const body = sent.find((s) => s.route === "POST /api/v1/conversions")?.body as Record<string, unknown>;
    expect(body.audio).toBeNull();
    expect("subtitles" in body).toBe(false);
  });

  test("while it converts, its row says about how long is left, once the server knows: not the control, nor a live region", async () => {
    const converting = (id: string, on: string, left: number | null) =>
      download(id, on, "converting", { progress: 0.42, left_ms: left });
    signedIn([
      converting("x1", IPAD, 12 * 60_000),
      converting("x2", IPHONE, 20_000),
      converting("x3", MAC, 2.4 * 3_600_000),
      converting("x4", OLD_MAC, null),
    ]);
    start("/works/w1");
    await userEvent.click(await screen.findByRole("button", { name: "For 4 devices: Tenet" }));
    const lines = [
      "Converting 42% · about 12 min · 720p",
      "Converting 42% · under a minute · 720p",
      "Converting 42% · about 2 hr · 720p",
      "Converting 42% · 720p",
    ];
    for (const line of lines)
      expect((await screen.findByText(line)).closest("[role=status], [role=alert], [aria-live]")).toBeNull();
    // Each bar's name stays as it is while the time changes.
    expect(screen.getAllByRole("progressbar", { name: "Converted so far" })).toHaveLength(4);
  });

  test("this device's own says about how long is left, its control only how much is done", async () => {
    signedIn([download("x1", deviceId(), "converting", { progress: 0.42, left_ms: 12 * 60_000 })]);
    start("/works/w1");
    await userEvent.click(await screen.findByRole("button", { name: "Converting, 42%: Tenet" }));
    expect(await screen.findByText("Converting on the server · 42% · about 12 min")).toBeTruthy();
  });

  test("a failed one's row has the alert icon, and says what its device found", async () => {
    signedIn([
      download("x1", IPAD, "failed", { error: "device", collected: null }),
      download("x2", IPHONE, "failed", { error: "device", collected: 5 }),
    ]);
    start("/works/w1");
    await userEvent.click(await screen.findByRole("button", { name: "Download failed: Tenet" }));
    const damaged = await screen.findByText("The file arrived damaged.");
    expect(damaged.querySelector("svg")).toBeTruthy();
    expect(screen.getByText("The device no longer has the file.").querySelector("svg")).toBeTruthy();
  });

  /** On Mac, the chooser opened from the list. */
  async function choosing() {
    const sent = signedIn([download("x1", MAC, "on_device")]);
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await vi.waitFor(() => expect(document.activeElement).toBe(within(choose).getByRole("radio", { checked: true })));
    return { user, choose, sent };
  }
  const another = () => screen.getByRole("button", { name: "Download to another device" });

  test("Back in the chooser returns to the devices, focus where it left them, keeping what was picked", async () => {
    const { user, choose } = await choosing();
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    await user.click(within(choose).getByRole("radio", { name: /^360p/ }));
    await user.click(within(choose).getByRole("button", { name: "Back" }));
    expect(screen.getByRole("heading", { name: "Tenet · on Mac" })).toBeTruthy();
    await vi.waitFor(() => expect(document.activeElement).toBe(another()));
    await user.click(another());
    const again = await screen.findByRole("group", { name: "Download Tenet" });
    expect(within(again).getByLabelText<HTMLSelectElement>("For").value).toBe(IPHONE);
    const size = within(again).getByRole<HTMLInputElement>("radio", { name: /^360p/ });
    expect(size.checked).toBe(true);
    await vi.waitFor(() => expect(document.activeElement).toBe(size));
  });

  test("Escape in the chooser steps back to the devices, then closes the menu, forgetting what was picked", async () => {
    const { user, choose } = await choosing();
    await user.click(within(choose).getByRole("radio", { name: /^360p/ }));
    await user.keyboard("{Escape}");
    await vi.waitFor(() => expect(document.activeElement).toBe(another()));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    const control = screen.getByRole("button", { name: "On Mac: Tenet" });
    expect(document.activeElement).toBe(control);
    await user.click(control);
    await user.click(another());
    expect((await screen.findByRole<HTMLInputElement>("radio", { name: /^360p/ })).checked).toBe(false);
  });

  test("Escape steps back wherever focus is, and one press opens the chooser on its title until the sizes are known", async () => {
    let answer = (): void => undefined;
    const known = new Promise<void>((done) => (answer = done));
    signedIn([download("x1", IPAD, "on_device", { work: "e1" })], {
      ...seasonRoutes,
      "GET /api/v1/works/e1": async () => {
        await known;
        return { status: 200, body: { ...tenet, id: "e1", kind: "episode", title: "Episode 1" } };
      },
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: /^1 of 2 on iPad/ }));
    await user.click(another());
    // A second press would act on Back.
    const title = await screen.findByRole("heading", { name: "Download season 1" });
    expect(document.activeElement).toBe(title);
    answer();
    await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("radio", { checked: true })));
    (document.activeElement as HTMLElement).blur();
    await user.keyboard("{Escape}");
    await vi.waitFor(() => expect(document.activeElement).toBe(another()));
  });

  test("clearing one that's gone already is cleared", async () => {
    let there = [download("x1", IPAD, "failed", { error: "conversion" })];
    signedIn([], {
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "DELETE /api/v1/conversions/x1": () => {
        there = [];
        return { status: 404, body: { code: "not_found", message: "There's nothing here." } };
      },
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Download failed: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Clear Tenet for iPad · Bosh app" }));
    expect(await screen.findByRole("button", { name: "Download Tenet" })).toBeTruthy();
    expect(screen.queryByText("There's nothing here.")).toBeNull();
  });

  test("clearing one whose device is still to remove it says when it goes", async () => {
    let there = [download("x1", IPAD, "failed", { error: "not_allowed", removing: true })];
    signedIn([], {
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "DELETE /api/v1/conversions/x1": () => {
        there = [download("x1", IPAD, "on_device", { removing: true })];
        return { status: 204 };
      },
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Download failed: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Clear Tenet for iPad · Bosh app" }));
    const control = await screen.findByRole("button", { name: "Removed from iPad: Tenet" });
    await vi.waitFor(() =>
      expect(document.getElementById("announce")!.textContent).toBe(
        "Tenet goes from iPad the next time Bosh opens there.",
      ),
    );
    expect(document.activeElement).toBe(control);
  });

  test("Cancel in the chooser closes the whole menu, focus back on the control", async () => {
    const { user, choose } = await choosing();
    await user.click(within(choose).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "On Mac: Tenet" }));
  });

  test("Escape held a little too long is one step back", async () => {
    await choosing();
    fireEvent.keyDown(document.body, { key: "Escape" });
    fireEvent.keyDown(document.body, { key: "Escape", repeat: true });
    await vi.waitFor(() => expect(document.activeElement).toBe(another()));
  });

  test("Escape while a choice is being sent waits, so a refusal is said", async () => {
    let answer = (): void => undefined;
    const asked = new Promise<void>((done) => (answer = done));
    signedIn([download("x1", MAC, "on_device")], {
      "POST /api/v1/conversions": async () => {
        await asked;
        return { status: 409, body: { code: "full", message: "There's no room." } };
      },
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    const go = within(choose).getByRole<HTMLButtonElement>("button", { name: "Download" });
    await vi.waitFor(() => expect(go.disabled).toBe(false));
    await user.click(go);
    await user.keyboard("{Escape}");
    answer();
    expect(await screen.findByText("There's no room.")).toBeTruthy();
  });

  test("sent, with none here to clear, a switch that went ahead without its answer says nothing", async () => {
    let answer = (): void => undefined;
    const asked = new Promise<void>((done) => (answer = done));
    const reached = vi.fn();
    signedIn([], {
      "POST /api/v1/conversions": async () => {
        reached();
        await asked;
        return { status: 200, body: { downloads: [] } };
      },
    });
    const user = userEvent.setup();
    const { client } = start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Download Tenet" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    const go = within(choose).getByRole<HTMLButtonElement>("button", { name: "Download" });
    await vi.waitFor(() => expect(go.disabled).toBe(false));
    await user.click(go);
    await vi.waitFor(() => expect(reached).toHaveBeenCalled());
    act(() => nowWatching(client, kid as Parameters<typeof nowWatching>[1]));
    answer();
    await settled(client);
    expect(isDropped()).toBe(false);
  });

  test("opened with nothing asked for yet, the chooser has no Back, and Escape closes it", async () => {
    signedIn([]);
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Download Tenet" }));
    await screen.findByRole("radio", { name: /^360p/ });
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  test.each([
    ["film", "/works/w1", "Download Tenet", "Tenet · on Mac", {}],
    ["season", "/works/s1/season-1", "Download season 1", "Season 1 · for Mac", "season"],
  ])("a %s's pressed before the downloads are known waits for them, then lists its devices", async (...of) => {
    const [, page, named, title, routes] = of;
    let answer = (): void => undefined;
    const known = new Promise<void>((done) => (answer = done));
    const downloads = [download("x1", MAC, "on_device", routes === "season" ? { work: "e1" } : {})];
    signedIn([], {
      ...(routes === "season" ? seasonRoutes : {}),
      "GET /api/v1/conversions": async () => {
        await known;
        return { status: 200, body: { downloads, others: [] } };
      },
    });
    const user = userEvent.setup();
    start(page);
    await user.click(await screen.findByRole("button", { name: named }));
    const menu = screen.getByRole("dialog", { name: named });
    // Nothing to choose until it's known where it is; focus is in the menu meanwhile.
    expect(within(menu).queryByRole("radio")).toBeNull();
    expect(menu.contains(document.activeElement)).toBe(true);
    answer();
    const heading = await screen.findByRole("heading", { name: title });
    await vi.waitFor(() => expect(document.activeElement).toBe(heading));
    // The chooser then has its way back.
    await user.click(another());
    expect(await screen.findByRole("button", { name: "Back" })).toBeTruthy();
  });

  test.each([
    ["none are", { status: 200, body: { downloads: [], others: [] } }],
    ["the server couldn't say", { status: 500, body: { code: "internal", message: "Something went wrong." } }],
  ])("pressed before the downloads are known, the chooser comes once %s, focus on its size", async (_, said) => {
    let answer = (): void => undefined;
    const known = new Promise<void>((done) => (answer = done));
    signedIn([], {
      "GET /api/v1/conversions": async () => {
        await known;
        return said;
      },
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Download Tenet" }));
    answer();
    const size = await screen.findByRole("radio", { checked: true });
    await vi.waitFor(() => expect(document.activeElement).toBe(size));
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  });

  test("pressed before the devices are known, the chooser waits for them too", async () => {
    let answer = (): void => undefined;
    const known = new Promise<void>((done) => (answer = done));
    signedIn([], {
      "GET /api/v1/devices": async () => {
        await known;
        return {
          status: 200,
          body: { devices: twins, any_device: true, may_send: true, may_manage: true, chosen: [] },
        };
      },
    });
    start("/works/w1");
    await userEvent.click(await screen.findByRole("button", { name: "Download Tenet" }));
    const menu = screen.getByRole("dialog");
    expect(await within(menu).findByRole("heading", { name: "Download Tenet" })).toBeTruthy();
    expect(within(menu).queryByLabelText("For")).toBeNull();
    answer();
    expect(within(await within(menu).findByLabelText("For")).getAllByRole("option").length).toBeGreaterThan(1);
  });

  /** Try again pressed on the iPad's failed download, and what the server then says once `answer` is called. */
  async function askedAgain(said: { status: number; body: unknown }) {
    let there = [download("x1", IPAD, "failed", { error: "conversion" })];
    let answer = (): void => undefined;
    const asked = new Promise<void>((done) => (answer = done));
    const sent = signedIn([], {
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "POST /api/v1/conversions/x1/again": async () => {
        await asked;
        if (said.status < 300) there = [download("x2", IPAD, "queued")];
        return said;
      },
    });
    const user = userEvent.setup();
    start("/works/w1");
    const control = await screen.findByRole("button", { name: "Download failed: Tenet" });
    await user.click(control);
    await user.click(await screen.findByRole("button", { name: /^Try again/ }));
    return { user, sent, answer, control };
  }

  test("Try again answered in the chooser leaves it open, focus and choices where they were", async () => {
    const { user, answer } = await askedAgain({ status: 201, body: { downloads: [] } });
    await user.click(another());
    const size = await screen.findByRole<HTMLInputElement>("radio", { name: /^360p/ });
    await user.click(size);
    answer();
    await vi.waitFor(() => expect(document.body.textContent).toContain("Tenet asked for again."));
    // As the control has it, once the list is read again.
    await screen.findByRole("button", { name: "Queued for iPad: Tenet" });
    expect(screen.getByRole("group", { name: "Download Tenet" }).contains(size)).toBe(true);
    expect(size.checked).toBe(true);
    expect(document.activeElement).toBe(size);
  });

  test("Try again refused while in the chooser is said there", async () => {
    const { user, answer } = await askedAgain({ status: 409, body: { code: "full", message: "There's no room." } });
    await user.click(another());
    await screen.findByRole("radio", { name: /^360p/ });
    answer();
    await vi.waitFor(() => expect(document.body.textContent).toContain("There's no room."));
    expect(screen.getByRole("group", { name: "Download Tenet" })).toBeTruthy();
  });

  test("Try again answered in the menu closed and opened since leaves it open", async () => {
    const { user, answer, control } = await askedAgain({ status: 201, body: { downloads: [] } });
    await user.keyboard("{Escape}");
    await user.click(control);
    answer();
    expect(await screen.findByRole("heading", { name: "Tenet · for iPad" })).toBeTruthy();
    // Pressed and left alone, it closes the menu as it did.
    cleanup();
    const again = await askedAgain({ status: 201, body: { downloads: [] } });
    again.answer();
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Queued for iPad: Tenet" }));
  });

  test("a copy removed from another device says it goes when Bosh opens there, and can be asked for there again", async () => {
    const sent = signedIn([download("x1", IPAD, "on_device", { removing: true })], {
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Removed from iPad: Tenet" }));
    // On no device, as its title says; nothing more to remove.
    const menu = await screen.findByRole("dialog");
    expect(within(menu).getByRole("heading", { name: "Tenet" })).toBeTruthy();
    const ipad = screen.getByRole("group", { name: "iPad · Bosh app" });
    expect(within(ipad).getByText("Removed · it goes when Bosh opens there")).toBeTruthy();
    expect(within(ipad).queryByRole("button")).toBeNull();
    expect(screen.queryByRole("button", { name: "Download to another device" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Download" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    expect(within(choose).getByRole("button", { name: "Back" })).toBeTruthy();
    await user.selectOptions(within(choose).getByLabelText("For"), IPAD);
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({ device: IPAD }),
    );
  });

  test("removing another device's copy asks first, naming it and the device; Cancel leaves it", async () => {
    let there = [download("x1", IPAD, "on_device")];
    const answers = [
      { status: 500, body: { code: "internal", message: "Something went wrong." } },
      { status: 204, body: undefined },
    ];
    const sent = signedIn([], {
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "DELETE /api/v1/conversions/x1": () => {
        const answer = answers.shift()!;
        if (answer.status === 204) there = [];
        return answer;
      },
    });
    const deleted = () => sent.filter((s) => s.route.startsWith("DELETE")).length;
    const user = userEvent.setup();
    start("/works/w1");
    const open = async () => {
      await user.click(await screen.findByRole("button", { name: "On iPad: Tenet" }));
      await user.click(await screen.findByRole("button", { name: "Remove Tenet from iPad · Bosh app" }));
      return screen.findByRole("dialog", { name: "Remove Tenet from iPad · Bosh app?" });
    };
    let ask = await open();
    expect(ask.textContent).toContain("The file on iPad goes the next time Bosh opens there.");
    expect(document.activeElement).toBe(within(ask).getByRole("button", { name: "Cancel" }));
    await user.click(within(ask).getByRole("button", { name: "Cancel" }));
    expect(deleted()).toBe(0);
    await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "On iPad: Tenet" })));
    ask = await open();
    await user.click(within(ask).getByRole("button", { name: "Remove" }));
    // Refused: why, in the question, which stays.
    expect(await within(ask).findByText("Something went wrong.")).toBeTruthy();
    await user.click(within(ask).getByRole("button", { name: "Remove" }));
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(deleted()).toBe(2);
    await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Download Tenet" })));
    await vi.waitFor(() =>
      expect(document.body.textContent).toContain("Tenet goes from iPad the next time Bosh opens there."),
    );
  });

  test("this device's own copy still goes at once, and so does canceling another device's", async () => {
    storeKept(keptDownload({ id: "x1", work: "w1" }));
    let there = [download("x1", deviceId(), "on_device"), download("x2", IPAD, "queued")];
    const gone = (id: string) => () => {
      there = there.filter((d) => d.id !== id);
      return { status: 204 };
    };
    const sent = signedIn([], {
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "DELETE /api/v1/conversions/x1": gone("x1"),
      "DELETE /api/v1/conversions/x2": gone("x2"),
    });
    await readHere(me.profile.id, me.account.id);
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Downloaded: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Cancel Tenet for iPad · Bosh app" }));
    await vi.waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/conversions/x2")).toBe(true));
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await user.click(screen.getByRole("button", { name: "Downloaded: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Remove Tenet from this device" }));
    await vi.waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/conversions/x1")).toBe(true));
    expect(screen.queryByRole("dialog", { name: /^Remove/ })).toBeNull();
  });

  test.each([
    ["when it arrives as it's pressed, and says so", "on_device", "On iPad: Tenet", "Tenet had already reached iPad."],
    [
      "when it fails as it's pressed, not saying it arrived",
      "failed",
      /Tenet$/,
      "Tenet was no longer on its way to iPad.",
    ],
  ] as const)("another device's × leaves the title %s", async (_, state, shown, words) => {
    let there = download("x1", IPAD, "collecting");
    const sent = signedIn([], {
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [there], others: [] } }),
      "DELETE /api/v1/conversions/x1": (_, url) => {
        // It's so by now, after the press and before the server takes the cancel, which it answers as it would.
        there = { ...there, state };
        if (url.searchParams.get("coming") === "true")
          return { status: 409, body: { code: "conflict", message: "That can't change now." } };
        there = { ...there, removing: true };
        return { status: 204 };
      },
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: /^Downloading on iPad/ }));
    await user.click(await screen.findByRole("button", { name: "Cancel Tenet for iPad · Bosh app" }));
    expect(await screen.findByRole("button", { name: shown })).toBeTruthy();
    await vi.waitFor(() => expect(document.getElementById("announce")!.textContent).toBe(words));
    expect(sent.filter((s) => s.route.startsWith("DELETE"))).toHaveLength(1);
  });

  test("this device's × says a title whole here as it's pressed had arrived, the server not told yet", async () => {
    const sent = signedIn([download("x1", deviceId(), "queued")]);
    await readHere(me.profile.id, me.account.id);
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: /: Tenet$/ }));
    const cancel = await screen.findByRole("button", { name: /^Cancel Tenet/ });
    storeKept(keptDownload({ id: "x1", work: "w1" }));
    await user.click(cancel);
    await vi.waitFor(() =>
      expect(document.getElementById("announce")!.textContent).toBe("Tenet had already reached this device."),
    );
    expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
  });
});

/** The chooser of `work`, Tenet; `asked`, what Download then sends. */
async function choosingOf(work: object) {
  const sent = signedIn([download("x1", MAC, "on_device")], {
    "GET /api/v1/works/w1": () => ({ status: 200, body: work }),
    "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
  await user.click(await screen.findByRole("button", { name: "Download to another device" }));
  const choose = await screen.findByRole("group", { name: "Download Tenet" });
  await within(choose).findByRole("radio", { name: /^1080p/ });
  const asked = async () => {
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/conversions")).toBe(true));
    return sent.find((s) => s.route === "POST /api/v1/conversions")!.body as Record<string, unknown>;
  };
  return { user, choose, asked, subtitles: within(choose).getByLabelText<HTMLSelectElement>("Subtitles") };
}

describe("a film's Size list", () => {
  beforeEach(() => vi.stubGlobal("isSecureContext", true));
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
  });

  const copy = tenet.copies[0]!;
  const withOriginal = {
    ...tenet,
    copies: [
      {
        ...copy,
        original_kbps: 9_500,
        download_subtitles: [{ language: "fr", forced: false, burned: true }],
        subtitle_tracks: [
          {
            id: 3,
            codec: "hdmv_pgs_subtitle",
            language: "fr",
            title: null,
            forced: false,
            default: false,
            hearing_impaired: false,
            picture: true,
            external: false,
            label_marks: [],
          },
        ],
      },
    ],
    downloads: [{ size: "original", copy: "c1", kbps: 9_692 }, ...tenet.downloads],
  };

  test("offers the original where the copy's video can be copied, sized by its bitrate, not suggested where that's larger", async () => {
    const sent = signedIn([download("x1", MAC, "on_device")], {
      "GET /api/v1/works/w1": () => ({ status: 200, body: withOriginal }),
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    const original = await within(choose).findByRole("radio", { name: /^Original · 1080p/ });
    // Its picture's 9,500 kbit/s and its sound's 192, for 2½ hours.
    expect(original.closest("label")!.textContent).toMatch(/^Original · 1080p10\.9\sGB$/);
    expect(original.closest("label")!.textContent).not.toContain("Suggested");
    expect((original as HTMLInputElement).checked).toBe(false);
    // French subtitles are pictures, burned in: no original then.
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "fr");
    expect(within(choose).queryByRole("radio", { name: /^Original/ })).toBeNull();
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "");
    await user.click(within(choose).getByRole("radio", { name: /^Original/ }));
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({
        size: "original",
        // None picked, as said.
        subtitles: [],
      }),
    );
  });

  test("suggests the original where it's no larger than the size that would be, for each device", async () => {
    // Between 1080p's 8,192 and 720p's 4,192.
    const small = {
      ...withOriginal,
      downloads: [{ size: "original", copy: "c1", kbps: 8_192 }, ...tenet.downloads],
    };
    const sent = signedIn([download("x1", MAC, "on_device")], {
      "GET /api/v1/works/w1": () => ({ status: 200, body: small }),
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await within(choose).findByRole("radio", { name: /^Original/ });
    const checked = () => choose.querySelector<HTMLInputElement>("input:checked")!;
    const suggested = () => within(choose).getByText("Suggested").closest("label")!.textContent;
    const [to, subtitles] = [within(choose).getByLabelText("For"), within(choose).getByLabelText("Subtitles")];
    await user.selectOptions(to, IPAD);
    expect(checked().value).toBe("original");
    expect(suggested()).toMatch(/^Original/);
    // An iPhone's is 720p, which is smaller.
    await user.selectOptions(to, IPHONE);
    expect(checked().value).toBe("720p");
    expect(suggested()).toMatch(/^720p/);
    // French pictures are burned in: no original to suggest, until they're off.
    await user.selectOptions(to, IPAD);
    await user.selectOptions(subtitles, "fr");
    expect(checked().value).toBe("1080p");
    expect(suggested()).toMatch(/^1080p/);
    await user.selectOptions(subtitles, "");
    expect(checked().value).toBe("original");
    // A size picked stays, whatever's suggested.
    await user.click(within(choose).getByRole("radio", { name: /^540p/ }));
    expect(suggested()).toMatch(/^Original/);
    await user.selectOptions(to, IPHONE);
    expect(checked().value).toBe("540p");
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({ size: "540p" }),
    );
  });

  test.each([
    ["suggests the original for this device where it plays that picture smoothly", true, "original"],
    [
      "keeps the smaller size suggested for this device where it says it doesn't play that picture smoothly",
      false,
      "720p",
    ],
  ])("%s, whatever another's is", async (_, smooth, here) => {
    const keeps = vi.spyOn(thisDevice, "useKeeps").mockReturnValue({ keeps: true, why: null });
    onTestFinished(() => keeps.mockRestore());
    vi.stubGlobal("screen", { width: 1920, height: 1080 });
    const decodingInfo = ({ video }: MediaDecodingConfiguration) =>
      Promise.resolve({ supported: true, smooth: smooth || video!.height < 1080 });
    vi.stubGlobal("navigator", { ...navigator, userAgent: navigator.userAgent, mediaCapabilities: { decodingInfo } });
    // A 1080p picture smaller than 720p's 4,192.
    const small = { ...withOriginal, downloads: [{ size: "original", copy: "c1", kbps: 4_000 }, ...tenet.downloads] };
    signedIn([], { "GET /api/v1/works/w1": () => ({ status: 200, body: small }) });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Download Tenet" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    const checked = () => choose.querySelector<HTMLInputElement>("input:checked")?.value;
    const to = within(choose).getByLabelText<HTMLSelectElement>("For");
    expect(to.value).toBe(deviceId());
    await vi.waitFor(() => expect(checked()).toBe(here));
    await user.selectOptions(to, IPAD);
    expect(checked()).toBe("original");
  });

  test("doesn't suggest the original over a language picked that its copy hasn't", async () => {
    // The copy that makes the ladder has French as text; the smaller one, copied as it is, has none.
    const works = {
      ...tenet,
      copies: [
        { ...copy, id: "c4k", download_subtitles: [{ language: "fr", forced: false, burned: false }] },
        { ...copy, original_kbps: 4_800, download_subtitles: [] },
      ],
      downloads: [
        { size: "original", copy: "c1", kbps: 4_992 },
        { size: "1080p", copy: "c4k", kbps: 8_192 },
        { size: "720p", copy: "c4k", kbps: 4_192 },
      ],
    };
    signedIn([download("x1", MAC, "on_device")], { "GET /api/v1/works/w1": () => ({ status: 200, body: works }) });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await within(choose).findByRole("radio", { name: /^Original/ });
    const checked = () => choose.querySelector<HTMLInputElement>("input:checked")!.value;
    const subtitles = within(choose).getByLabelText<HTMLSelectElement>("Subtitles");
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    await user.selectOptions(subtitles, "fr");
    expect(checked()).toBe("720p");
    await user.selectOptions(within(choose).getByLabelText("For"), IPAD);
    expect([checked(), subtitles.value]).toEqual(["1080p", "fr"]);
    await user.selectOptions(subtitles, "");
    expect(checked()).toBe("original");
  });

  test.each([
    ["subtitles", { download_usual: [{ audio: null, subtitles: { language: "fr", forced: false, burned: false } }] }],
    ["audio", { audio_tracks: [{ ...copy.audio_tracks[0]!, language: "fr" }] }],
  ])("doesn't suggest the original where its copy hasn't the profile's usual %s", async (_, usual) => {
    const works = {
      ...tenet,
      copies: [
        { ...copy, id: "c4k", download_subtitles: [{ language: "fr", forced: false, burned: false }], ...usual },
        { ...copy, original_kbps: 3_800, download_subtitles: [] },
      ],
      downloads: [
        { size: "original", copy: "c1", kbps: 3_992 },
        { size: "1080p", copy: "c4k", kbps: 8_192 },
      ],
    };
    signedIn([download("x1", MAC, "on_device")], { "GET /api/v1/works/w1": () => ({ status: 200, body: works }) });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await within(choose).findByRole("radio", { name: /^Original/ });
    expect(choose.querySelector<HTMLInputElement>("input:checked")!.value).toBe("1080p");
  });

  test("leaves it out while the usual subtitles are pictures, which are burned in", async () => {
    const usualPictures = {
      ...withOriginal,
      copies: [
        {
          ...withOriginal.copies[0]!,
          download_usual: [{ audio: null, subtitles: { language: "fr", forced: false, burned: true } }],
        },
      ],
    };
    signedIn([download("x1", MAC, "on_device")], {
      "GET /api/v1/works/w1": () => ({ status: 200, body: usualPictures }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await within(choose).findByRole("radio", { name: /^1080p/ });
    expect(within(choose).queryByRole("radio", { name: /^Original/ })).toBeNull();
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "");
    expect(within(choose).getByRole("radio", { name: /^Original/ })).toBeTruthy();
  });

  test("says each size, its picture and its tracks of the copy the server takes for it", async () => {
    // The first copy in 4K HDR, and a 1080p one copied as it is, dubbed, that makes the small sizes too.
    const works = {
      ...tenet,
      copies: [
        { ...copy, id: "c4k", width: 3840, height: 2160 },
        {
          ...copy,
          original_kbps: 9_500,
          audio_tracks: [
            { id: 1, codec: "aac", language: "de", channels: 2, title: null, default: true, label_marks: [] },
            { id: 2, codec: "aac", language: "en", channels: 2, title: null, default: false, label_marks: [] },
          ],
        },
      ],
      downloads: [
        { size: "original", copy: "c1", kbps: 9_692 },
        { size: "1080p", copy: "c4k", kbps: 8_192 },
        { size: "720p", copy: "c1", kbps: 4_192 },
      ],
    };
    const sent = signedIn([download("x1", MAC, "on_device")], {
      "GET /api/v1/works/w1": () => ({ status: 200, body: works }),
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    // The original's own picture, not the first copy's.
    const original = await within(choose).findByRole("radio", { name: /^Original · 1080p/ });
    expect(within(choose).getAllByRole("radio")).toHaveLength(3);
    const audios = () =>
      within(within(choose).getByLabelText("Audio"))
        .getAllByRole("option")
        .map((o) => o.textContent);
    await user.click(within(choose).getByRole("radio", { name: /^1080p/ }));
    expect(within(choose).queryByRole("option", { name: /German/ })).toBeNull();
    await user.click(original);
    expect(audios()).toHaveLength(2);
    expect(audios()[0]).toMatch(/German/);
    // One picked of a copy that has it isn't asked of one that doesn't.
    await user.selectOptions(within(choose).getByLabelText("Audio"), "en");
    await user.selectOptions(within(choose).getByLabelText("Audio"), "de");
    await user.click(within(choose).getByRole("radio", { name: /^1080p/ }));
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/conversions")).toBe(true));
    const body = sent.find((s) => s.route === "POST /api/v1/conversions")!.body as { audio?: string[] };
    expect(body).toMatchObject({ size: "1080p" });
    expect(body.audio ?? []).not.toContain("de");
  });

  const german = { ...copy.audio_tracks[0]!, language: "de" };
  /** The original's copy taken at every size, as the server says it is for what only that one has. */
  const allOfIt = [
    { size: "original", copy: "c1", kbps: 9_692 },
    { size: "1080p", copy: "c1", kbps: 8_192 },
    { size: "720p", copy: "c1", kbps: 4_192 },
  ];

  test("picture subtitles picked on the original stay though the next size's copy has none, and leave a way back to it", async () => {
    const works = {
      ...withOriginal,
      // It sounds otherwise, so the server doesn't take the other for the subtitles alone.
      copies: [{ ...copy, id: "c4k", width: 3840, height: 2160, audio_tracks: [german] }, withOriginal.copies[0]!],
      downloads: [
        { size: "original", copy: "c1", kbps: 9_692 },
        { size: "1080p", copy: "c4k", kbps: 8_192 },
      ],
    };
    const { user, choose, asked } = await choosingOf(works);
    const original = () => within(choose).queryByRole<HTMLInputElement>("radio", { name: /^Original/ });
    const subtitles = () => within(choose).getByLabelText<HTMLSelectElement>("Subtitles");
    await within(choose).findByRole("radio", { name: /^1080p/ });
    await user.click(original()!);
    await user.selectOptions(subtitles(), "fr");
    // They'd be burned in: 1080p now, still of the original's copy.
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^1080p/ }).checked).toBe(true);
    expect(subtitles().value).toBe("fr");
    expect(original()).toBeNull();
    await user.selectOptions(subtitles(), "Off");
    await user.click(original()!);
    expect(original()!.checked).toBe(true);
    await user.selectOptions(subtitles(), "fr");
    expect(await asked()).toMatchObject({ copy: "c1", size: "1080p", subtitles: ["fr"] });
  });

  test("made of the original's copy, no size is larger than it", async () => {
    const works = {
      ...withOriginal,
      copies: [
        // The usual ones, without the subtitles: the smaller sizes' sounds otherwise.
        { ...copy, id: "big" },
        { ...withOriginal.copies[0]!, width: 1280, height: 720 },
        { ...copy, id: "small", width: 960, height: 540, audio_tracks: [german] },
      ],
      downloads: [
        { size: "original", copy: "big", kbps: 9_692 },
        { size: "1080p", copy: "big", kbps: 8_192 },
        { size: "720p", copy: "big", kbps: 4_192 },
        { size: "540p", copy: "small", kbps: 2_192 },
      ],
      downloads_for: [
        {
          audio: null,
          subtitles: ["fr"],
          downloads: [
            { size: "original", copy: "c1", kbps: 5_192 },
            { size: "720p", copy: "c1", kbps: 4_192 },
            { size: "540p", copy: "small", kbps: 2_192 },
          ],
        },
      ],
    };
    const { user, choose, asked, subtitles } = await choosingOf(works);
    await user.click(await within(choose).findByRole("radio", { name: /^Original/ }));
    await user.selectOptions(subtitles, "fr");
    const sizes = () =>
      within(choose)
        .getAllByRole<HTMLInputElement>("radio")
        .map((radio) => radio.value);
    expect(sizes()).toEqual(["720p", "540p", "360p"]);
    expect(await asked()).toMatchObject({ copy: "c1", size: "720p", subtitles: ["fr"] });
  });

  test("audio and picture subtitles both picked on the original stay, though the next size's copy has the audio", async () => {
    const japanese = [copy.audio_tracks[0]!, { ...copy.audio_tracks[0]!, id: 2, language: "ja", default: false }];
    const works = {
      ...withOriginal,
      copies: [
        { ...copy, id: "c4k", width: 3840, height: 2160, audio_tracks: japanese },
        { ...withOriginal.copies[0]!, audio_tracks: japanese },
      ],
      downloads: [
        { size: "original", copy: "c1", kbps: 9_692 },
        { size: "1080p", copy: "c4k", kbps: 8_192 },
      ],
      downloads_for: [
        { audio: null, subtitles: ["fr"], downloads: allOfIt },
        { audio: "ja", subtitles: ["fr"], downloads: allOfIt },
      ],
    };
    const { user, choose, asked } = await choosingOf(works);
    const original = await within(choose).findByRole<HTMLInputElement>("radio", { name: /^Original/ });
    await user.click(original);
    await user.selectOptions(within(choose).getByLabelText("Audio"), "ja");
    expect(original.checked).toBe(true);
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "fr");
    const body = await asked();
    expect(body).toMatchObject({ size: "1080p", audio: "ja", subtitles: ["fr"] });
    // The server takes that copy for the two.
    expect("copy" in body).toBe(false);
  });

  test("the usual picture subtitles, picked again on the original, stay though the next size's copy has none", async () => {
    const forced = { audio: null, subtitles: { language: "fr", forced: true, burned: true } };
    const { user, choose, asked, subtitles } = await choosingOf({
      ...withOriginal,
      copies: [
        { ...copy, id: "c4k", width: 3840, height: 2160 },
        { ...withOriginal.copies[0]!, download_usual: [forced] },
      ],
      downloads: [
        { size: "original", copy: "c1", kbps: 9_692 },
        { size: "1080p", copy: "c4k", kbps: 8_192 },
      ],
    });
    // Off at 1080p; the original's own have pictures, so it's offered once they're off there too.
    await user.selectOptions(subtitles, "");
    await user.click(await within(choose).findByRole("radio", { name: /^Original/ }));
    await user.selectOptions(subtitles, "French · Forced");
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^1080p/ }).checked).toBe(true);
    expect(subtitles.selectedOptions[0]!.textContent).toBe("French · Forced");
    const body = await asked();
    expect(body).toMatchObject({ copy: "c1", size: "1080p" });
    expect("subtitles" in body).toBe(false);
  });

  test("the audio picked on the original stays though the size suggested next comes of a copy without it", async () => {
    // Over Japanese its subtitles are pictures; the copy that makes 1080p has English alone.
    const works = {
      ...withOriginal,
      copies: [
        { ...copy, id: "c4k", width: 3840, height: 2160 },
        {
          ...withOriginal.copies[0]!,
          audio_tracks: [copy.audio_tracks[0]!, { ...copy.audio_tracks[0]!, id: 2, language: "ja", default: false }],
          download_usual: [{ audio: "ja", subtitles: { language: "fr", forced: false, burned: true } }],
        },
      ],
      downloads: [
        { size: "original", copy: "c1", kbps: 9_692 },
        { size: "1080p", copy: "c4k", kbps: 8_192 },
      ],
      downloads_for: [{ audio: "ja", subtitles: [], downloads: allOfIt }],
    };
    const sent = signedIn([download("x1", MAC, "on_device")], {
      "GET /api/v1/works/w1": () => ({ status: 200, body: works }),
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await user.click(await within(choose).findByRole("radio", { name: /^Original/ }));
    const audio = within(choose).getByLabelText<HTMLSelectElement>("Audio");
    await user.selectOptions(audio, "ja");
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^1080p/ }).checked).toBe(true);
    expect(audio.value).toBe("ja");
    expect(within(choose).getByLabelText<HTMLSelectElement>("Subtitles").selectedOptions[0]!.textContent).toBe(
      "French",
    );
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/conversions")).toBe(true));
    const { body } = sent.find((s) => s.route === "POST /api/v1/conversions")!;
    // Of the copy that has it, which the server takes for the audio.
    expect(body).toMatchObject({ size: "1080p", audio: "ja" });
    expect("copy" in (body as object)).toBe(false);
  });

  test("the audio picked on the original stays when a device chosen next has another size suggested", async () => {
    // Its own copy makes 1080p too; the one that makes 720p has English alone.
    const works = {
      ...withOriginal,
      copies: [
        { ...copy, id: "small", width: 1280, height: 720 },
        {
          ...withOriginal.copies[0]!,
          audio_tracks: [copy.audio_tracks[0]!, { ...copy.audio_tracks[0]!, id: 2, language: "ja", default: false }],
          download_usual: [{ audio: "ja", subtitles: { language: "fr", forced: false, burned: true } }],
        },
      ],
      downloads: [
        { size: "original", copy: "c1", kbps: 9_692 },
        { size: "1080p", copy: "c1", kbps: 8_192 },
        { size: "720p", copy: "small", kbps: 4_192 },
      ],
      downloads_for: [{ audio: "ja", subtitles: [], downloads: allOfIt }],
    };
    signedIn([download("x1", MAC, "on_device")], { "GET /api/v1/works/w1": () => ({ status: 200, body: works }) });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await user.selectOptions(within(choose).getByLabelText("For"), IPAD);
    await user.click(await within(choose).findByRole("radio", { name: /^Original/ }));
    const audio = within(choose).getByLabelText<HTMLSelectElement>("Audio");
    await user.selectOptions(audio, "ja");
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^1080p/ }).checked).toBe(true);
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^720p/ }).checked).toBe(true);
    expect(audio.value).toBe("ja");
  });

  test("leaves it out while the usual subtitles over the audio picked are pictures", async () => {
    const dubbed = {
      ...withOriginal,
      copies: [
        {
          ...withOriginal.copies[0]!,
          audio_tracks: [copy.audio_tracks[0]!, { ...copy.audio_tracks[0]!, id: 2, language: "ja", default: false }],
          download_usual: [{ audio: "ja", subtitles: { language: "fr", forced: false, burned: true } }],
        },
      ],
    };
    signedIn([download("x1", MAC, "on_device")], { "GET /api/v1/works/w1": () => ({ status: 200, body: dubbed }) });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    const original = () => within(choose).queryByRole<HTMLInputElement>("radio", { name: /^Original/ });
    await within(choose).findByRole("radio", { name: /^Original/ });
    await user.click(original()!);
    await user.selectOptions(within(choose).getByLabelText("Audio"), "ja");
    expect(original()).toBeNull();
    // Without them it's back, not chosen by itself.
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "Off");
    expect(original()!.checked).toBe(false);
  });

  test("leaves it out where the server says the video can't be copied", async () => {
    signedIn([download("x1", MAC, "on_device")]);
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    await within(choose).findByRole("radio", { name: /^1080p/ });
    expect(within(choose).queryByRole("radio", { name: /^Original/ })).toBeNull();
  });
});

describe("a film in HEVC", () => {
  beforeEach(() => vi.stubGlobal("isSecureContext", true));
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
  });

  const inHevc = { ...tenet, copies: [{ ...tenet.copies[0]!, video_codec: "hevc", dynamic_range: "sdr" }] };
  const withOriginal = {
    downloads: [{ size: "original", copy: "c1", kbps: 9_692 }, ...tenet.downloads],
    downloads_for: [],
  };
  const choose = async (sizes: Route) => {
    const sent = signedIn([], {
      "GET /api/v1/works/w1": () => ({ status: 200, body: inHevc }),
      "GET /api/v1/conversions/sizes": sizes,
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "Download Tenet" }));
    const menu = await screen.findByRole("group", { name: "Download Tenet" });
    const asked = () =>
      sent.filter((s) => s.route === "GET /api/v1/conversions/sizes").map((s) => s.url.searchParams.get("device"));
    return { sent, user, menu, asked };
  };
  const original = { name: /^Original/ };

  test("has Original only for the device that plays it, picked there and gone with another", async () => {
    const { sent, user, menu, asked } = await choose((_, url) => ({
      status: 200,
      body: url.searchParams.get("device") === IPAD ? withOriginal : { ...withOriginal, downloads: tenet.downloads },
    }));
    const [who, go] = [within(menu).getByLabelText("For"), within(menu).getByRole("button", { name: "Download" })];
    await vi.waitFor(() => expect(go.hasAttribute("disabled")).toBe(false));
    expect(within(menu).queryByRole("radio", original)).toBeNull();
    await user.selectOptions(who, IPAD);
    await user.click(await within(menu).findByRole("radio", original));
    await user.selectOptions(who, IPHONE);
    // Not sent as it was picked for the iPad.
    await vi.waitFor(() => expect(within(menu).queryByRole("radio", original)).toBeNull());
    await user.selectOptions(who, IPAD);
    await within(menu).findByRole("radio", original);
    expect(asked()).toContain(IPHONE);
    await vi.waitFor(() => expect(go.hasAttribute("disabled")).toBe(false));
    await user.click(go);
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({
        size: "original",
        device: IPAD,
      }),
    );
  });

  test("has the sizes any device plays where a device's own can't be had", async () => {
    const { menu } = await choose(() => ({
      status: 404,
      body: { code: "not_found", message: "There's nothing here." },
    }));
    const go = within(menu).getByRole("button", { name: "Download" });
    await vi.waitFor(() => expect(go.hasAttribute("disabled")).toBe(false));
    expect(within(menu).getAllByRole("radio")).toHaveLength(4);
  });
});

test("a film in H.264 has one set of sizes for every device, never asked for by device", async () => {
  vi.stubGlobal("isSecureContext", true);
  onTestFinished(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
  });
  const h264 = { ...tenet, copies: [{ ...tenet.copies[0]!, video_codec: "h264" }] };
  const sent = signedIn([], { "GET /api/v1/works/w1": () => ({ status: 200, body: h264 }) });
  start("/works/w1");
  await userEvent.click(await screen.findByRole("button", { name: "Download Tenet" }));
  await userEvent.selectOptions(await screen.findByLabelText("For"), IPAD);
  expect(sent.some((s) => s.route.endsWith("/conversions/sizes"))).toBe(false);
});

describe("the Download menu's languages, of the copies the server says it takes", () => {
  beforeEach(() => vi.stubGlobal("isSecureContext", true));
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
  });

  const copy = tenet.copies[0]!;
  const track = (id: number, language: string) => ({ ...copy.audio_tracks[0]!, id, language, default: id === 1 });
  const all = (of: string) => tenet.downloads.map((d) => ({ ...d, copy: of }));
  const texts = (select: HTMLElement) =>
    within(select)
      .getAllByRole("option")
      .map((o) => o.textContent);

  // The usual copy has French only as commentary, and Spanish subtitles; the other, French sound and German subtitles.
  const talked = {
    ...tenet,
    copies: [
      {
        ...copy,
        audio_tracks: [track(1, "eng"), { ...track(2, "fre"), title: "Commentary", commentary: true }],
        download_subtitles: [{ language: "spa", burned: false }],
      },
      {
        ...copy,
        id: "c2",
        audio_tracks: [track(1, "fr"), track(2, "de")],
        download_subtitles: [{ language: "ger", burned: false }],
      },
    ],
    downloads_for: [
      { audio: "fre", subtitles: [], downloads: all("c2") },
      { audio: "fr", subtitles: [], downloads: all("c2") },
      { audio: "de", subtitles: [], downloads: all("c2") },
    ],
  };

  test("subtitles picked go where the audio picked next takes a copy without them, as shown", async () => {
    const { user, choose, asked, subtitles } = await choosingOf(talked);
    const audio = within(choose).getByLabelText<HTMLSelectElement>("Audio");
    // Every language some copy has, each once; subtitles as they go with the audio.
    expect(texts(audio)).toEqual(["English", "French", "German"]);
    expect(texts(subtitles)).toEqual(["Off", "Spanish"]);
    await user.selectOptions(subtitles, "Spanish");
    await user.selectOptions(audio, "French");
    expect(audio.selectedOptions[0]!.textContent).toBe("French");
    expect(texts(audio)).toEqual(["English", "French", "German"]);
    expect(texts(subtitles)).toEqual(["Off", "German"]);
    expect(subtitles.selectedOptions[0]!.textContent).toBe("Off");
    await user.selectOptions(subtitles, "German");
    const body = await asked();
    expect(body).toMatchObject({ size: "1080p", audio: "fr", subtitles: ["ger"] });
    // The server takes it: no copy is named.
    expect("copy" in body).toBe(false);
  });

  test("subtitles let go don't come back with the audio before", async () => {
    const { user, choose, asked, subtitles } = await choosingOf(talked);
    const audio = within(choose).getByLabelText<HTMLSelectElement>("Audio");
    await user.selectOptions(subtitles, "Spanish");
    await user.selectOptions(audio, "French");
    await user.selectOptions(audio, "English");
    expect(subtitles.selectedOptions[0]!.textContent).toBe("Off");
    expect("subtitles" in (await asked())).toBe(false);
  });

  test("subtitles in another script are offered only where the copy taken has that script", async () => {
    const chinese = {
      ...tenet,
      copies: [
        { ...copy, download_subtitles: [{ language: "zh-Hant", burned: false }] },
        // It sounds otherwise: with no audio picked, it isn't taken for its subtitles.
        {
          ...copy,
          id: "c2",
          audio_tracks: [track(1, "zh")],
          download_subtitles: [{ language: "zh-Hans", burned: false }],
        },
      ],
      downloads_for: [{ audio: "zh", subtitles: [], downloads: all("c2") }],
    };
    const { user, choose, subtitles } = await choosingOf(chinese);
    expect(texts(subtitles)).toEqual(["Off", "Traditional Chinese"]);
    await user.selectOptions(within(choose).getByLabelText("Audio"), "Chinese");
    expect(texts(subtitles)).toEqual(["Off", "Simplified Chinese"]);
  });

  test("audio the file names no language for is the usual audio, not another copy's", async () => {
    const { user, choose, asked } = await choosingOf({
      ...tenet,
      copies: [
        { ...copy, audio_tracks: [{ ...copy.audio_tracks[0]!, language: null }] },
        { ...copy, id: "c2", audio_tracks: [track(1, "fre")] },
      ],
      downloads_for: [{ audio: "fre", subtitles: [], downloads: all("c2") }],
    });
    const audio = within(choose).getByLabelText<HTMLSelectElement>("Audio");
    expect(texts(audio)).toEqual(["The usual audio", "French"]);
    expect(audio.value).toBe("");
    await user.selectOptions(audio, "French");
    await user.selectOptions(audio, "The usual audio");
    expect(audio.value).toBe("");
    await user.selectOptions(audio, "French");
    expect(await asked()).toMatchObject({ audio: "fre" });
  });

  test("subtitles another copy has are offered, and the sizes are that copy's", async () => {
    const small = tenet.downloads.slice(1).map((d) => ({ ...d, copy: "c2" }));
    const { user, choose, asked, subtitles } = await choosingOf({
      ...tenet,
      copies: [
        { ...copy, download_subtitles: [{ language: "eng", burned: false }] },
        {
          ...copy,
          id: "c2",
          width: 1280,
          height: 720,
          download_subtitles: [
            { language: "en", burned: false },
            { language: "ita", burned: false },
          ],
        },
      ],
      downloads_for: [{ audio: null, subtitles: ["ita"], downloads: small }],
    });
    expect(texts(subtitles)).toEqual(["Off", "English", "Italian"]);
    await user.selectOptions(subtitles, "Italian");
    expect(subtitles.selectedOptions[0]!.textContent).toBe("Italian");
    expect(within(choose).queryByRole("radio", { name: /^1080p/ })).toBeNull();
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^720p/ }).checked).toBe(true);
    // English is still the usual copy's.
    await user.selectOptions(subtitles, "English");
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^1080p/ }).checked).toBe(true);
    expect(await asked()).toMatchObject({ size: "1080p", subtitles: ["eng"] });
  });
});

describe("the Download menu's Subtitles", () => {
  beforeEach(() => vi.stubGlobal("isSecureContext", true));
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
  });

  const copy = tenet.copies[0]!;
  const audio = copy.audio_tracks[0]!;

  const choosing = (more: Partial<typeof copy>) => choosingOf({ ...tenet, copies: [{ ...copy, ...more }] });
  const shown = (select: HTMLSelectElement) => select.selectedOptions[0]!.textContent;

  const dubbed = {
    audio_tracks: [audio, { ...audio, id: 2, language: "ja", default: false }],
    download_subtitles: [{ language: "eng", burned: false }],
    download_usual: [{ audio: "ja", subtitles: { language: "eng", forced: false, burned: false } }],
  };

  test("shows those that come with the audio picked, left to the server", async () => {
    const { user, choose, asked, subtitles } = await choosing(dubbed);
    expect(shown(subtitles)).toBe("Off");
    await user.selectOptions(within(choose).getByLabelText("Audio"), "ja");
    expect(shown(subtitles)).toBe("English");
    const body = await asked();
    expect(body.audio).toBe("ja");
    expect("subtitles" in body).toBe(false);
  });

  test("turns those that come with the audio picked off", async () => {
    const { user, choose, asked, subtitles } = await choosing(dubbed);
    await user.selectOptions(within(choose).getByLabelText("Audio"), "ja");
    await user.selectOptions(subtitles, "Off");
    expect(shown(subtitles)).toBe("Off");
    expect(await asked()).toMatchObject({ audio: "ja", subtitles: [] });
  });

  test("calls the usual ones with no language Unknown, which Off turns off and Unknown brings back", async () => {
    const unnamed = { download_usual: [{ subtitles: { forced: false, burned: true } }] };
    const { user, asked, subtitles } = await choosing(unnamed);
    expect(shown(subtitles)).toBe("Unknown");
    await user.selectOptions(subtitles, "Off");
    expect(shown(subtitles)).toBe("Off");
    await user.selectOptions(subtitles, "Unknown");
    expect(shown(subtitles)).toBe("Unknown");
    // They've no language to be asked for by: the usual ones, as with none picked.
    expect("subtitles" in (await asked())).toBe(false);
  });

  test("says forced ones aren't all of a language's, which can still be picked", async () => {
    const forced = { subtitles: { language: "eng", forced: true, burned: false } };
    const { user, asked, subtitles } = await choosing({ ...dubbed, download_usual: [forced] });
    expect(shown(subtitles)).toBe("English · Forced");
    await user.selectOptions(subtitles, "English");
    expect((await asked()).subtitles).toEqual(["eng"]);
  });

  test("sends none for Unknown turned off", async () => {
    const { user, asked, subtitles } = await choosing({
      download_usual: [{ subtitles: { forced: false, burned: true } }],
    });
    await user.selectOptions(subtitles, "Off");
    expect((await asked()).subtitles).toEqual([]);
  });
});

describe("asking again for a failed download", () => {
  afterEach(() => vi.unstubAllGlobals());

  test("leaves what it was asked with to the server, whatever is kept of it here", async () => {
    storeKept(keptDownload({ id: "x1", subtitles: [{ track: 1, language: "eng" }] }));
    const sent = signedIn([], {
      "POST /api/v1/conversions/x1/again": () => ({ status: 201, body: { downloads: [] } }),
    });
    await askAgain(download("x1", MAC, "failed"));
    // Nor is it cleared from here: the server let it go with the new one made.
    expect(sent.filter((s) => /^(POST|DELETE)/.test(s.route)).map(({ route, body }) => ({ route, body }))).toEqual([
      { route: "POST /api/v1/conversions/x1/again", body: { from: deviceId() } },
    ]);
    forgetStored();
  });
});

// ---- A season ----

const shows = { id: "l2", name: "TV Shows", kind: "shows" };
const ep = (id: string, number: number) => ({
  id,
  number,
  title: `Episode ${number}`,
  state: "here",
  date: "2022-04-01",
  runtime_ms: 2_700_000,
  copies: 1,
  available: true,
  watched: false,
  still: null,
});
const seasonRoutes: Record<string, Handler> = {
  "GET /api/v1/libraries": () => ({ status: 200, body: { items: [shows] } }),
  "GET /api/v1/works/s1": () => ({
    status: 200,
    body: { ...tenet, id: "s1", kind: "show", title: "Slow Horses", library: shows, copies: [] },
  }),
  "GET /api/v1/shows/s1": () => ({
    status: 200,
    body: {
      id: "s1",
      title: "Slow Horses",
      genres: [],
      origin: "provider",
      status: "continuing",
      episode_order: "aired",
      episode_orders: ["aired"],
      available: true,
      library: shows,
      ids: [],
      credits: [],
      seasons: [
        {
          id: "season-1",
          number: 1,
          title: "Season 1",
          episodes: 2,
          aired: 2,
          copied: 2,
          available: 2,
          missing: 0,
          watched: 0,
          left: 2,
        },
      ],
      episodes: 2,
      watched_episodes: 0,
      ...noFacts,
    },
  }),
  "GET /api/v1/shows/s1/seasons/1": () => ({
    status: 200,
    body: { id: "season-1", show: "s1", number: 1, title: "Season 1", episodes: [ep("e1", 1), ep("e2", 2)] },
  }),
};

const refusal = { status: 409, body: { code: "full", message: "There's no room." } };

describe("a season's Download menu", () => {
  beforeEach(() => vi.stubGlobal("isSecureContext", true));
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
    forgetCollecting();
    forgetStored();
  });

  test("each device's Download the other N says which device, after the words it shows", async () => {
    signedIn([download("x1", IPAD, "on_device", { work: "e1", title: "Episode 1" })], seasonRoutes);
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: /^1 of 2 on iPad/ }));
    const ipad = await screen.findByRole("group", { name: "iPad · Bosh app" });
    expect(screen.getByRole("heading", { name: "Season 1 · for iPad" })).toBeTruthy();
    expect(within(ipad).getByText(/^1 of 2 episodes downloaded · [0-9.]+ GB$/)).toBeTruthy();
    const rest = within(ipad).getByRole("button", {
      name: /^Download the other 1, 720p · about .+, to iPad · Bosh app$/,
    });
    expect(rest.textContent).toBe("Download the other 1");
    // The trash can removes the one there; nothing's on its way to cancel.
    expect(within(ipad).getByRole("button", { name: "Remove season 1 from iPad · Bosh app" })).toBeTruthy();
    expect(within(ipad).queryByRole("button", { name: /^Cancel/ })).toBeNull();
  });

  /** The season on the iPad: its first episode there, its second on its way, and what each DELETE does to it. */
  const onIpad = (more: Record<string, Route> = {}) => {
    let there = [download("x1", IPAD, "on_device", { work: "e1" }), download("x2", IPAD, "converting", { work: "e2" })];
    return signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/conversions": () => ({
        status: 200,
        // Another profile's, for one that manages: never this menu's.
        body: {
          downloads: there,
          others: [{ profile: "p2", profile_name: "Sam", download: download("s1", IPAD, "on_device", { work: "e2" }) }],
        },
      }),
      "DELETE /api/v1/conversions/x1": () => {
        there = there.map((d) => (d.id === "x1" ? { ...d, removing: true } : d));
        return { status: 204 };
      },
      "DELETE /api/v1/conversions/x2": () => {
        there = there.filter((d) => d.id !== "x2");
        return { status: 204 };
      },
      ...more,
    });
  };
  const ended = (sent: { route: string }[]) => sent.map((s) => s.route).filter((r) => r.startsWith("DELETE"));

  test("another device's × cancels only what's on its way there, without asking", async () => {
    const sent = onIpad();
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: /^1 of 2 on iPad/ }));
    await user.click(screen.getByRole("button", { name: "Cancel the 1 episode coming to iPad · Bosh app" }));
    await vi.waitFor(() =>
      expect(document.getElementById("announce")!.textContent).toBe("Canceled 1 episode for iPad."),
    );
    expect(ended(sent)).toEqual(["DELETE /api/v1/conversions/x2"]);
  });

  test("another device's × leaves one that has reached it, and counts those it canceled", async () => {
    const coming = ["e1", "e2"].map((work, i) => download(`x${i + 2}`, IPAD, "collecting", { work }));
    const there = { status: 409, body: { code: "conflict", message: "That can't change now." } };
    let second: object = { status: 204 };
    const sent = onIpad({
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: coming, others: [] } }),
      "DELETE /api/v1/conversions/x2": () => there,
      "DELETE /api/v1/conversions/x3": () => second as { status: number },
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    const control = await screen.findByRole("button", { name: /^0 of 2 on iPad/ });
    const cancel = async () => {
      await user.click(control);
      await user.click(screen.getByRole("button", { name: "Cancel the 2 episodes coming to iPad · Bosh app" }));
    };
    const said = (words: string) =>
      vi.waitFor(() => expect(document.getElementById("announce")!.textContent).toBe(words));
    await cancel();
    await said("Canceled 1 episode for iPad.");
    expect(ended(sent)).toHaveLength(2);
    expect(sent.filter((r) => r.route.startsWith("DELETE")).every((r) => r.url.search === "?coming=true")).toBe(true);
    // Gone already, from another tab: not this one's doing.
    second = { status: 404, body: { code: "not_found", message: "Not found." } };
    await cancel();
    await said("Nothing was still on its way to iPad.");
  });

  test("this device's × cancels what's still coming, leaving what's kept, and what arrives as it's pressed", async () => {
    storeKept(keptDownload({ id: "x1", work: "e1" }));
    let there = [
      download("x1", deviceId(), "on_device", { work: "e1" }),
      download("x2", deviceId(), "queued", { work: "e2" }),
    ];
    const routes = {
      ...seasonRoutes,
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "DELETE /api/v1/conversions/x2": () => {
        there = there.filter((d) => d.id !== "x2");
        return { status: 204 };
      },
    };
    const sent = signedIn([], routes);
    await readHere(me.profile.id, me.account.id);
    const user = userEvent.setup();
    start("/works/s1/season-1");
    const said = () => document.getElementById("announce")!.textContent;
    const cancel = async () => {
      await user.click(await screen.findByRole("button", { name: /^1 of 2 downloaded/ }));
      const row = await screen.findByRole("group", { name: "This device" });
      expect(within(row).getByRole("button", { name: "Remove season 1 from this device" })).toBeTruthy();
      await user.click(within(row).getByRole("button", { name: "Cancel the 1 episode coming to this device" }));
    };
    // Whole here as it's pressed, the server not told yet: it stays, and the server is asked nothing.
    storeKept(keptDownload({ id: "x2", work: "e2" }));
    await cancel();
    await vi.waitFor(() => expect(said()).toBe("Nothing was still on its way to this device."));
    expect(ended(sent)).toEqual([]);
    stored.kept.delete("x2");
    await cancel();
    await vi.waitFor(() => expect(said()).toBe("Canceled 1 episode for this device."));
    expect(sent.filter((r) => r.route.startsWith("DELETE")).map((r) => r.route + r.url.search)).toEqual([
      "DELETE /api/v1/conversions/x2?coming=true",
    ]);
    expect(stored.kept.get("x1")?.state).toBe("on_device");
    // With none coming, there's nothing to cancel.
    await user.click(await screen.findByRole("button", { name: /^1 of 2 downloaded/ }));
    expect(screen.queryByRole("button", { name: /^Cancel the/ })).toBeNull();
  });

  test("suggests the original for a season where its first episode's is no larger", async () => {
    const first = {
      ...tenet,
      id: "e1",
      copies: [{ ...tenet.copies[0]!, original_kbps: 3_800 }],
      downloads: [{ size: "original", copy: "c1", kbps: 3_992 }, ...tenet.downloads],
    };
    const sent = signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/works/e1": () => ({ status: 200, body: first }),
      "GET /api/v1/conversions/usual": () => ({ status: 200, body: { subtitles: null } }),
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download season 1" }));
    const choose = await screen.findByRole("group", { name: /^Download/ });
    const original = await within(choose).findByRole<HTMLInputElement>("radio", { name: /^Original/ });
    // Smaller than 720p's 4,192 too, which an iPhone would have.
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    expect(original.checked).toBe(true);
    expect(original.closest("label")!.textContent).toContain("Suggested");
    await user.click(within(choose).getByRole("button", { name: /^Download 2/ }));
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({
        works: ["e1", "e2"],
        size: "original",
      }),
    );
  });

  test("another device's trash can asks first, then removes only what's there; Cancel leaves it", async () => {
    const sent = onIpad();
    const user = userEvent.setup();
    start("/works/s1/season-1");
    const control = await screen.findByRole("button", { name: /^1 of 2 on iPad/ });
    const ask = async () => {
      await user.click(control);
      await user.click(screen.getByRole("button", { name: "Remove season 1 from iPad · Bosh app" }));
      return screen.findByRole("dialog", { name: "Remove season 1 from iPad · Bosh app?" });
    };
    let dialog = await ask();
    expect(dialog.textContent).toContain("The file on iPad goes the next time Bosh opens there.");
    expect(dialog.textContent).toContain("The 1 still on its way isn’t canceled.");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(document.activeElement).toBe(control));
    expect(ended(sent)).toEqual([]);
    dialog = await ask();
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await vi.waitFor(() =>
      expect(document.getElementById("announce")!.textContent).toBe(
        "1 download goes from iPad the next time Bosh opens there.",
      ),
    );
    expect(ended(sent)).toEqual(["DELETE /api/v1/conversions/x1"]);
  });

  test("removing from another device, refused, says why in the question", async () => {
    onIpad({ "DELETE /api/v1/conversions/x1": () => refusal });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: /^1 of 2 on iPad/ }));
    await user.click(screen.getByRole("button", { name: "Remove season 1 from iPad · Bosh app" }));
    const dialog = await screen.findByRole("dialog", { name: /^Remove season 1/ });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(await within(dialog).findByText("There's no room.")).toBeTruthy();
  });

  test("while a switch of profile is asked for, neither of another device's does anything", async () => {
    const sent = onIpad();
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: /^1 of 2 on iPad/ }));
    const both = [/^Cancel the 1/, /^Remove season 1/].map((name) => screen.getByRole("button", { name }));
    let known!: () => void;
    act(() => void (known = goingHere("p2")));
    for (const each of both) {
      expect(each.getAttribute("aria-disabled")).toBe("true");
      await user.click(each);
    }
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(ended(sent)).toEqual([]);
    // Not made: they do again.
    act(known);
    await user.click(both[1]!);
    expect(await screen.findByRole("dialog", { name: /^Remove season 1/ })).toBeTruthy();
  });

  test("removed from another device, the control has fewer words for a phone, its name them all", async () => {
    signedIn([download("x1", IPAD, "on_device", { work: "e1", removing: true })], seasonRoutes);
    start("/works/s1/season-1");
    const control = await screen.findByRole("button", { name: "Removed from iPad: season 1" });
    expect(control.querySelector(".dl-full")!.textContent).toBe("Removed from iPad");
    expect(control.querySelector(".dl-short")!.textContent).toBe("Removed");
  });

  test("the audio picked on the original keeps the size suggested, whose copy the server then takes has it", async () => {
    const copy = tenet.copies[0]!;
    const english = copy.audio_tracks[0]!;
    const sizes = (small: string) => [
      { size: "original", copy: "c1", kbps: 9_692 },
      { size: "1080p", copy: "c1", kbps: 8_192 },
      { size: "720p", copy: small, kbps: 4_192 },
    ];
    // The first episode: a small copy with English alone makes 720p; Japanese, which comes with pictures, takes the
    // larger copy there too, as the server says.
    const first = {
      ...tenet,
      id: "e1",
      copies: [
        { ...copy, id: "small", width: 1280, height: 720 },
        {
          ...copy,
          original_kbps: 9_500,
          audio_tracks: [english, { ...english, id: 2, language: "ja", default: false }],
          download_usual: [{ audio: "ja", subtitles: { language: "fr", forced: false, burned: true } }],
        },
      ],
      downloads: sizes("small"),
      downloads_for: [{ audio: "ja", subtitles: [], downloads: sizes("c1") }],
    };
    const sent = signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/works/e1": () => ({ status: 200, body: first }),
      "GET /api/v1/conversions/usual": () => ({ status: 200, body: { subtitles: null } }),
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download season 1" }));
    const choose = await screen.findByRole("group", { name: /^Download/ });
    await within(choose).findByRole("radio", { name: /^Original/ });
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    const audio = within(choose).getByLabelText<HTMLSelectElement>("Audio");
    const checked = () => choose.querySelector<HTMLInputElement>("input:checked")!.value;
    // Offered at the size suggested, though its usual copy hasn't it.
    expect(within(audio).getAllByRole("option")).toHaveLength(2);
    await user.click(within(choose).getByRole("radio", { name: /^Original/ }));
    await user.selectOptions(audio, "ja");
    expect([checked(), audio.value]).toEqual(["720p", "ja"]);
    await user.click(within(choose).getByRole("button", { name: /^Download 2/ }));
    await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/conversions")).toBe(true));
    const body = sent.find((s) => s.route === "POST /api/v1/conversions")!.body as Record<string, unknown>;
    expect(body).toMatchObject({ works: ["e1", "e2"], size: "720p", audio: "ja" });
    expect("copy" in body).toBe(false);
  });

  // French pictures picked at Original; 720p suggested. Which sizes' copies have them: each sounds otherwise, so the
  // server doesn't take another for the subtitles alone.
  test.each([
    ["the size suggested, where its copy has them", [false, true, false], "720p", "fr"],
    ["else the largest whose copy has them", [true, false, true], "1080p", "fr"],
    ["else the size suggested, without them", [false, false, false], "720p", ""],
  ])("picture subtitles picked on the original move to %s", async (_, has, size, subtitles) => {
    const copy = tenet.copies[0]!;
    const having = (id: string, language: string, french: boolean) => ({
      ...copy,
      id,
      audio_tracks: [{ ...copy.audio_tracks[0]!, language }],
      download_subtitles: french ? [{ language: "fr", burned: true }] : [],
    });
    const rungs = ["1080p", "720p", "540p"];
    const first = {
      ...tenet,
      id: "e1",
      copies: [
        { ...having("c0", "en", true), original_kbps: 9_500 },
        ...rungs.map((rung, i) => having(rung, ["de", "it", "ja"][i]!, has[i]!)),
      ],
      downloads: [
        { size: "original", copy: "c0", kbps: 9_692 },
        ...rungs.map((rung) => ({ size: rung, copy: rung, kbps: 1_000 })),
      ],
    };
    signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/works/e1": () => ({ status: 200, body: first }),
      "GET /api/v1/conversions/usual": () => ({ status: 200, body: { subtitles: null } }),
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download season 1" }));
    const choose = await screen.findByRole("group", { name: /^Download/ });
    const original = await within(choose).findByRole<HTMLInputElement>("radio", { name: /^Original/ });
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    await user.click(original);
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "fr");
    expect(choose.querySelector<HTMLInputElement>("input:checked")!.value).toBe(size);
    expect(within(choose).getByLabelText<HTMLSelectElement>("Subtitles").value).toBe(subtitles);
  });

  const failed = (id: string, on: string, work: string) =>
    download(id, on, "failed", { work, copy: `c-${work}`, error: "conversion" });
  test("lists a device where every one failed, whose Try again asks for each again and clears it", async () => {
    let there = [failed("x2", IPAD, "e2"), failed("x1", IPAD, "e1"), failed("x3", IPHONE, "e1")];
    there.push(failed("x4", IPAD, "other"));
    const others = [{ ...failed("x5", IPAD, "e1"), profile: { id: "p2", name: "Sam" } }];
    const again = (id: string) => () => {
      there = there.filter((d) => d.id !== id);
      return { status: 201, body: { downloads: [] } };
    };
    const sent = signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others } }),
      "POST /api/v1/conversions/x1/again": again("x1"),
      "POST /api/v1/conversions/x2/again": again("x2"),
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download failed: season 1" }));
    // Every one failed: the title alone, as a title's.
    expect(await screen.findByRole("heading", { name: "Season 1" })).toBeTruthy();
    const iphone = screen.getByRole("group", { name: "iPhone · Bosh app" });
    expect(within(iphone).getByText("1 failed")).toBeTruthy();
    // The episode never asked for there is still offered, apart from the failed one.
    expect(within(iphone).getByRole("button", { name: /^Download the other 1, 720p/ })).toBeTruthy();
    const ipad = screen.getByRole("group", { name: "iPad · Bosh app" });
    expect(within(ipad).getByText("2 failed")).toBeTruthy();
    expect(within(ipad).queryByRole("button", { name: /^Download the other/ })).toBeNull();
    await user.click(within(ipad).getByRole("button", { name: "Try again: Season 1 for iPad · Bosh app" }));
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const changes = sent.filter((s) => /^(POST|DELETE)/.test(s.route));
    // In the season's order; no one else's, nor another title's.
    expect(changes.map((s) => s.route)).toEqual([
      "POST /api/v1/conversions/x1/again",
      "POST /api/v1/conversions/x2/again",
    ]);
    expect(changes[0]!.body).toEqual({ from: deviceId() });
  });

  test("with every one failed the control says so, as a title's does; with one under way it doesn't", async () => {
    signedIn([failed("x1", IPAD, "e1"), failed("x2", IPHONE, "e2")], seasonRoutes);
    start("/works/s1/season-1");
    const control = await screen.findByRole("button", { name: "Download failed: season 1" });
    // On a phone, the short word under its icon.
    expect(control.querySelector(".dl-full")!.textContent).toBe("Download failed");
    expect(control.querySelector(".dl-short")!.textContent).toBe("Failed");
    expect(control.className).toContain("is-failed");
    await userEvent.click(control);
    // Its menu lists them, each with the alert icon.
    const ipad = await screen.findByRole("group", { name: "iPad · Bosh app" });
    expect(within(ipad).getByText("1 failed").querySelector("svg")).toBeTruthy();
    cleanup();
    signedIn([failed("x1", IPAD, "e1"), download("x2", IPAD, "queued", { work: "e2" })], seasonRoutes);
    start("/works/s1/season-1");
    expect(await screen.findByRole("button", { name: /^0 of 2 on iPad/ })).toBeTruthy();
  });

  test("Try again leaves one the server refuses as it was, saying why, and asks for the rest", async () => {
    let there = [failed("x1", IPAD, "e1"), failed("x2", IPAD, "e2")];
    const sent = signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "POST /api/v1/conversions/x1/again": () => refusal,
      "POST /api/v1/conversions/x2/again": () => {
        there = [there[0]!, download("n2", IPAD, "queued", { work: "e2" })];
        return { status: 201, body: { downloads: [] } };
      },
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download failed: season 1" }));
    await user.click(await screen.findByRole("button", { name: /^Try again/ }));
    const ipad = screen.getByRole("group", { name: "iPad · Bosh app" });
    expect(await within(ipad).findByText("There's no room.")).toBeTruthy();
    expect(within(ipad).getByText("0 of 2 episodes downloaded · 1 more coming")).toBeTruthy();
    // Its button went with the row it was in: focus isn't lost.
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: /^Season 1/ }));
    expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
  });

  test("Try again goes on with the menu shut, and its buttons wait for it in the menu opened again", async () => {
    let answer: (() => void) | undefined;
    const held = new Promise<void>((done) => (answer = done));
    const asked = async () => {
      await held;
      return { status: 201, body: { downloads: [] } };
    };
    const sent = signedIn([failed("x1", IPAD, "e1"), failed("x2", IPAD, "e2")], {
      ...seasonRoutes,
      "POST /api/v1/conversions/x1/again": asked,
      "POST /api/v1/conversions/x2/again": asked,
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    const control = await screen.findByRole("button", { name: "Download failed: season 1" });
    await user.click(control);
    await user.click(await screen.findByRole("button", { name: /^Try again/ }));
    await user.keyboard("{Escape}");
    await vi.waitFor(() => expect(screen.queryByRole("button", { name: /^Try again/ })).toBeNull());
    await user.click(control);
    const waiting = [/^Try again/, /^Clear Season 1/].map((name) => screen.getByRole("button", { name }));
    expect(waiting.map((button) => button.hasAttribute("disabled"))).toEqual([true, true]);
    await user.keyboard("{Escape}");
    const elsewhere = screen.getAllByRole("link", { name: "Home" })[0]!;
    elsewhere.focus();
    answer!();
    const routes = () => sent.map((s) => s.route);
    await vi.waitFor(() => expect(routes()).toContain("POST /api/v1/conversions/x2/again"));
    expect(routes().filter((r) => r.startsWith("POST"))).toHaveLength(2);
    // Said once it's done; focus stays where the person went meanwhile.
    await vi.waitFor(() => expect(document.body.textContent).toContain("Season 1 asked for again."));
    expect(document.activeElement).toBe(elsewhere);
    await user.click(control);
    await vi.waitFor(() =>
      expect(screen.getByRole("button", { name: /^Try again/ }).hasAttribute("disabled")).toBe(false),
    );
  });

  test("a device's failed ones clear with ×, and the season can be asked for there again", async () => {
    let there = [failed("x1", IPAD, "e1"), failed("x2", IPAD, "e2")];
    const cleared = (id: string) => () => {
      there = there.filter((d) => d.id !== id);
      return { status: 204 };
    };
    signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "DELETE /api/v1/conversions/x1": cleared("x1"),
      // Cleared in another tab already.
      "DELETE /api/v1/conversions/x2": () => {
        there = there.filter((d) => d.id !== "x2");
        return { status: 404, body: { code: "not_found", message: "There's nothing here." } };
      },
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download failed: season 1" }));
    // It has Try again, so it isn't among those the season can be sent to.
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: /^Download/ });
    expect(within(choose).queryByRole("option", { name: "iPad · Bosh app" })).toBeNull();
    await user.click(within(choose).getByRole("button", { name: "Cancel" }));
    await user.click(screen.getByRole("button", { name: "Download failed: season 1" }));
    await user.click(await screen.findByRole("button", { name: "Clear Season 1 for iPad · Bosh app" }));
    await vi.waitFor(() => expect(there).toEqual([]));
    await vi.waitFor(async () => {
      if (!screen.queryByRole("dialog")) await user.click(screen.getByRole("button", { name: "Download season 1" }));
      expect(screen.getByRole("option", { name: "iPad · Bosh app" })).toBeTruthy();
    });
  });

  test("a device's failed ones, some still to be removed from it, say when they go once cleared", async () => {
    let there = [failed("x1", IPAD, "e1"), { ...failed("x2", IPAD, "e2"), removing: true }];
    signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "DELETE /api/v1/conversions/x1": () => {
        there = there.filter((d) => d.id !== "x1");
        return { status: 204 };
      },
      "DELETE /api/v1/conversions/x2": () => {
        there = there.map((d) =>
          d.id === "x2" ? download("x2", IPAD, "on_device", { work: "e2", removing: true }) : d,
        );
        return { status: 204 };
      },
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download failed: season 1" }));
    await user.click(await screen.findByRole("button", { name: "Clear Season 1 for iPad · Bosh app" }));
    await screen.findByRole("button", { name: "Removed from iPad: season 1" });
    await vi.waitFor(() =>
      expect(document.getElementById("announce")!.textContent).toBe(
        "Season 1 goes from iPad the next time Bosh opens there.",
      ),
    );
  });

  test("Download the other N has the server replace a failed one, never clearing it to be listed as going", async () => {
    let there = [
      download("x1", IPAD, "on_device", { work: "e1" }),
      { ...failed("x2", IPAD, "e2"), error: "not_allowed", removing: true },
    ];
    let refused = true;
    const sent = signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      "POST /api/v1/conversions": () => {
        if (refused) return refusal;
        there = [there[0]!, download("x3", IPAD, "queued", { work: "e2" })];
        return { status: 201, body: { downloads: [there[1]] } };
      },
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: /^1 of 2 on iPad/ }));
    const other = () => screen.getByRole("button", { name: /^Download the other 1/ });
    await user.click(other());
    await screen.findByText("There's no room.");
    refused = false;
    await user.click(other());
    // Said once all that asking for them takes is done.
    await vi.waitFor(() => expect(document.getElementById("announce")!.textContent).toMatch(/queued/i));
    expect(sent.filter((s) => s.route.startsWith("DELETE"))).toEqual([]);
  });

  type Usual = { language: string; forced: boolean; burned: boolean };
  /** The season's chooser, whose first episode has no usual subtitles; `usual`, the others' as the server says. */
  async function choosingSeason(usual: Usual | null | "failed", copy = {}) {
    const first = {
      ...tenet,
      id: "e1",
      kind: "episode",
      title: "Episode 1",
      copies: [{ ...tenet.copies[0]!, ...copy }],
    };
    const sent = signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/works/e1": () => ({ status: 200, body: first }),
      "GET /api/v1/conversions/usual": () =>
        usual === "failed"
          ? { status: 422, body: { code: "invalid", message: "No." } }
          : { status: 200, body: { subtitles: usual } },
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: "Download season 1" }));
    const subtitles = await screen.findByLabelText<HTMLSelectElement>("Subtitles");
    // Not before the server has said.
    const go = screen.getByRole("button", { name: /^Download 2 episodes/ });
    await vi.waitFor(() => expect(go.hasAttribute("disabled")).toBe(false));
    return { user, sent, subtitles, go, shown: () => subtitles.selectedOptions[0]!.textContent };
  }

  test("shows a later episode's usual subtitles where the first has none, and Off turns them all off", async () => {
    const { user, sent, subtitles, go, shown } = await choosingSeason({
      language: "eng",
      forced: false,
      burned: false,
    });
    expect(shown()).toBe("English");
    const asked = sent.find((s) => s.route === "GET /api/v1/conversions/usual")!;
    expect(Object.fromEntries(asked.url.searchParams)).toEqual({
      works: "e1,e2",
      size: "1080p",
    });
    await user.selectOptions(subtitles, "Off");
    await user.click(go);
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({
        works: ["e1", "e2"],
        subtitles: [],
      }),
    );
  });

  test("names a later episode's own subtitles, not others of its language the first has", async () => {
    const simplified = { download_subtitles: [{ language: "zh-Hans", burned: false }] };
    const { shown } = await choosingSeason({ language: "zh-Hant", forced: false, burned: false }, simplified);
    expect(shown()).toBe("Traditional Chinese");
  });

  test("means Off where it says so because the server couldn't say", async () => {
    const { user, sent, go, shown } = await choosingSeason("failed");
    expect(shown()).toBe("Off");
    await user.click(go);
    const asked = () => sent.find((s) => s.route === "POST /api/v1/conversions");
    await vi.waitFor(() => expect(asked()?.body).toMatchObject({ subtitles: [] }));
  });

  test("says Off where no episode's download would have subtitles", async () => {
    expect((await choosingSeason(null)).shown()).toBe("Off");
  });

  test.each([
    ["is cleared on the server once the new one is asked for", false],
    ["isn't, and that's said, where a switch of profile went ahead first", true],
  ])("one the browser cleared here %s", async (_, switched) => {
    const keeps = vi.spyOn(thisDevice, "useKeeps").mockReturnValue({ keeps: true, why: null });
    onTestFinished(() => keeps.mockRestore());
    let answer = (): void => undefined;
    const asked = new Promise<void>((done) => (answer = done));
    const sent = signedIn([download("x1", deviceId(), "on_device", { work: "e1" })], {
      ...seasonRoutes,
      "POST /api/v1/conversions": async () => {
        await asked;
        return { status: 200, body: { downloads: [] } };
      },
      "DELETE /api/v1/conversions/x1": () => ({ status: 204 }),
    });
    const changes = () => sent.map((s) => s.route).filter((r) => /^(POST|DELETE) \/api\/v1\/conversions/.test(r));
    const user = userEvent.setup();
    const { client } = start("/works/s1/season-1");
    await screen.findByRole("button", { name: /^Download season 1/ });
    // Nothing is kept here: the browser cleared it.
    await act(() => readHere(me.profile.id, me.account.id));
    await user.click(await screen.findByRole("button", { name: /^Download season 1/ }));
    const choose = await screen.findByRole("group", { name: "Download season 1" });
    const go = within(choose).getByRole<HTMLButtonElement>("button", { name: /^Download/ });
    await vi.waitFor(() => expect(go.disabled).toBe(false));
    await user.click(go);
    await vi.waitFor(() => expect(changes()).toEqual(["POST /api/v1/conversions"]));
    if (switched) act(() => nowWatching(client, kid as Parameters<typeof nowWatching>[1]));
    answer();
    if (switched) await vi.waitFor(() => expect(isDropped()).toBe(true));
    else await vi.waitFor(() => expect(changes()).toHaveLength(2));
    await settled(client);
    expect(changes().slice(1)).toEqual(switched ? [] : ["DELETE /api/v1/conversions/x1"]);
    expect(isDropped()).toBe(switched);
  });

  test("removing a season here never shows the chooser on the way", async () => {
    const mine = ["e1", "e2"].map((work, i) => download(`k${i}`, deviceId(), "on_device", { work }));
    storeKept(...mine.map((d) => keptDownload({ id: d.id, work: d.work })));
    let there = mine;
    // The devices, asked again as the list is, answer after it.
    let answer = () => {};
    const late = new Promise<void>((resolve) => (answer = resolve));
    const devices = { status: 200, body: { devices: twins, may_send: true, may_manage: false, chosen: [] } };
    signedIn([], {
      ...seasonRoutes,
      "GET /api/v1/devices": async () => {
        if (there.length < mine.length) await late;
        return devices;
      },
      "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: there, others: [] } }),
      ...Object.fromEntries(
        mine.map((d) => [
          `DELETE /api/v1/conversions/${d.id}`,
          () => {
            there = there.filter((x) => x.id !== d.id);
            return { status: 204 };
          },
        ]),
      ),
    });
    await readHere(me.profile.id, me.account.id);
    const user = userEvent.setup();
    start("/works/s1/season-1");
    const control = await screen.findByRole("button", { name: /^Season 1 downloaded/ });
    await user.click(control);
    await user.click(await screen.findByRole("button", { name: "Remove season 1 from this device" }));
    await user.click(await screen.findByRole("button", { name: "Remove 2 downloads" }));
    // None of it is here now, and the menu has closed.
    await screen.findByRole("button", { name: /^Download season/i, hidden: true });
    expect(screen.queryByRole("group", { name: /^Download/, hidden: true })).toBeNull();
    answer();
    expect(screen.queryByRole("dialog")).toBeNull();
    // Focus is back on the control, not lost with what was removed.
    await vi.waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Download season/i })),
    );
  });
});

describe("at a plain http:// address", () => {
  beforeEach(() => vi.stubGlobal("isSecureContext", false));
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    forgetShellShown();
  });

  test("Download still sends to another device, and links to Bosh's address for this one", async () => {
    const sent = signedIn([download("x1", MAC, "on_device")], {
      "GET /api/v1/me": () => ({
        status: 200,
        body: {
          ...me,
          profile: { ...me.profile, downloads: true },
          server: { address: "https://bosh.example.com", local: "http://192.168.1.10:2674" },
        },
      }),
      "POST /api/v1/conversions": () => ({ status: 200, body: { downloads: [] } }),
    });
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "On Mac: Tenet" }));
    await user.click(await screen.findByRole("button", { name: "Download to another device" }));
    const choose = await screen.findByRole("group", { name: "Download Tenet" });
    expect(within(choose).getByText(/Downloads to this device need Bosh’s address\./)).toBeTruthy();
    const link = within(choose).getByRole("link", { name: "Open this page at bosh.example.com" }) as HTMLAnchorElement;
    expect(link.href.startsWith("https://bosh.example.com/")).toBe(true);
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    await user.click(within(choose).getByRole("button", { name: "Download" }));
    await vi.waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/conversions")?.body).toMatchObject({ device: IPHONE }),
    );
  });
});
