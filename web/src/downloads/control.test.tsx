import { cleanup, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, test, vi } from "vitest";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, start, type Handler, type Route } from "../testing";
import { askAgain, forgetCollecting, readHere, type Here } from "./collector";
import { controlWords, downloadsOf, goneOf, menuTitle, seasonShares, seasonWords } from "./Control";
import { seen, type Download, type AccountDevice } from "./data";
import { deviceId } from "../profile";
import { forgetStored, keptDownload, storeKept } from "./testing";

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

beforeEach(() => localStorage.clear());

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
    expect(controlWords(of.slice(0, 1), twins, null)?.words.label).toBe("Download failed");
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

  it("asks again for what failed or the browser cleared here, never another device's or one still coming", () => {
    const list = [
      download("cleared", deviceId(), "on_device", { work: "e1" }),
      download("failed", IPAD, "failed", { work: "e1" }),
      download("theirs", IPAD, "on_device", { work: "e2" }),
      download("coming", deviceId(), "queued", { work: "e2" }),
      download("elsewhere", deviceId(), "failed", { work: "e9" }),
    ];
    const ids = (here: Here) => goneOf(list, ["e1", "e2"], here).map((d) => d.id);
    expect(ids({ ...nothingHere, read: true })).toEqual(["cleared", "failed"]);
    // Not read yet, nothing is known to be cleared.
    expect(ids({ ...nothingHere, read: false })).toEqual(["failed"]);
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
      audio_tracks: [{ id: 1, codec: "aac", language: "en", channels: 2, title: null, default: true }],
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
          },
        ],
      },
    ],
    downloads: [{ size: "original", copy: "c1", kbps: 9_692 }, ...tenet.downloads],
  };

  test("offers the original where the copy's video can be copied, sized by its bitrate, never suggested", async () => {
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
            { id: 1, codec: "aac", language: "de", channels: 2, title: null, default: true },
            { id: 2, codec: "aac", language: "en", channels: 2, title: null, default: false },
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

  test("picture subtitles picked on the original stay though the next size's copy has none, and leave a way back to it", async () => {
    const works = {
      ...withOriginal,
      copies: [{ ...copy, id: "c4k", width: 3840, height: 2160 }, withOriginal.copies[0]!],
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
    };
    const { user, choose, asked } = await choosingOf(works);
    const original = await within(choose).findByRole<HTMLInputElement>("radio", { name: /^Original/ });
    await user.click(original);
    await user.selectOptions(within(choose).getByLabelText("Audio"), "ja");
    expect(original.checked).toBe(true);
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "fr");
    expect(await asked()).toMatchObject({ copy: "c1", size: "1080p", audio: "ja", subtitles: ["fr"] });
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
    // Of the copy that has it, which the server wouldn't take for the size.
    expect(body).toMatchObject({ copy: "c1", size: "1080p", audio: "ja" });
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
    },
  }),
  "GET /api/v1/shows/s1/seasons/1": () => ({
    status: 200,
    body: { id: "season-1", show: "s1", number: 1, title: "Season 1", episodes: [ep("e1", 1), ep("e2", 2)] },
  }),
};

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
    // Another device's share has no trash can: removing a season is this device's.
    expect(within(ipad).queryByRole("button", { name: /^Remove/ })).toBeNull();
  });

  test("the audio picked on the original moves to a size whose copy has it, the server choosing the copies", async () => {
    const copy = tenet.copies[0]!;
    const english = copy.audio_tracks[0]!;
    // The first episode: a small copy with English alone makes 720p; Japanese comes with pictures.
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
      downloads: [
        { size: "original", copy: "c1", kbps: 9_692 },
        { size: "1080p", copy: "c1", kbps: 8_192 },
        { size: "720p", copy: "small", kbps: 4_192 },
      ],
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
    // Suggested for a phone: 720p.
    await user.selectOptions(within(choose).getByLabelText("For"), IPHONE);
    expect(within(choose).getByRole("radio", { name: /^720p ?Suggested/ })).toBeTruthy();
    await user.click(within(choose).getByRole("radio", { name: /^Original/ }));
    await user.selectOptions(within(choose).getByLabelText("Audio"), "ja");
    expect(within(choose).getByRole<HTMLInputElement>("radio", { name: /^1080p/ }).checked).toBe(true);
    expect(within(choose).getByLabelText<HTMLSelectElement>("Audio").value).toBe("ja");
    await user.click(within(choose).getByRole("button", { name: /^Download 2/ }));
    await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/conversions")).toBe(true));
    const body = sent.find((s) => s.route === "POST /api/v1/conversions")!.body as Record<string, unknown>;
    expect(body).toMatchObject({ works: ["e1", "e2"], size: "1080p", audio: "ja" });
    expect("copy" in body).toBe(false);
  });

  // Japanese and French pictures picked at Original; 720p suggested. What the copies that make the sizes have of the two.
  test.each([
    ["the size suggested, where its copy has both", ["", "both", ""], "720p", "ja", "fr"],
    [
      "else the largest whose copy has both, over the one suggested with the audio alone",
      ["both", "ja", "both"],
      "1080p",
      "ja",
      "fr",
    ],
    ["else one with the audio, over one with the subtitles", ["fr", "fr", "ja"], "540p", "ja", ""],
    ["else one with the subtitles", ["", "", "fr"], "540p", "en", "fr"],
    ["else the size suggested", ["", "", ""], "720p", "en", ""],
  ])("audio and picture subtitles picked on the original move to %s", async (_, has, size, audio, subtitles) => {
    const copy = tenet.copies[0]!;
    const english = copy.audio_tracks[0]!;
    const having = (id: string, what: string) => ({
      ...copy,
      id,
      audio_tracks: ["both", "ja"].includes(what)
        ? [english, { ...english, id: 2, language: "ja", default: false }]
        : [english],
      download_subtitles: ["both", "fr"].includes(what) ? [{ language: "fr", burned: true }] : [],
    });
    const rungs = ["1080p", "720p", "540p"];
    const first = {
      ...tenet,
      id: "e1",
      copies: [{ ...having("c0", "both"), original_kbps: 9_500 }, ...rungs.map((rung, i) => having(rung, has[i]!))],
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
    await user.selectOptions(within(choose).getByLabelText("Audio"), "ja");
    expect(original.checked).toBe(true);
    await user.selectOptions(within(choose).getByLabelText("Subtitles"), "fr");
    const value = (label: string) => within(choose).getByLabelText<HTMLSelectElement>(label).value;
    expect(choose.querySelector<HTMLInputElement>("input:checked")!.value).toBe(size);
    expect([value("Audio"), value("Subtitles")]).toEqual([audio, subtitles]);
  });

  const failed = (id: string, on: string, work: string) =>
    download(id, on, "failed", { work, copy: `c-${work}`, error: "conversion" });
  const refusal = { status: 409, body: { code: "full", message: "There's no room." } };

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
    expect(control.textContent).toBe("Download failed");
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

  test("Download the other N clears this profile's failed ones it replaces, once the server has taken them", async () => {
    const there = [download("x1", IPAD, "on_device", { work: "e1" }), failed("x2", IPAD, "e2")];
    let answer = refusal as { status: number; body: unknown };
    const sent = signedIn(there, {
      ...seasonRoutes,
      "POST /api/v1/conversions": () => answer,
      "DELETE /api/v1/conversions/x2": () => ({ status: 204 }),
    });
    const user = userEvent.setup();
    start("/works/s1/season-1");
    await user.click(await screen.findByRole("button", { name: /^1 of 2 on iPad/ }));
    const other = () => screen.getByRole("button", { name: /^Download the other 1/ });
    await user.click(other());
    await screen.findByText("There's no room.");
    expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
    answer = { status: 200, body: { downloads: [] } };
    await user.click(other());
    await vi.waitFor(() =>
      expect(sent.filter((s) => s.route.startsWith("DELETE")).map((s) => s.route)).toEqual([
        "DELETE /api/v1/conversions/x2",
      ]),
    );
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
    expect(Object.fromEntries(asked.url.searchParams)).toEqual({ works: "e1,e2", size: "1080p" });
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
