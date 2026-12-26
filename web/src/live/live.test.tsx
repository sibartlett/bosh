import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import type { QueryClient } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetShellShown } from "../shell/Shell";
import { LOOK_EVERY } from "../shell/liveEntry";
import {
  at,
  DROPPED,
  me,
  noConnection,
  serve,
  start,
  twoTabs,
  UNREACHABLE,
  type Handler,
  type Route,
} from "../testing";
import { limitsServer } from "../limits/testing";
import { move, progress, run } from "../movingIn/testing";
import { everyPage, knownTrouble } from "./data";
import { pages } from "../ahead";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.settings(), pages.live(), pages.account()]);

const member = { account: { id: "a", name: "Sam" }, profile: { id: "p", name: "Sam", role: "member" } };

const provider = (more: Record<string, unknown> = {}) => ({
  id: "c-north",
  name: "Northwind IPTV",
  integration: "xtream",
  tuner: false,
  position: 1,
  connection_limit: null,
  own_limit: 2,
  in_use: [],
  reserve: 0,
  sort_groups: false,
  refresh_hours: 24,
  large: false,
  choosing: false,
  new_groups: 0,
  subscription: "active",
  expires: Date.UTC(2027, 2, 3),
  refreshed: Date.UTC(2026, 10, 27, 4, 30),
  refresh_error: null,
  channels: 412,
  groups: 18,
  ...more,
});

const connection = (id: string, integration: string, name: string, more: Record<string, unknown> = {}) => ({
  id,
  integration,
  name,
  roles: [],
  config: {},
  secrets_set: [],
  secret_endings: {},
  health: { state: "online" },
  ...more,
});

const group = (id: string, name: string, more: Record<string, unknown> = {}) => ({
  id,
  name,
  region: null,
  renamed: false,
  hidden: false,
  is_new: false,
  start_here: false,
  channels: 12,
  providers: ["c-north"],
  admin_position: null,
  ...more,
});

/** Signed in, with Live TV's routes stood in: what's given wins. */
function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/server/settings": () => ({ status: 200, body: { name: "Bosh", country: "GB", language: "en" } }),
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/guides": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/groups": () => ({ status: 200, body: { items: [] } }),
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
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  forgetShellShown();
});

/** Once the shell has its answer about the groups, and has drawn it. */
async function groupsAnswered(client: QueryClient) {
  await waitFor(() => {
    const state = client.getQueryState(["live", "groups"]);
    expect(state?.status !== "pending" && state?.fetchStatus === "idle").toBe(true);
  });
  await act(() => new Promise((done) => setTimeout(done, 0)));
}

/** The primary destinations available on phones. */
function phoneNav() {
  return within(screen.getByRole("navigation", { name: "Main navigation on phones" }));
}

const lineup = {
  status: 200,
  body: {
    favorites: 0,
    recent: 0,
    items: [{ id: "g-news", name: "News", region: null, channels: 14, pinned: false, start_here: false }],
  },
};

test("without a provider, an administrator sets Live TV up from Settings, with no sidebar entry", async () => {
  signedIn();
  const { client } = start("/settings");
  const area = await screen.findByRole("link", { name: "Live TV" });
  expect(area.getAttribute("href")).toBe("/settings/live-tv");
  await groupsAnswered(client);
  expect(
    within(screen.getByRole("navigation", { name: "Main navigation" })).queryByRole("link", { name: "Live TV" }),
  ).toBeNull();
  expect(phoneNav().queryByRole("link", { name: "Live TV" })).toBeNull();
  await userEvent.click(area);
  expect(await screen.findByRole("link", { name: "Add a provider" })).toBeTruthy();
});

test("an administrator who opens /live without a provider is taken to set Live TV up", async () => {
  signedIn();
  start("/live");
  expect(await screen.findByRole("heading", { name: "Set up Live TV" })).toBeTruthy();
  expect(at.current).toBe("/settings/live-tv");
  expect(screen.getAllByRole("link", { name: "Add a provider" }).length).toBeGreaterThan(0);
});

test("a server without Live TV has no sidebar entry, for an administrator too", async () => {
  signedIn({
    "GET /api/v1/live/groups": () => ({
      status: 503,
      body: { code: "unavailable", message: "The server has no Live TV." },
    }),
  });
  const { client } = start("/");
  await groupsAnswered(client);
  expect(
    within(await screen.findByRole("navigation", { name: "Main navigation" })).queryByRole("link", { name: "Live TV" }),
  ).toBeNull();
});

test("a member is told Live TV isn't set up yet, and has no sidebar entry", async () => {
  signedIn({}, member);
  const { client } = start("/live");
  expect(await screen.findByRole("heading", { name: "Live TV isn't set up yet" })).toBeTruthy();
  await groupsAnswered(client);
  expect(screen.queryByRole("link", { name: "Live TV" })).toBeNull();
});

test("with a lineup, Live TV is in the sidebar and the phones' tab bar, for administrators and members alike", async () => {
  for (const who of [me, member]) {
    signedIn({ "GET /api/v1/live/groups": () => lineup }, who);
    start("/");
    const nav = await screen.findByRole("navigation", { name: "Main navigation" });
    expect((await within(nav).findByRole("link", { name: "Live TV" })).getAttribute("href")).toBe("/live");
    expect(phoneNav().getByRole("link", { name: "Live TV" }).getAttribute("href")).toBe("/live");
    cleanup();
    forgetShellShown();
  }
});

test(
  "once a provider is added, Live TV comes into the sidebar when its lineup is read",
  async () => {
    let groups: ReturnType<Handler> = { status: 200, body: { favorites: 0, recent: 0, items: [] } };
    const sent = signedIn({
      "GET /api/v1/live/groups": () => groups,
      "POST /api/v1/live/providers/test": () => ({ status: 200, body: { facts: [] } }),
      "POST /api/v1/live/providers": () => ({ status: 201, body: { provider: provider(), facts: [] } }),
    });
    const { client } = start("/settings/live-tv/providers/new/xtream");
    await userEvent.type(await screen.findByLabelText("Server address"), "http://line.example.tv:8080");
    await userEvent.type(screen.getByLabelText("User name"), "sam");
    await userEvent.type(screen.getByLabelText("Password"), "secret");
    await userEvent.click(screen.getByRole("button", { name: "Test" }));
    const asked = () => sent.filter((r) => r.route === "GET /api/v1/live/groups").length;
    const before = asked();
    await userEvent.click(await screen.findByRole("button", { name: "Add" }));
    // Asked again on adding, before the job has read the lineup: still none.
    await waitFor(() => expect(asked()).toBeGreaterThan(before));
    await groupsAnswered(client);
    groups = lineup;
    const nav = screen.getByRole("navigation", { name: "Main navigation" });
    expect(await within(nav).findByRole("link", { name: "Live TV" }, { timeout: LOOK_EVERY + 3000 })).toBeTruthy();
  },
  LOOK_EVERY + 10_000,
);

test("an Xtream provider is tested, then added", async () => {
  let providers: unknown[] = [];
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: providers } }),
    "POST /api/v1/live/providers/test": () => ({
      status: 200,
      body: {
        facts: [
          { key: "live.subscription", values: { state: "active", expires: String(Date.UTC(2027, 2, 3)) } },
          { key: "live.connections", values: { limit: "2" } },
          { key: "live.lineup", values: { channels: "412", groups: "18" } },
        ],
      },
    }),
    "POST /api/v1/live/providers": () => {
      providers = [provider()];
      return { status: 200, body: { provider: provider(), facts: [] } };
    },
  });
  start("/settings/live-tv/providers/new/xtream");
  await userEvent.click(await screen.findByRole("button", { name: "Test" }));
  expect((await screen.findAllByText("Needed.")).length).toBe(3);
  await userEvent.type(screen.getByLabelText("Server address"), "http://line.example.tv:8080");
  await userEvent.type(screen.getByLabelText("User name"), "sam");
  await userEvent.type(screen.getByLabelText("Password"), "secret");
  await userEvent.click(screen.getByRole("button", { name: "Test" }));
  expect(await screen.findByText(/2 connections · 412 channels in 18 groups/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Add" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/live/providers").map((s) => s.body)).toEqual([
      {
        integration: "xtream",
        name: null,
        settings: { server: "http://line.example.tv:8080", username: "sam", password: "secret" },
      },
    ]),
  );
  expect(await screen.findByText(/Added Northwind IPTV\./)).toBeTruthy();
  expect(await screen.findByRole("heading", { name: "Northwind IPTV" })).toBeTruthy();
});

test("the pause buffer is set under the providers, with what it costs on disk", async () => {
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "PUT /api/v1/live/settings": (body) => ({
      status: 200,
      body: { days_ahead: 7, buffer_megabytes: 4096, jellyfin_channels: "all", ...(body as object) },
    }),
  });
  start("/settings/live-tv");
  const minutes = await screen.findByRole("spinbutton", { name: "Pause buffer, in minutes" });
  expect(minutes).toHaveProperty("value", "5");
  expect(screen.getByText(/about 225 MB in HD/)).toBeTruthy();
  await userEvent.click(
    within(screen.getByRole("region", { name: "Watching and recording" })).getByRole("button", { name: /More/ }),
  );
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/settings").map((s) => s.body)).toEqual([
      { buffer_minutes: 6 },
    ]),
  );
});

test("a provider's card says its connections in use, against its limit, and who holds each", async () => {
  signedIn({
    "GET /api/v1/live/providers": () => ({
      status: 200,
      body: {
        items: [
          provider({
            own_limit: 3,
            in_use: [
              { channel: "Seven", holder: "viewers", viewers: ["Simon", "Ana"] },
              { channel: "Sky News", holder: "recording", viewers: [] },
            ],
          }),
        ],
      },
    }),
  });
  start("/settings/live-tv");
  const meter = await screen.findByRole("meter", { name: "Northwind IPTV's connections" });
  expect(meter.getAttribute("aria-valuenow")).toBe("2");
  expect(meter.getAttribute("aria-valuemax")).toBe("3");
  expect(screen.getByText("2 of 3 in use")).toBeTruthy();
  expect(screen.getByText("Seven: Simon and Ana · Sky News: recording")).toBeTruthy();
});

test("a large provider is chosen region by region before anything of it shows", async () => {
  const globe = provider({
    id: "c-globe",
    name: "Globe IPTV",
    large: true,
    choosing: true,
    channels: 25_312,
    groups: 2_048,
  });
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/providers/c-globe/choice": () => ({
      status: 200,
      body: {
        regions: [
          {
            region: "UK",
            channels: 900,
            groups: [
              { id: "uk-news", name: "UK| News", channels: 40, chosen: false, suggested: true },
              { id: "uk-adult", name: "UK| Adult", channels: 60, chosen: false, suggested: false },
            ],
          },
          {
            region: "US",
            channels: 1200,
            groups: [{ id: "us-sport", name: "US| Sport", channels: 120, chosen: false, suggested: false }],
          },
        ],
      },
    }),
    "PUT /api/v1/live/providers/c-globe/choice": () => ({ status: 204 }),
  });
  start("/settings/live-tv/providers/c-globe/choose");
  expect(await screen.findByRole("heading", { name: "Choose what to bring in" })).toBeTruthy();
  // The suggested start is chosen: this server's country, without its adult groups.
  expect(screen.getByText(/Bringing in 40 channels in 1 group\./)).toBeTruthy();
  const us = screen.getByRole("checkbox", { name: "All of United States" });
  await userEvent.click(us);
  expect(screen.getByText(/Bringing in 160 channels in 2 groups\./)).toBeTruthy();
  await userEvent.type(screen.getByLabelText("Find a region or group"), "adult");
  expect(await screen.findByText("UK| Adult")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Bring in 160 channels" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/providers/c-globe/choice").map((s) => s.body)).toEqual([
      { groups: ["uk-news", "us-sport"] },
    ]),
  );
});

test.each([
  [1, "1 new group to look over ·", "Look it over"],
  [3, "3 new groups to look over ·", "Look them over"],
])("a large provider's card says how many new groups there are to look over (%i)", async (n, words, look) => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, groups: 2_048, new_groups: n });
  signedIn({ "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }) });
  start("/settings/live-tv");
  // One another provider lists too may still show, so it isn't said to be hidden.
  const link = await screen.findByRole("link", { name: look });
  expect(link.parentElement!.textContent).toBe(`${words} ${look}`);
});

test("the button for new groups looked over counts them", async () => {
  let fresh = ["Kids", "Shopping"];
  signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "GET /api/v1/live/admin/groups": () => ({
      status: 200,
      body: { items: fresh.map((name) => group(`g-${name}`, name, { is_new: true })) },
    }),
  });
  const { client } = start("/settings/live-tv/groups");
  expect(await screen.findByRole("button", { name: "Mark them seen" })).toBeTruthy();
  fresh = ["Kids"];
  await act(() => client.invalidateQueries({ queryKey: ["live"] }));
  expect(await screen.findByRole("button", { name: "Mark it seen" })).toBeTruthy();
});

test("a large provider's card says where new groups will wait while there are none", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, groups: 2_048, new_groups: 0 });
  signedIn({ "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }) });
  start("/settings/live-tv");
  const line = await screen.findByText(/^Wait for you in Groups/);
  expect(line.textContent).toBe("Wait for you in Groups · it's a large lineup");
});

// A 25,000-channel lineup: a third hidden, every seventh without a guide.
const REGIONS = ["UK", "US", "DE", "FR", "ES"];
const CHANNELS = Array.from({ length: 25_000 }, (_, i) => ({
  id: `ch-${i}`,
  name: `Channel ${i}`,
  number: String(i + 1),
  group: `g-${i % 200}`,
  region: REGIONS[i % REGIONS.length],
  shown: i % 3 !== 0,
  hidden: i % 3 === 0,
  offline: i % 11 === 0,
  guide: i % 7 === 0 ? null : "c-north",
  guide_channel: i % 7 === 0 ? null : `chan${i}`,
  set: [],
  logo: false,
  apart: [],
  feeds: [
    {
      provider: "c-globe",
      feed_id: String(i),
      name: `UK| Channel ${i}`,
      quality: "HD",
      missing: false,
      pinned: "none",
    },
  ],
}));

function lineupRoute(): Handler {
  return (_, url) => {
    const q = url.searchParams;
    const base = CHANNELS.filter(
      (c) =>
        (!q.get("region") || c.region === q.get("region")) &&
        (!q.get("group") || c.group === q.get("group")) &&
        (!q.get("q") || c.name.toLowerCase().includes((q.get("q") ?? "").toLowerCase())),
    );
    const state = q.get("state");
    const list = base.filter(
      (c) =>
        !state ||
        (state === "shown" ? c.shown : state === "hidden" ? !c.shown : state === "no_guide" ? !c.guide : c.offline),
    );
    const from = Number(q.get("cursor") ?? 0);
    const limit = Number(q.get("limit") ?? 50);
    const items = list.slice(from, from + limit).map(({ region: _region, ...c }) => c);
    return {
      status: 200,
      body: {
        items,
        total: list.length,
        next: from + limit < list.length ? String(from + limit) : null,
        counts: {
          all: base.length,
          shown: base.filter((c) => c.shown).length,
          hidden: base.filter((c) => !c.shown).length,
          no_guide: base.filter((c) => !c.guide).length,
          offline: base.filter((c) => c.offline).length,
        },
      },
    };
  };
}

test("a 25,000-channel lineup opens on what's shown, pages, and hides everything matching but one", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, channels: 25_000, groups: 200 });
  const groups = Array.from({ length: 200 }, (_, i) =>
    group(`g-${i}`, `Group ${i}`, { region: REGIONS[i % REGIONS.length], providers: ["c-globe"] }),
  );
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "GET /api/v1/live/lineup": lineupRoute(),
    "POST /api/v1/live/lineup/bulk": () => ({ status: 200, body: { changed: 16_665 } }),
  });
  start("/settings/live-tv/channels");
  expect(await screen.findByText("Showing 1–50 of 16,666 matching")).toBeTruthy();
  // The counts are the filter's, never the page's.
  const states = screen.getByRole("group", { name: "Show" });
  expect(within(states).getByRole("radio", { name: /Shown/ })).toHaveProperty("checked", true);
  expect(within(states).getByText("25,000")).toBeTruthy();
  expect(within(states).getByText("8,334")).toBeTruthy();
  expect(screen.getAllByRole("listitem").filter((li) => li.classList.contains("live-row"))).toHaveLength(50);
  await userEvent.click(screen.getByRole("button", { name: "Page 2" }));
  expect(await screen.findByText("Showing 51–100 of 16,666 matching")).toBeTruthy();
  expect(sent.some((s) => s.route === "GET /api/v1/live/lineup")).toBe(true);
  await userEvent.click(screen.getByRole("checkbox", { name: "Choose this page" }));
  await userEvent.click(screen.getByRole("button", { name: "Choose all 16,666 matching" }));
  expect(screen.getByText("16,666 chosen, everything matching")).toBeTruthy();
  const first = screen.getByRole("checkbox", { name: "Choose Channel 76" });
  await userEvent.click(first);
  expect(screen.getByText("16,665 chosen, everything matching but 1")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Hide" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/live/lineup/bulk").map((s) => s.body)).toEqual([
      { all_matching: { state: "shown" }, except: ["ch-76"], hidden: true },
    ]),
  );
  expect((await screen.findAllByText(/Hid 16,665 channels\./)).length).toBeGreaterThan(0);
});

test("while another filter's channels come, the last stay dimmed and say so; a name is asked for once typed", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, channels: 25_000, groups: 200 });
  const groups = Array.from({ length: 200 }, (_, i) =>
    group(`g-${i}`, `Group ${i}`, { region: REGIONS[i % REGIONS.length], providers: ["c-globe"] }),
  );
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "GET /api/v1/live/lineup": lineupRoute(),
  });
  // France's answer is held until let go.
  const answer = globalThis.fetch;
  let letGo = () => {};
  const held = new Promise<void>((resolve) => (letGo = resolve));
  vi.stubGlobal("fetch", async (request: Request) => {
    if (new URL(request.url).searchParams.get("region") === "FR") await held;
    return answer(request);
  });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  start("/settings/live-tv/channels");
  expect(await screen.findByText("Showing 1–50 of 16,666 matching")).toBeTruthy();
  // The rows: dimmed, and inert, while the answer comes.
  const list = () =>
    screen
      .getAllByRole("listitem")
      .find((li) => li.classList.contains("live-row"))
      ?.closest("ul");
  expect(list()?.parentElement?.className).not.toContain("opacity-50");
  await user.click(screen.getByRole("button", { name: "Page 2" }));
  expect(await screen.findByText("Showing 51–100 of 16,666 matching")).toBeTruthy();

  await user.selectOptions(screen.getByLabelText("Region"), "FR");
  expect(await screen.findByText("Updating…")).toBeTruthy();
  expect(list()?.parentElement?.className, "the last channels stay, dimmed").toContain("opacity-50");
  expect(list()?.hasAttribute("inert"), "and aren't to act on").toBe(true);
  expect(list()?.closest("[aria-busy]")?.getAttribute("aria-busy")).toBe("true");
  expect(screen.getByRole("checkbox", { name: "Choose this page" })).toHaveProperty("disabled", true);
  expect(screen.queryByRole("button", { name: "Page 2" }), "another filter's pages aren't known yet").toBeNull();
  letGo();
  expect(await screen.findByText("Showing 1–50 of 3,333 matching")).toBeTruthy();
  expect(screen.queryByText("Updating…")).toBeNull();
  expect(list()?.parentElement?.className).not.toContain("opacity-50");
  expect(list()?.hasAttribute("inert")).toBe(false);
  const france = sent.filter((s) => s.route === "GET /api/v1/live/lineup" && s.url.searchParams.get("region") === "FR");
  expect(
    france.map((s) => s.url.searchParams.get("cursor")),
    "a new filter starts on page 1",
  ).toEqual([null]);

  // Typed, the list says it's updating at once, and asks once the typing stops.
  const asked = () => sent.filter((s) => s.route === "GET /api/v1/live/lineup" && s.url.searchParams.has("q"));
  await user.type(screen.getByLabelText("Name or number"), "Channel 1");
  expect(screen.getByText("Updating…")).toBeTruthy();
  expect(asked()).toHaveLength(0);
  await vi.advanceTimersByTimeAsync(300);
  await waitFor(() => expect(asked().map((s) => s.url.searchParams.get("q"))).toEqual(["Channel 1"]));
  expect(await screen.findByText(/^Showing 1–50 of [\d,]+ matching$/)).toBeTruthy();
  expect(screen.queryByText("Updating…")).toBeNull();
});

/** A select's options, as they read. */
const options = (of: HTMLElement) =>
  within(of)
    .getAllByRole("option")
    .map((o) => o.textContent);

test("a country written two ways is one row of a large provider's groups, and one region to filter by", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, channels: 25_000, groups: 200 });
  const groups = [
    group("g-can", "Sport", { region: "CAN", providers: ["c-globe"], channels: 5 }),
    group("g-ca", "News", { region: "CA", providers: ["c-globe"], channels: 7 }),
    group("g-uk", "General", { region: "UK", providers: ["c-globe"] }),
  ];
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "GET /api/v1/live/lineup": lineupRoute(),
    "POST /api/v1/live/admin/groups/bulk": () => ({ status: 200, body: { changed: 2 } }),
  });
  start("/settings/live-tv/channels");
  const region = await screen.findByLabelText("Region");
  // The filter shows before the groups are read, which name its regions.
  await waitFor(() =>
    expect(options(region)).toEqual(["Every region", "Canada (CA)", "United Kingdom (UK)", "No region"]),
  );
  await userEvent.selectOptions(region, "Canada (CA)");
  expect(options(screen.getByLabelText("Group"))).toEqual(["Every group", "Sport", "News"]);
  cleanup();

  start("/settings/live-tv/groups");
  const rows = await screen.findByRole("list", { name: /^Globe IPTV.s regions$/ });
  expect(within(rows).getAllByText("Canada")).toHaveLength(1);
  // Hidden together, however each is written.
  await userEvent.click(within(rows).getByRole("button", { name: "Hide every group in Canada" }));
  await waitFor(() => expect(sent.some((s) => JSON.stringify(s.body ?? "").includes('["g-can","g-ca"]'))).toBe(true));
});

test("groups with one name in a country's row have their tags wherever they're listed", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, channels: 25_000, groups: 200 });
  const listed: [id: string, name: string, region: string][] = [
    ["g-ca", "Sport", "CA"],
    ["g-can", "Sport", "CAN"],
    ["g-news", "News", "CAN"],
    ["g-uk", "Sport", "UK"],
  ];
  const groups = listed.map(([id, name, region]) =>
    group(id, name, { region, providers: ["c-globe"], channels: 5, start_here: region !== "UK" }),
  );
  signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "GET /api/v1/live/lineup": lineupRoute(),
    "GET /api/v1/live/providers/c-globe/choice": () => ({
      status: 200,
      body: {
        regions: [["CA", "CAN"], ["UK"]].map((tags) => ({
          region: tags[0],
          channels: 10,
          groups: listed
            .filter(([, , region]) => tags.includes(region))
            .map(([id, name, region]) => ({ id, name, region, channels: 5, chosen: true, suggested: false })),
        })),
      },
    }),
  });
  // The filter by group.
  start("/settings/live-tv/channels");
  await userEvent.selectOptions(await screen.findByLabelText("Region"), "Canada (CA)");
  const options = within(screen.getByLabelText("Group")).getAllByRole("option");
  expect(options.map((o) => o.textContent)).toEqual(["Every group", "Sport (CA)", "Sport (CAN)", "News"]);
  cleanup();

  // A large provider's groups, and where profiles start.
  start("/settings/live-tv/groups");
  const rows = await screen.findByRole("list", { name: /^Globe IPTV.s regions$/ });
  for (const country of ["Canada", "United Kingdom"])
    await userEvent.click(within(rows).getByRole("button", { name: new RegExp(`^${country}`) }));
  const switches = within(rows).getAllByRole("switch");
  expect(switches.map((s) => s.getAttribute("aria-label") ?? (s as HTMLInputElement).labels?.[0]?.textContent)).toEqual(
    ["Show Sport (CA)", "Show Sport (CAN)", "Show News", "Show Sport"],
  );
  const tags = (of: HTMLElement) => [...of.querySelectorAll("abbr")].map((tag) => tag.textContent);
  expect(tags(rows)).toEqual(["CA", "CAN"]);
  const starts = screen.getByRole("list", { name: "Start here" });
  expect([...starts.children].map((li) => li.textContent)).toEqual(["CASport", "CANSport", "News"]);
  cleanup();

  // What to bring in.
  start("/settings/live-tv/providers/c-globe/choose");
  await userEvent.click(await screen.findByRole("button", { name: /^Canada/ }));
  const boxes = screen.getAllByRole("checkbox").map((box) => (box as HTMLInputElement).labels?.[0]?.textContent);
  expect(boxes.filter((words) => /Sport|News/.test(words ?? ""))).toEqual([
    "CASport5 channels",
    "CANSport5 channels",
    "News5 channels",
  ]);
});

test("No region lists the channels whose group has no region, with those groups to choose from", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, channels: 25_000, groups: 200 });
  const groups = [
    group("g-uk", "General", { region: "UK", providers: ["c-globe"] }),
    group("g-local", "Local", { region: null, providers: ["c-globe"] }),
  ];
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "GET /api/v1/live/lineup": lineupRoute(),
  });
  start("/settings/live-tv/channels");
  const region = await screen.findByLabelText("Region");
  await waitFor(() => expect(options(region)).toEqual(["Every region", "United Kingdom (UK)", "No region"]));
  await userEvent.selectOptions(region, "No region");
  expect(options(screen.getByLabelText("Group"))).toEqual(["Every group", "Local"]);
  await waitFor(() => {
    const asked = sent.filter((s) => s.route === "GET /api/v1/live/lineup").at(-1)?.url;
    expect(asked?.searchParams.get("no_region")).toBe("true");
    expect(asked?.searchParams.has("region")).toBe(false);
  });
});

test("a region narrows the groups, and a channel is edited", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, channels: 25_000, groups: 200 });
  const groups = Array.from({ length: 10 }, (_, i) =>
    group(`g-${i}`, `Group ${i}`, { region: REGIONS[i % REGIONS.length], providers: ["c-globe"] }),
  );
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "GET /api/v1/live/lineup": lineupRoute(),
    "PATCH /api/v1/live/lineup/ch-1": () => ({ status: 200, body: CHANNELS[1] }),
  });
  start("/settings/live-tv/channels");
  const groupField = await screen.findByLabelText("Group");
  expect(groupField).toHaveProperty("disabled", true);
  await within(screen.getByLabelText("Region")).findByRole("option", { name: /US/ });
  await userEvent.selectOptions(screen.getByLabelText("Region"), "US");
  expect(groupField).toHaveProperty("disabled", false);
  expect(
    within(groupField)
      .getAllByRole("option")
      .map((o) => o.textContent),
  ).toEqual(["Every group", "Group 1", "Group 6"]);
  expect(await screen.findByText("Showing 1–50 of 3,333 matching")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Edit Channel 1" }));
  let dialog = await screen.findByRole("dialog", { name: "Channel 1" });
  // Unchanged, Cancel closes at once; changed, it asks first.
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog", { name: "Channel 1" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Edit Channel 1" }));
  dialog = await screen.findByRole("dialog", { name: "Channel 1" });
  await userEvent.type(within(dialog).getByLabelText("Name"), " HD");
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  const ask = await screen.findByRole("dialog", { name: "Discard changes?" });
  await userEvent.click(within(ask).getByRole("button", { name: "Discard changes" }));
  // A switch is a change too.
  await userEvent.click(screen.getByRole("button", { name: "Edit Channel 1" }));
  dialog = await screen.findByRole("dialog", { name: "Channel 1" });
  await userEvent.click(within(dialog).getByRole("switch", { name: /Hidden/ }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Discard changes?" })).getByRole("button", {
      name: "Keep editing",
    }),
  );
  await userEvent.click(within(dialog).getByRole("switch", { name: /Hidden/ }));
  const name = within(dialog).getByLabelText("Name");
  await userEvent.clear(name);
  await userEvent.type(name, "Metro One");
  await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/live/lineup/ch-1").map((s) => s.body)).toEqual([
      { name: "Metro One" },
    ]),
  );
});

test("an XMLTV guide is added by address, and the days kept ahead are saved", async () => {
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "POST /api/v1/connections": () => ({
      status: 200,
      body: { connection: connection("c-x", "xmltv", "My guide"), facts: [] },
    }),
    "PUT /api/v1/live/settings": (body) => ({ status: 200, body }),
  });
  start("/settings/live-tv/guides");
  await userEvent.click(await screen.findByRole("button", { name: "Add a guide" }));
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Add a guide" })).getByRole("button", { name: /XMLTV/ }),
  );
  const dialog = await screen.findByRole("dialog", { name: "Add an XMLTV guide" });
  await userEvent.type(within(dialog).getByLabelText(/^Name/), "x{Enter}");
  expect(await within(dialog).findByText("Needed.")).toBeTruthy();
  await userEvent.clear(within(dialog).getByLabelText(/^Name/));
  await userEvent.type(within(dialog).getByLabelText("Address"), "https://example.tv/guide.xml");
  await userEvent.click(within(dialog).getByRole("button", { name: "Add" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/connections").map((s) => s.body)).toEqual([
      { integration: "xmltv", name: null, settings: { address: "https://example.tv/guide.xml" } },
    ]),
  );
  const days = await screen.findByRole("spinbutton", { name: "Days" });
  expect(days).toHaveProperty("value", "7");
  await userEvent.click(screen.getByRole("button", { name: /More/ }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/settings").map((s) => s.body)).toEqual([{ days_ahead: 8 }]),
  );
});

test("Schedules Direct signs in, finds lineups by postal code, and adds one", async () => {
  let connections: unknown[] = [];
  let lineups: unknown[] = [];
  const sent = signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: connections } }),
    "POST /api/v1/connections": () => {
      connections = [connection("c-sd", "schedulesdirect", "Schedules Direct")];
      return { status: 200, body: { connection: connections[0], facts: [] } };
    },
    "GET /api/v1/connections/c-sd/schedules-direct": () => ({
      status: 200,
      body: { expires: "2027-08-01", lapsed: false, lineups, max_lineups: 4 },
    }),
    "GET /api/v1/connections/c-sd/schedules-direct/countries": () => ({
      status: 200,
      body: {
        items: [
          {
            code: "USA",
            name: "United States",
            region: "North America",
            one_postal_code: false,
            postal_code_example: "94110",
          },
          {
            code: "GBR",
            name: "United Kingdom",
            region: "Europe",
            one_postal_code: false,
            postal_code_example: "SW1A 1AA",
          },
        ],
      },
    }),
    "GET /api/v1/connections/c-sd/schedules-direct/headends": () => ({
      status: 200,
      body: {
        items: [
          {
            id: "h1",
            location: "San Francisco",
            transport: "Antenna",
            lineups: [{ id: "USA-OTA-94110", name: "Antenna, 94110" }],
          },
        ],
      },
    }),
    "PUT /api/v1/connections/c-sd/schedules-direct/lineups/USA-OTA-94110": () => {
      lineups = [{ id: "USA-OTA-94110", name: "Antenna, 94110", transport: "Antenna", location: "San Francisco" }];
      return { status: 200, body: { changes_remaining: 5 } };
    },
  });
  start("/settings/live-tv/guides/sd");
  await userEvent.type(await screen.findByLabelText("Schedules Direct user name"), "sam.b");
  await userEvent.type(screen.getByLabelText("Password"), "password1");
  await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/connections").map((s) => s.body)).toEqual([
      { integration: "schedulesdirect", name: null, settings: { username: "sam.b", password: "password1" } },
    ]),
  );
  // The server's country first, where Schedules Direct has it.
  const country = await screen.findByLabelText("Country");
  await waitFor(() => expect(country).toHaveProperty("value", "GBR"));
  await userEvent.selectOptions(country, "USA");
  await userEvent.type(screen.getByLabelText("Postal code"), "94110");
  await userEvent.click(screen.getByRole("button", { name: "Find lineups" }));
  await userEvent.click(await screen.findByRole("button", { name: "Add Antenna, 94110" }));
  expect(await screen.findByText("The account has 5 changes left today.")).toBeTruthy();
  expect(sent.some((s) => s.route === "GET /api/v1/connections/c-sd/schedules-direct/headends")).toBe(true);
  expect(await screen.findByText("On the account")).toBeTruthy();
});

test("Schedules Direct's stations are matched to every tuner's channels, once each, once the guide has them", async () => {
  const channel = (id: string, name: string, number: string, provider: string) => ({
    id,
    name,
    number,
    group: null,
    region: null,
    shown: true,
    hidden: false,
    offline: false,
    guide: null,
    guide_channel: null,
    set: [],
    logo: false,
    apart: [],
    feeds: [{ provider, feed_id: number, name, quality: "HD", missing: false, pinned: "none" }],
  });
  // ABC 7 comes in on both tuners, merged into one channel.
  const abc = channel("ch-abc", "WLS ABC 7", "7.1", "t-1");
  const byTuner: Record<string, unknown[]> = {
    "t-1": [abc, channel("ch-pbs", "WTTW", "11.1", "t-1")],
    "t-2": [abc, channel("ch-cbs", "WBBM", "2.1", "t-2")],
  };
  let read = 0;
  const sent = signedIn({
    "GET /api/v1/connections": () => ({
      status: 200,
      body: { items: [connection("c-sd", "schedulesdirect", "Schedules Direct")] },
    }),
    "GET /api/v1/connections/c-sd/schedules-direct": () => ({
      status: 200,
      body: { expires: "2027-08-01", lapsed: false, lineups: [], max_lineups: 4 },
    }),
    "GET /api/v1/connections/c-sd/schedules-direct/stations": () => ({
      status: 200,
      body: {
        items: [
          { id: "19651", call_sign: "WLSDT", name: "WLS", numbers: ["7.1"], affiliate: "ABC" },
          { id: "30415", call_sign: "WTTWDT", name: "WTTW", numbers: ["11.1"], affiliate: "PBS" },
          { id: "20454", call_sign: "WBBMDT", name: "WBBM", numbers: ["2.1"], affiliate: "CBS" },
        ],
      },
    }),
    "GET /api/v1/live/providers": () => ({
      status: 200,
      body: {
        items: [
          provider({ id: "t-1", name: "Den tuner", integration: "hdhomerun", tuner: true }),
          provider({ id: "t-2", name: "Attic tuner", integration: "hdhomerun", tuner: true }),
        ],
      },
    }),
    "GET /api/v1/live/lineup": (_, url) => {
      const items = byTuner[url.searchParams.get("provider") ?? ""] ?? [];
      return {
        status: 200,
        body: {
          items,
          total: items.length,
          counts: { all: items.length, shown: items.length, hidden: 0, no_guide: items.length, offline: 0 },
        },
      };
    },
    // The guide's stations aren't read until the second time it's asked.
    "GET /api/v1/live/guides": () => {
      read += 1;
      return {
        status: 200,
        body: {
          items: [
            {
              id: "c-sd",
              name: "Schedules Direct",
              integration: "schedulesdirect",
              position: 1,
              refreshed: null,
              refresh_error: null,
              channels: read > 1 ? 3 : 0,
              used_by: 0,
            },
          ],
        },
      };
    },
    "PATCH /api/v1/live/lineup/ch-abc": () => ({ status: 200, body: abc }),
    "PATCH /api/v1/live/lineup/ch-pbs": () => ({ status: 200, body: abc }),
    "PATCH /api/v1/live/lineup/ch-cbs": () => ({ status: 200, body: abc }),
    "POST /api/v1/live/guides/c-sd/refresh": () => ({ status: 204 }),
  });
  start("/settings/live-tv/guides/sd/match");
  const table = await screen.findByRole("table");
  expect(
    within(table)
      .getAllByRole("rowheader")
      .map((r) => r.textContent?.replace(/^[A-Z]+/, "")),
  ).toEqual(["7.1 WLS ABC 7", "11.1 WTTW", "2.1 WBBM"]);
  expect(await screen.findByText("Reading the guide's stations")).toBeTruthy();
  const save = screen.getByRole("button", { name: "Save and fetch the guide" });
  expect(save).toHaveProperty("disabled", true);
  await waitFor(() => expect(save).toHaveProperty("disabled", false), { timeout: 5000 });
  await userEvent.click(save);
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/guides/c-sd/refresh")).toBe(true));
  expect(sent.filter((s) => s.route.startsWith("PATCH /api/v1/live/lineup/")).map((s) => [s.route, s.body])).toEqual([
    ["PATCH /api/v1/live/lineup/ch-abc", { guide: "c-sd", guide_channel: "19651" }],
    ["PATCH /api/v1/live/lineup/ch-pbs", { guide: "c-sd", guide_channel: "30415" }],
    ["PATCH /api/v1/live/lineup/ch-cbs", { guide: "c-sd", guide_channel: "20454" }],
  ]);
}, 10_000);

test("groups are hidden by their switch and moved with the keyboard", async () => {
  const groups = [
    group("g-news", "News"),
    group("g-kids", "Kids", { is_new: true }),
    group("g-shop", "Shopping", { is_new: true }),
  ];
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "PATCH /api/v1/live/admin/groups/g-shop": () => ({ status: 204 }),
    "POST /api/v1/live/admin/groups/bulk": () => ({ status: 204 }),
    "PUT /api/v1/live/admin/groups/order": () => ({ status: 204 }),
  });
  start("/settings/live-tv/groups");
  // New groups are looked over in one call, not one each.
  expect(
    await screen.findByText("Kids, Shopping. New groups from a large lineup wait here for you to look over."),
  ).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Mark them seen" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/live/admin/groups/bulk").map((s) => s.body)).toEqual([
      { ids: ["g-kids", "g-shop"], seen: true },
    ]),
  );
  await userEvent.click(await screen.findByRole("switch", { name: "Show Shopping" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/live/admin/groups/g-shop").map((s) => s.body)).toEqual([
      { hidden: true },
    ]),
  );
  await userEvent.click(screen.getByRole("button", { name: "Move News down" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/admin/groups/order").map((s) => s.body)).toEqual([
      { ids: ["g-kids", "g-news", "g-shop"] },
    ]),
  );
  await userEvent.click(screen.getByRole("switch", { name: "Sort Northwind IPTV's groups A to Z" }));
});

// The limits editor's Live TV part, as Priya edits Mila: only groups both allow.
const PRIYA_A = "a0000000-0000-4000-8000-000000000003";
const PRIYA = "p0000000-0000-4000-8000-000000000004";
const MILA = "p0000000-0000-4000-8000-000000000005";
const priyaMe = {
  account: { id: PRIYA_A, name: "priya.n", password_change_needed: false },
  profile: { id: PRIYA, name: "Priya", role: "member", main: true },
};
const profile = (id: string, name: string, more: Record<string, unknown> = {}) => ({
  id,
  account: PRIYA_A,
  name,
  role: "member",
  main: false,
  has_pin: false,
  subtitles: "foreign",
  picture: null,
  created: "2026-10-02T09:12:00Z",
  ...more,
});

/** Mila's limits, within Priya's groups; or, given `groups`, within none and with those on the server. */
function editingMila(start: Record<string, unknown>, groups?: unknown[]) {
  const within = { profile: PRIYA, name: "Priya", limits: { live_groups: ["g-kids", "g-news"] } };
  const server = limitsServer(MILA, start, groups ? {} : { within });
  const mila = profile(MILA, "Mila");
  const sent = signedIn(
    {
      ...server.routes,
      [`GET /api/v1/profiles/${MILA}`]: () => ({ status: 200, body: mila }),
      "GET /api/v1/account": () => ({
        status: 200,
        body: {
          id: PRIYA_A,
          name: "priya.n",
          home: true,
          password_change_needed: false,
          two_step: false,
          two_step_required: false,
          created: "2026-10-02T09:12:00Z",
          profiles: [profile(PRIYA, "Priya", { main: true }), mila],
        },
      }),
      // Priya's own groups, as she sees them.
      "GET /api/v1/live/groups": () => ({
        status: 200,
        body: {
          items: groups ?? [
            { id: "g-kids", name: "Kids", region: null, channels: 8, pinned: false, start_here: false },
            { id: "g-news", name: "News", region: null, channels: 14, pinned: false, start_here: false },
          ],
        },
      }),
    },
    priyaMe,
  );
  return { server, sent };
}

test("Live TV on a profile's limits: only these groups, and the summary names them", async () => {
  const { sent } = editingMila({});
  start(`/account/profiles/${MILA}/can-do`);
  const live = within((await screen.findByRole("heading", { name: "Live TV" })).closest("section") as HTMLElement);
  // Within Priya's groups: Every group is past them, so it's Only these, with hers.
  expect(await live.findByRole("radio", { name: /Every group/ })).toHaveProperty("disabled", true);
  expect(await live.findByRole("radio", { name: "Only these" })).toHaveProperty("checked", true);
  await userEvent.click(live.getByRole("checkbox", { name: /News/ }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === `PUT /api/v1/profiles/${MILA}/limits`).at(-1)?.body).toMatchObject({
      live_groups: ["g-kids"],
    }),
  );
  expect(await screen.findByText("Live TV: Kids only.")).toBeTruthy();
  await userEvent.click(screen.getByRole("switch", { name: "Record programs" }));
  expect(await screen.findByText("Live TV: Kids only, without recording.")).toBeTruthy();
});

test("groups with one name have their tags in a profile's limits", async () => {
  const canada = (id: string, name: string, region: string) => ({ ...group(id, name, { region }), pinned: false });
  const more = (n: number) =>
    Array.from({ length: n }, (_, i) => ({ ...group(`g${i}`, `Group ${i}`, { region: "UK" }), pinned: false }));
  const groups = [canada("g-ca", "Sport", "CA"), canada("g-can", "Sport", "CAN"), canada("g-news", "News", "CAN")];
  // A short list, and one long enough to go by region.
  for (const items of [groups, [...groups, ...more(30)]]) {
    editingMila({ live_groups: ["g-ca", "g-can", "g-news"] }, items);
    start(`/account/profiles/${MILA}/can-do`);
    const live = within((await screen.findByRole("heading", { name: "Live TV" })).closest("section") as HTMLElement);
    if (items.length > 3) await userEvent.click(await live.findByRole("button", { name: /^Canada/ }));
    const boxes = await live.findAllByRole("checkbox", { name: /Sport|News/ });
    expect(boxes.map((box) => (box as HTMLInputElement).labels?.[0]?.textContent?.replace(/\d.*/, ""))).toEqual([
      "CASport",
      "CANSport",
      "News",
    ]);
    expect(await screen.findByText("Live TV: Sport (CA), Sport (CAN), and News only.")).toBeTruthy();
    if (items.length > 3) {
      const out = live.getAllByRole("button", { name: /^Take/ }).map((b) => b.getAttribute("aria-label"));
      expect(out).toEqual(["Take Sport (CA) out", "Take Sport (CAN) out", "Take News out"]);
    }
    cleanup();
  }
});

test("a profile whose groups share none with its main profile's is told it has no Live TV", async () => {
  editingMila({ live_groups: ["g-sport"] });
  start(`/account/profiles/${MILA}/can-do`);
  expect(await screen.findByText("Mila has no Live TV now.")).toBeTruthy();
  expect(await screen.findByText("No Live TV.")).toBeTruthy();
});

test("the recordings folder is saved beside the pause buffer, and an empty one is the default", async () => {
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "GET /api/v1/live/settings": () => ({
      status: 200,
      body: {
        days_ahead: 7,
        buffer_minutes: 5,
        buffer_megabytes: 4096,
        jellyfin_channels: "all",
        recordings_folder: "/data/recordings",
      },
    }),
    "PUT /api/v1/live/settings": (body) => ({
      status: 200,
      body: {
        days_ahead: 7,
        buffer_minutes: 5,
        buffer_megabytes: 4096,
        jellyfin_channels: "all",
        recordings_folder: (body as { recordings_folder?: string }).recordings_folder || "/data/recordings",
        recordings_folder_set: !!(body as { recordings_folder?: string }).recordings_folder,
      },
    }),
  });
  start("/settings/live-tv");
  const folder = await screen.findByRole("textbox", { name: "Recordings folder" });
  // The default isn't set, so the field is empty, showing its path, and saving it as it is keeps the default.
  expect(folder).toHaveProperty("value", "");
  expect(folder).toHaveProperty("placeholder", "/data/recordings");
  expect(screen.queryByText(/Recording: the recordings folder/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/settings").map((s) => s.body)).toEqual([
      { recordings_folder: "" },
    ]),
  );
  sent.length = 0;
  await userEvent.clear(folder);
  await userEvent.type(folder, "  /volume1/Recordings ");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/settings").map((s) => s.body)).toEqual([
      { recordings_folder: "/volume1/Recordings" },
    ]),
  );
  expect(await screen.findByText("Saved. Recordings are written to /volume1/Recordings.")).toBeTruthy();
});

test("a recordings folder the server refuses says why, under the field", async () => {
  signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "GET /api/v1/live/settings": () => ({
      status: 200,
      body: {
        days_ahead: 7,
        buffer_minutes: 5,
        buffer_megabytes: 4096,
        jellyfin_channels: "all",
        recordings_folder: "/volume1/Recordings",
        recordings_folder_set: true,
      },
    }),
    "PUT /api/v1/live/settings": () => ({
      status: 422,
      body: {
        code: "invalid",
        message: "Check the fields.",
        details: { fields: { recordings_folder: "It must be a full path." } },
      },
    }),
  });
  start("/settings/live-tv");
  const folder = await screen.findByRole("textbox", { name: "Recordings folder" });
  // Set, the folder is in the field, once it's read.
  await waitFor(() => expect(folder).toHaveProperty("value", "/volume1/Recordings"));
  await userEvent.clear(folder);
  await userEvent.type(folder, "relative");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText("It must be a full path.")).toBeTruthy();
});

test("which channels Jellyfin apps list is chosen in Settings → Live TV", async () => {
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "PUT /api/v1/live/settings": (body) => ({
      status: 200,
      body: {
        days_ahead: 7,
        buffer_minutes: 5,
        buffer_megabytes: 4096,
        recordings_folder: "/r",
        jellyfin_channels: "all",
        ...(body as object),
      },
    }),
  });
  start("/settings/live-tv");
  const every = await screen.findByRole("radio", { name: "Every channel the profile may watch" });
  expect(every).toHaveProperty("checked", true);
  await userEvent.click(screen.getByRole("radio", { name: "Only its Favorites and pinned groups" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/live/settings").map((s) => s.body)).toEqual([
      { jellyfin_channels: "favorites_and_pins" },
    ]),
  );
  expect(
    await screen.findByText("Saved. Jellyfin apps list only a profile’s Favorites and pinned groups."),
  ).toBeTruthy();
  expect(screen.getByRole("radio", { name: "Only its Favorites and pinned groups" })).toHaveProperty("checked", true);
});

test("a tuner's lineup is read to its last page, past 5,000 channels", async () => {
  const total = 5_201;
  const asked: number[] = [];
  const read = async (page: number) => {
    asked.push(page);
    const from = (page - 1) * 200;
    return { items: Array.from({ length: Math.max(0, Math.min(200, total - from)) }, (_, i) => from + i), total };
  };
  const all = await everyPage(read, 200);
  expect(all.length).toBe(total);
  expect(asked.at(-1)).toBe(27);
  expect(await everyPage(async () => ({ items: [1, 2], total: 2 }), 200)).toEqual([1, 2]);
});

test("a channel cleared but not released, as another tab switched profile between the two, says it wasn't saved", async () => {
  const mine = { ...CHANNELS[1]!, set: ["name"] };
  signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider({ id: "c-globe" })] } }),
    "GET /api/v1/live/lineup": () => ({
      status: 200,
      body: { items: [mine], total: 1, next: null, counts: { all: 1, shown: 1, hidden: 0, no_guide: 0, offline: 0 } },
    }),
    [`PATCH /api/v1/live/lineup/${mine.id}`]: () => ({ status: 200, body: mine }),
    [`POST /api/v1/live/lineup/${mine.id}/release`]: () => ({ status: 200, body: mine }),
  });
  const { done, switchAfter } = twoTabs();
  const { client } = start("/settings/live-tv/channels");
  await userEvent.click(await screen.findByRole("button", { name: "Edit Channel 1, United States" }));
  await userEvent.click(
    within(await screen.findByRole("dialog")).getByRole("button", { name: "Go back to the provider's" }),
  );
  switchAfter(`PATCH /api/v1/live/lineup/${mine.id}`, client);
  const ask = await screen.findByRole("dialog", { name: "Go back to the provider's for Channel 1?" });
  await userEvent.click(within(ask).getByRole("button", { name: "Go back" }));
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual([`Sam: PATCH /api/v1/live/lineup/${mine.id}`]);
});

/** A finished move that left recording rules: waiting for Live TV, made, or not for another reason. */
const movedWith = (rules: { why?: string; made?: boolean }[], more: object = {}) => {
  const at = progress();
  const recording_rules = rules.map((r, i) => ({
    plex_key: `k${i}`,
    title: `Rule ${i}`,
    rule: null,
    made: false,
    why: null,
    channel: null,
    problem: null,
    not_kept: [],
    ...r,
  }));
  return move({
    state: "finished",
    signed_in: true,
    report: true,
    run: run({ step: "report", progress: { ...at, care: { ...at.care, recording_rules } } }),
    ...more,
  });
};
const WAITS = { why: "live_tv_not_set_up" };

/** Settings → Live TV with a provider, a guide with programs to come for its channels or not, and this move. */
function movedTo(moved: unknown, coming_up = true) {
  const guide = { id: "g", name: "Guide", integration: "xmltv", position: 1, channels: 412, used_by: 412, coming_up };
  return signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "GET /api/v1/live/guides": () => ({ status: 200, body: { items: [guide] } }),
    "GET /api/v1/moving-in/plex": () => ({ status: 200, body: moved }),
  });
}

test("rules a move left waiting are offered in Live TV's settings once its guide has programs", async () => {
  movedTo(movedWith([WAITS, WAITS, { made: true }, { why: "channel_not_found" }]));
  start("/settings/live-tv");
  expect(await screen.findByText("Live TV has channels now: 2 recording rules can come over")).toBeTruthy();
  const again = screen.getByRole("link", { name: "Move in again" });
  expect(again.getAttribute("href")).toBe("/settings/moving-in/again");
});

test.each([
  ["the guide has no programs for its channels yet", movedWith([WAITS]), false],
  ["none waits for Live TV", movedWith([{ made: true }, { why: "channel_not_found" }]), true],
  ["another move is under way", movedWith([WAITS], { state: "running" }), true],
  ["nothing was moved in", move(), true],
])("no rules are offered in Live TV's settings when %s", async (_, moved, coming_up) => {
  const sent = movedTo(moved, coming_up);
  start("/settings/live-tv");
  await screen.findByRole("heading", { name: "Northwind IPTV" });
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/moving-in/plex")).toBe(true));
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/live/guides")).toBe(true));
  await act(() => new Promise((done) => setTimeout(done, 0)));
  expect(screen.queryByText(/can come over/)).toBeNull();
});

test("the tabs say how many providers and guides need attention, in words", async () => {
  const guide = (id: string, refresh_error: string | null) => ({
    id,
    name: id,
    integration: "xmltv",
    position: 1,
    channels: 3,
    used_by: 1,
    refresh_error,
  });
  signedIn({
    "GET /api/v1/live/providers": () => ({
      status: 200,
      body: { items: [provider(), provider({ id: "c-2", name: "Two", refresh_error: "live.refused" })] },
    }),
    "GET /api/v1/live/guides": () => ({
      status: 200,
      body: { items: [guide("a", "live.guide_cut_off"), guide("b", "live.guide_not_fetched"), guide("c", null)] },
    }),
  });
  start("/settings/live-tv");
  const tabs = within(await screen.findByRole("navigation", { name: "Live TV settings" }));
  // Shown, not only read out: the count alone reads as how many there are.
  const providers = await tabs.findByText("1 needs attention");
  expect(providers.classList).not.toContain("sr-only");
  expect(await tabs.findByRole("link", { name: /^Guides ?2 need attention$/ })).toBeTruthy();
});

test("the page's own tab is brought back when what needs attention pushes it out of a phone's row", async () => {
  // jsdom lays nothing out: a row wider than its window, the last tab past the edge.
  vi.spyOn(Element.prototype, "scrollWidth", "get").mockReturnValue(600);
  vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(300);
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    return this.matches("a[aria-current]") ? new DOMRect(500, 0, 100, 44) : new DOMRect(0, 0, 300, 44);
  });
  signedIn();
  start("/settings/live-tv/groups");
  const tabs = await screen.findByRole("navigation", { name: "Live TV settings" });
  await waitFor(() => expect(tabs.scrollLeft).toBe(400));
});

/** Refused as a connection that won't open is, for `reason`. */
const didntOpen = (reason: string) => () => ({
  status: 400,
  body: { code: "invalid", message: "The connection didn't open.", details: { reason } },
});

test("a guide that won't open says why in its dialog", async () => {
  signedIn({
    "POST /api/v1/connections": didntOpen("live.guide_cut_off"),
  });
  start("/settings/live-tv/guides");
  await userEvent.click((await screen.findAllByRole("button", { name: /Add a guide/ }))[0]!);
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Add a guide" })).getByRole("button", { name: /XMLTV/ }),
  );
  const dialog = await screen.findByRole("dialog", { name: "Add an XMLTV guide" });
  await userEvent.type(within(dialog).getByRole("textbox", { name: /Address/ }), "https://example.tv/guide.xml");
  await userEvent.click(within(dialog).getByRole("button", { name: "Add" }));
  const said = await within(dialog).findByRole("alert");
  expect(said.textContent).toBe("Its guide stopped part wayThe connection didn't open.");
});

test.each([
  ["xtream", ["Server address", "User name", "Password"], "live.refused", "It refused the sign-in"],
  ["m3u", ["Playlist address"], "live.not_a_playlist", "What's at its address or path isn't a playlist"],
  ["hdhomerun", ["Tuner address"], "hdhomerun.not_a_tuner", "What's at its address isn't a tuner"],
])("an %s provider that won't open says why, tested and added", async (kind, fields, reason, why) => {
  signedIn({
    "GET /api/v1/live/discover": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/live/providers/test": didntOpen(reason),
    "POST /api/v1/live/providers": didntOpen(reason),
  });
  start(`/settings/live-tv/providers/new/${kind}`);
  for (const field of fields) await userEvent.type(await screen.findByLabelText(field), "example");
  await userEvent.click(screen.getByRole("button", { name: "Test" }));
  expect((await screen.findByText(why)).parentElement!.textContent).toBe(`${why}The connection didn't open.`);
  await userEvent.click(screen.getByRole("button", { name: /^Add/ }));
  expect((await screen.findByRole("alert")).textContent).toBe(`${why}The connection didn't open.`);
  expect(screen.getAllByText(why)).toHaveLength(1);
});

test("Schedules Direct says why it didn't sign in", async () => {
  signedIn({ "POST /api/v1/connections": didntOpen("schedulesdirect.refused") });
  start("/settings/live-tv/guides/sd");
  await userEvent.type(await screen.findByLabelText("Schedules Direct user name"), "sam.b");
  await userEvent.type(screen.getByLabelText("Password"), "wrong");
  await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
  expect((await screen.findByRole("alert")).textContent).toBe(
    "Schedules Direct refused the sign-inThe connection didn't open.",
  );
});

test("a provider says why its test or its edit didn't open it", async () => {
  signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [provider()] } }),
    "GET /api/v1/connections": () => ({
      status: 200,
      body: { items: [connection("c-north", "xtream", "Northwind IPTV")] },
    }),
    "POST /api/v1/live/providers/test": didntOpen("live.expired"),
    "PATCH /api/v1/connections/c-north": didntOpen("live.refused"),
  });
  start("/settings/live-tv");
  const card = (await screen.findByRole("heading", { name: "Northwind IPTV" })).closest("article")!;
  await userEvent.click(within(card).getByRole("button", { name: "Test" }));
  expect(await within(card).findByText("The subscription has expired")).toBeTruthy();
  expect(within(card).getByText("The connection didn't open.")).toBeTruthy();
  expect(await screen.findByText("The connection didn't open. The subscription has expired")).toBeTruthy();
  await userEvent.click(within(card).getByRole("button", { name: "Edit Northwind IPTV" }));
  const dialog = await screen.findByRole("dialog", { name: "Northwind IPTV" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "wrong");
  await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
  expect((await within(dialog).findByRole("alert")).textContent).toBe(
    "It refused the sign-inThe connection didn't open.",
  );
});

test("a provider counts one channel as one, and its pill agrees with its notice", async () => {
  const one = (id: string, refresh_error: string | null) =>
    provider({ id, name: id, integration: "m3u", subscription: null, channels: 1, groups: 1, refresh_error });
  signedIn({
    "GET /api/v1/live/providers": () => ({
      status: 200,
      body: { items: [one("Fine", null), one("Away", "not_answering"), one("Cut", "live.malformed")] },
    }),
    "POST /api/v1/live/providers/test": () => ({
      status: 200,
      body: { facts: [{ key: "live.lineup", values: { channels: "1", groups: "1" } }] },
    }),
  });
  start("/settings/live-tv");
  const card = async (name: string) => within((await screen.findByRole("heading", { name })).closest("article")!);
  expect((await card("Fine")).getByText("M3U playlist · 1 channel in 1 group")).toBeTruthy();
  await userEvent.click((await card("Fine")).getByRole("button", { name: "Test" }));
  expect(await (await card("Fine")).findByText("1 channel in 1 group")).toBeTruthy();
  expect((await card("Away")).getByText("It isn't answering")).toBeTruthy();
  expect((await card("Away")).getByText("Can't reach it")).toBeTruthy();
  expect((await card("Cut")).getByText("What it sent couldn't be read")).toBeTruthy();
  expect((await card("Cut")).getByText("Needs attention")).toBeTruthy();
  expect((await card("Cut")).queryByText("Can't reach it")).toBeNull();
});

test("every reason the server gives for a provider's or a guide's trouble has words of its own", () => {
  // crates/live (`reason`, `guide_reason`, a refresh), live-api, the providers' and guides' own crates, and
  // integrations' for a connection that isn't open.
  const sent = [
    "live.address_not_web",
    "live.address_or_file",
    "live.empty_lineup",
    "live.expired",
    "live.file_elsewhere",
    "live.guide_cut_off",
    "live.guide_not_fetched",
    "live.limited",
    "live.malformed",
    "live.not_a_guide",
    "live.not_a_guide_source",
    "live.not_a_playlist",
    "live.not_a_provider",
    "live.not_found",
    "live.not_open",
    "live.refresh_failed",
    "live.refused",
    "live.too_large",
    "live.unsupported",
    "hdhomerun.not_a_tuner",
    "xtream.not_xtream",
    "schedulesdirect.busy",
    "schedulesdirect.disabled",
    "schedulesdirect.lapsed",
    "schedulesdirect.locked",
    "schedulesdirect.no_account",
    "schedulesdirect.no_lineups",
    "schedulesdirect.refused",
    "schedulesdirect.service_offline",
    "schedulesdirect.too_many_sign_ins",
    "schedulesdirect.unreadable",
    "schedulesdirect.upgrade_required",
    "address_not_found",
    "cant_connect",
    "dns_down",
    "integration_missing",
    "name_not_found",
    "not_answering",
    "not_found",
    "not_readable",
    "rate_limited",
    "refused",
    "secrets_unreadable",
    "settings_invalid",
    "stopping",
    "unreachable",
  ];
  expect(sent.filter((key) => !knownTrouble(key))).toEqual([]);
});

test("with no connection, groups hidden one by one or a country at a time are shown again, and aren't sent later", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", large: true, channels: 25_000, groups: 200 });
  const groups = [
    group("g-sport", "Sport", { region: "CA", providers: ["c-globe"], start_here: true }),
    group("g-news", "News", { region: "CA", providers: ["c-globe"], is_new: true }),
  ];
  const sent = signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": () => ({ status: 200, body: { items: groups } }),
    "GET /api/v1/live/lineup": lineupRoute(),
  });
  const { client } = start("/settings/live-tv/groups");
  const rows = await screen.findByRole("list", { name: /^Globe IPTV.s regions$/ });
  await userEvent.click(within(rows).getByRole("button", { name: /^Canada/ }));
  const { back } = noConnection(client);
  const shown = () =>
    within(rows)
      .getAllByRole("switch")
      .map((s) => s.getAttribute("aria-checked"));
  const kept = () => expect(client.getQueryData(["live", "admin-groups"])).toEqual({ items: groups });
  await userEvent.click(within(rows).getByRole("switch", { name: "Show Sport" }));
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  expect(shown()).toEqual(["true", "true"]);
  kept();
  await userEvent.click(within(rows).getByRole("button", { name: "Hide every group in Canada" }));
  await waitFor(() => expect(client.isMutating()).toBe(0));
  expect(await screen.findAllByText(UNREACHABLE)).toBeTruthy();
  expect(shown()).toEqual(["true", "true"]);
  kept();
  await back();
  expect(sent.filter((s) => /^(PATCH|POST) .*admin\/groups/.test(s.route))).toEqual([]);
});

test("a group hidden and shown again at once, with neither saved, is as the server has it, whichever fails first", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", channels: 100, groups: 1 });
  const groups = [group("g-sport", "Sport", { providers: ["c-globe"] })];
  let fails: (() => void)[] = [];
  let read = true;
  signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    // Read once: nothing the server says after sets it right.
    "GET /api/v1/live/admin/groups": () =>
      read ? Promise.resolve({ status: 200, body: { items: groups } }) : new Promise<never>(() => {}),
    "GET /api/v1/live/lineup": lineupRoute(),
    "PATCH /api/v1/live/admin/groups/g-sport": () =>
      new Promise<never>((_, refuse) => fails.push(() => refuse(new TypeError("Failed to fetch")))),
  });
  const { client } = start("/settings/live-tv/groups");
  const shown = await screen.findByRole("switch", { name: "Show Sport" });
  read = false;
  for (const order of [
    [0, 1],
    [1, 0],
  ]) {
    fails = [];
    await userEvent.click(shown);
    await userEvent.click(shown);
    await waitFor(() => expect(fails).toHaveLength(2));
    for (const n of order) await act(async () => fails[n]!());
    await waitFor(() => expect(client.isMutating()).toBe(0));
    expect(client.getQueryData(["live", "admin-groups"])).toEqual({ items: groups });
  }
  expect(shown.getAttribute("aria-checked")).toBe("true");
});

test("a group hidden, shown and hidden again stays hidden once that's saved, though the first then fails", async () => {
  const globe = provider({ id: "c-globe", name: "Globe IPTV", channels: 100, groups: 1 });
  const saves: { save: () => void; fail: () => void }[] = [];
  let read = true;
  signedIn({
    "GET /api/v1/live/providers": () => ({ status: 200, body: { items: [globe] } }),
    "GET /api/v1/live/admin/groups": async () =>
      read
        ? { status: 200, body: { items: [group("g-sport", "Sport", { providers: ["c-globe"] })] } }
        : new Promise<never>(() => {}),
    "GET /api/v1/live/lineup": lineupRoute(),
    "PATCH /api/v1/live/admin/groups/g-sport": () =>
      new Promise((done, refuse) =>
        saves.push({
          save: () => done({ status: 200, body: {} }),
          fail: () => refuse(new TypeError("Failed to fetch")),
        }),
      ),
  });
  const { client } = start("/settings/live-tv/groups");
  const shown = await screen.findByRole("switch", { name: "Show Sport" });
  read = false;
  for (let press = 1; press <= 3; press++) {
    await userEvent.click(shown);
    await waitFor(() => expect(saves).toHaveLength(press));
  }
  await act(async () => saves[1]!.save());
  await act(async () => saves[2]!.save());
  await waitFor(() => expect(client.isMutating()).toBe(1));
  await act(async () => saves[0]!.fail());
  await waitFor(() => expect(client.isMutating()).toBe(0));
  expect(shown.getAttribute("aria-checked")).toBe("false");
});
