// Live TV's dialogs that edit (DESIGN.md#saving-in-a-dialog): Save waits for
// a change, and a guide's opens on where it comes from now.
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { setTvMode } from "../shell/tv";
import { DROPPED, kid, me, serve, settled, start, twoTabs, type Route } from "../testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.settings(), pages.live()]);

const connection = (integration: string, name: string, more: Record<string, unknown> = {}) => ({
  id: "c1",
  integration,
  name,
  roles: [],
  config: {},
  secrets_set: [],
  secret_endings: {},
  health: { state: "online" },
  ...more,
});

const provider = {
  id: "c1",
  name: "Northwind IPTV",
  integration: "m3u",
  tuner: false,
  position: 1,
  connection_limit: 2,
  own_limit: null,
  in_use: [],
  reserve: 0,
  sort_groups: false,
  refresh_hours: 24,
  large: false,
  choosing: false,
  new_groups: 0,
  subscription: "active",
  expires: null,
  refreshed: Date.UTC(2026, 10, 27, 4, 30),
  refresh_error: null,
  channels: 412,
  groups: 18,
};

const guide = {
  id: "c1",
  name: "Sample guide",
  integration: "xmltv",
  position: 0,
  refreshed: Date.UTC(2026, 10, 27, 4, 30),
  refresh_error: null,
  channels: 8,
  used_by: 8,
};

const group = {
  id: "g1",
  name: "News",
  region: null,
  renamed: false,
  hidden: false,
  is_new: false,
  start_here: false,
  channels: 12,
  providers: ["c1"],
  admin_position: null,
};

const rule = {
  id: "r1",
  profile: "p",
  profile_name: "Sam",
  library: "lib-tv",
  movie: false,
  kind: "series",
  title: "Silo",
  channel: null,
  channel_name: null,
  padding_before: 0,
  padding_after: 0,
  keep: "all",
  keep_latest: null,
  priority: "normal",
  created: 0,
  next: null,
};

function signedIn(routes: Record<string, Route> = {}) {
  const items =
    (...items: unknown[]) =>
    () => ({ status: 200, body: { items } });
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": items({ id: "lib-tv", name: "TV Shows", kind: "shows", hidden: false }),
    "GET /api/v1/server/settings": () => ({ status: 200, body: { name: "Bosh", country: "GB", language: "en" } }),
    "GET /api/v1/connections": items(),
    "GET /api/v1/live/providers": items(provider),
    "GET /api/v1/live/guides": items(guide),
    "GET /api/v1/live/admin/groups": items(group),
    "GET /api/v1/live/groups": () => ({
      status: 200,
      body: { favorites: 0, recent: 0, items: [{ ...group, pinned: false }] },
    }),
    "GET /api/v1/live/rules": items(rule),
    "GET /api/v1/live/schedule": items(),
    "GET /api/v1/live/settings": () => ({
      status: 200,
      body: { days_ahead: 7, buffer_minutes: 5, buffer_megabytes: 4096, jellyfin_channels: "all" },
    }),
    ...routes,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  setTvMode(false);
  forgetShellShown();
});

const off = (button: HTMLElement) => button.getAttribute("aria-disabled") === "true";

test("Save waits for a change to a provider, a group's name and a recording rule", async () => {
  const sent = signedIn();
  start("/settings/live-tv/providers");
  await userEvent.click(await screen.findByRole("button", { name: /^Edit/ }));
  let dialog = await screen.findByRole("dialog", { name: "Northwind IPTV" });
  let save = within(dialog).getByRole("button", { name: "Save" });
  expect(off(save)).toBe(true);
  await userEvent.type(within(dialog).getByLabelText("Name"), " 2");
  expect(off(save)).toBe(false);
  cleanup();

  start("/settings/live-tv/groups");
  await userEvent.click(await screen.findByRole("button", { name: "Rename News" }));
  dialog = await screen.findByRole("dialog");
  save = within(dialog).getByRole("button", { name: "Rename" });
  expect(off(save)).toBe(true);
  await userEvent.type(within(dialog).getByRole("textbox"), " today");
  expect(off(save)).toBe(false);
  cleanup();

  start("/live/recordings/rules");
  await userEvent.click(await screen.findByRole("button", { name: /Silo/ }));
  dialog = await screen.findByRole("dialog", { name: "Recording rule" });
  save = within(dialog).getByRole("button", { name: "Save" });
  expect(off(save)).toBe(true);
  await userEvent.click(save);
  await userEvent.click(within(dialog).getByRole("radio", { name: "High" }));
  expect(off(save)).toBe(false);
  expect(sent.filter((s) => !s.route.startsWith("GET"))).toEqual([]);
});

test("a playlist with no limit set yet can be saved with the one shown, and a number typed is a change", async () => {
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({
      status: 200,
      body: { items: [{ ...provider, connection_limit: null }] },
    }),
    "PATCH /api/v1/live/providers/c1": () => ({ status: 200, body: provider }),
  });
  start("/settings/live-tv/providers");
  await userEvent.click(await screen.findByRole("button", { name: /^Edit/ }));
  const dialog = await screen.findByRole("dialog", { name: "Northwind IPTV" });
  const save = within(dialog).getByRole("button", { name: "Save" });
  expect(off(save)).toBe(false);
  // It's no change of the person's, so backing out doesn't ask.
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await userEvent.click(screen.getByRole("button", { name: /^Edit/ }));
  const again = await screen.findByRole("dialog", { name: "Northwind IPTV" });
  await userEvent.click(within(again).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent.filter((s) => s.route.startsWith("PATCH")).map((s) => s.body)).toEqual([{ connection_limit: 2 }]);
  cleanup();

  signedIn();
  start("/settings/live-tv/providers");
  await userEvent.click(await screen.findByRole("button", { name: /^Edit/ }));
  const set = await screen.findByRole("dialog", { name: "Northwind IPTV" });
  expect(off(within(set).getByRole("button", { name: "Save" }))).toBe(true);
  await userEvent.type(within(set).getAllByRole("spinbutton")[0]!, "4");
  expect(off(within(set).getByRole("button", { name: "Save" }))).toBe(false);
});

test("a provider's limits are sent only where they were changed, so another administrator's change stays", async () => {
  const playlist = { ...provider, connection_limit: 6, reserve: 4 };
  const saved = async (from: object, change: (dialog: HTMLElement) => Promise<void>) => {
    const sent = signedIn({
      "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [from] } }),
      "PATCH /api/v1/live/providers/c1": () => ({ status: 200, body: from }),
    });
    start("/settings/live-tv/providers");
    await userEvent.click(await screen.findByRole("button", { name: /^Edit/ }));
    const dialog = await screen.findByRole("dialog", { name: "Northwind IPTV" });
    await change(dialog);
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    cleanup();
    return sent.filter((s) => s.route.startsWith("PATCH")).map((s) => s.body);
  };
  const retype = async (box: HTMLElement, to: string) => {
    await userEvent.clear(box);
    await userEvent.type(box, to);
  };
  const boxes = (dialog: HTMLElement) => within(dialog).getAllByRole("spinbutton");
  expect(
    await saved(playlist, (dialog) => userEvent.selectOptions(within(dialog).getByRole("combobox"), "12")),
  ).toEqual([{ refresh_hours: 12 }]);
  expect(await saved(playlist, (dialog) => retype(boxes(dialog)[1]!, "2"))).toEqual([{ reserve: 2 }]);
  expect(await saved(playlist, (dialog) => retype(boxes(dialog)[0]!, "8"))).toEqual([{ connection_limit: 8 }]);
  // The number kept for home is held under the limit it's saved with, as it's shown.
  expect(await saved(playlist, (dialog) => retype(boxes(dialog)[0]!, "3"))).toEqual([
    { connection_limit: 3, reserve: 2 },
  ]);
  // The provider's own limit, taken up again after one was typed, isn't a change.
  const account = { ...provider, integration: "xtream", connection_limit: null, reserve: 1 };
  expect(
    await saved(account, async (dialog) => {
      const own = within(dialog).getByRole("checkbox");
      await userEvent.click(own);
      await retype(boxes(dialog)[0]!, "5");
      await userEvent.click(own);
      expect(off(within(dialog).getByRole("button", { name: "Save" }))).toBe(true);
      await userEvent.selectOptions(within(dialog).getByRole("combobox"), "12");
    }),
  ).toEqual([{ refresh_hours: 12 }]);
});

test("a remote goes through a recording rule's choices row by row, none passed under its buttons", async () => {
  setTvMode(true);
  signedIn();
  start("/live/recordings/rules");
  await userEvent.click(await screen.findByRole("button", { name: /Silo/ }));
  const dialog = await screen.findByRole("dialog", { name: "Recording rule" });
  // Drawn one above another, with the buttons in view over the last of them.
  const controls = [...dialog.querySelectorAll<HTMLElement>("input, select, button")];
  const foot = within(dialog).getByRole("button", { name: "Save" }).parentElement!;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const n = controls.indexOf(this);
    if (n < 0) return new DOMRect();
    if (!foot.contains(this)) return new DOMRect(0, n * 60, 100, 40);
    return new DOMRect([...foot.children].indexOf(this) * 120, (controls.length - 6) * 60, 100, 40);
  });
  const high = within(dialog).getByRole("radio", { name: "High" });
  high.focus();
  fireEvent.keyDown(high, { key: "ArrowDown" });
  const library = within(dialog).getByRole("combobox", { name: /^Goes into/ });
  expect(document.activeElement).toBe(library);
  fireEvent.keyDown(library, { key: "ArrowDown" });
  expect(foot.contains(document.activeElement)).toBe(true);
});

test("a guide's dialog opened before its connection loads waits, then shows the file it comes from", async () => {
  let loaded: () => void = () => undefined;
  const sent = signedIn({
    "GET /api/v1/connections": async () => {
      await new Promise<void>((done) => (loaded = done));
      return {
        status: 200,
        body: { items: [connection("xmltv", "Sample guide", { config: { file: "/guides/guide.xml" } })] },
      };
    },
  });
  start("/settings/live-tv/guides");
  await userEvent.click(await screen.findByRole("button", { name: /^Edit/ }));
  const dialog = await screen.findByRole("dialog", { name: "Sample guide" });
  // Neither source is offered as its own till it's known, and Enter saves nothing.
  expect(within(dialog).queryByLabelText("Address")).toBeNull();
  await userEvent.type(within(dialog).getByLabelText(/^Name/), "x{Enter}");
  expect(off(within(dialog).getByRole("button", { name: "Save" }))).toBe(true);
  await userEvent.type(within(dialog).getByLabelText(/^Name/), "{Backspace}");
  loaded();
  const file = await within(dialog).findByLabelText<HTMLInputElement>(/^File/);
  expect(file.value).toBe("/guides/guide.xml");
  // Arriving isn't a change.
  expect(off(within(dialog).getByRole("button", { name: "Save" }))).toBe(true);
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent.filter((s) => !s.route.startsWith("GET"))).toEqual([]);
});

describe("a provider saved as another tab switches profile between its two requests", () => {
  const RENAME = "PATCH /api/v1/connections/c1";
  const LIMITS = "PATCH /api/v1/live/providers/c1";
  const edit = async (change: (dialog: HTMLElement) => Promise<void>) => {
    signedIn({
      // With a limit of its own set: one that isn't yet is saved with any change.
      "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [{ ...provider, connection_limit: 2 }] } }),
      // Answered once the page shows it's saving, as a server is.
      [RENAME]: async () => {
        await screen.findByRole("button", { name: "Saving…" });
        return { status: 200, body: {} };
      },
      [LIMITS]: () => ({ status: 200, body: provider }),
    });
    const tabs = twoTabs();
    const { client } = start("/settings/live-tv/providers");
    await userEvent.click(await screen.findByRole("button", { name: /^Edit/ }));
    const dialog = await screen.findByRole("dialog", { name: "Northwind IPTV" });
    await userEvent.type(within(dialog).getByLabelText("Name"), " 2");
    await change(dialog);
    tabs.switchAfter(RENAME, client);
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await screen.findByRole("button", { name: `User menu for ${kid.profile.name}` });
    await settled(client);
    return tabs.done;
  };

  test("says the rest wasn't saved", async () => {
    const done = await edit((dialog) =>
      userEvent.selectOptions(within(dialog).getByRole("combobox"), within(dialog).getAllByRole("option").at(-1)!),
    );
    expect(await screen.findByText(DROPPED)).toBeTruthy();
    expect(done).toEqual([`Sam: ${RENAME}`]);
  });

  test("says nothing when only its name was changed, which was saved", async () => {
    expect(await edit(async () => {})).toEqual([`Sam: ${RENAME}`]);
    expect(screen.queryByText(DROPPED)).toBeNull();
  });
});
