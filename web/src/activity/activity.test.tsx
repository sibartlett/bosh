import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { deviceWords } from "./data";
import { broken, held } from "../forms/testing";
import { ARABIC, at, events, HEBREW, leftToRight, me, serve, start, type Route } from "../testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.activity(), pages.settings()]);

const hour = 3_600_000;

/** 24 hours' buckets ending this hour: quiet nights, busy evenings, one hour at the limit. */
function day24() {
  const now = new Date();
  now.setMinutes(0, 0, 0);
  return Array.from({ length: 24 }, (_, i) => {
    const busy = i === 20;
    return {
      start: new Date(now.getTime() - (23 - i) * hour).toISOString(),
      plays: { direct: busy ? 3 : 1, streamed: busy ? 2 : 0, video: busy ? 3 : 0 },
      video_conversions: busy ? 4 : 0,
      cpu_computer: i < 2 ? null : busy ? 62 : 12,
      cpu_bosh: i < 2 ? null : busy ? 41 : 3,
      memory_used: 6e9,
      memory_total: 16e9,
      memory_bosh: 1.2e9,
      // Nothing counted in the first hours.
      sent_home: i < 3 ? undefined : busy ? 9e9 : i === 4 ? 4e7 : 1e9,
      sent_away: i < 3 ? undefined : busy ? 3e9 : 0,
    };
  });
}

const disks = [
  {
    free_bytes: 2.1e12,
    total_bytes: 4e12,
    low: false,
    holds: [
      { what: "data", path: "/var/lib/bosh" },
      { what: "transcoding", path: "/var/lib/bosh/transcode" },
    ],
  },
  {
    free_bytes: 3e9,
    total_bytes: 8e12,
    low: true,
    holds: [{ what: "library", name: "Movies", path: "/volume1/movies" }],
  },
];
const numbers = { hour: [], transcoder: { up: true, streams: 0, video: 0, hardware: 0, software: 0 }, disks };

const play = (id: string, started: number, more: object = {}) => ({
  id,
  profile: { id: "pp", name: "Priya" },
  work: { id: `w${id}`, kind: "movie", title: `Film ${id}`, year: 2020 },
  library: { id: "lm", name: "Movies" },
  device: { name: "Living Room Apple TV", kind: "jellyfin", app: "Swiftfin", version: "1.3" },
  method: "transcode",
  started: new Date(started).toISOString(),
  ended: new Date(started + 47 * 60_000).toISOString(),
  played_ms: 47 * 60_000,
  position_ms: 47 * 60_000,
  duration_ms: 47 * 60_000,
  finished: true,
  ...more,
});
const choices = {
  profiles: [
    { id: "pp", name: "Priya" },
    { id: "pk", name: "Kids" },
  ],
  libraries: [{ id: "lm", name: "Movies" }],
  devices: ["Kitchen TV", "Living Room Apple TV"],
};

function signedIn(more: Record<string, Route> = {}, who: object = me) {
  const asked: string[] = [];
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/activity/server": () => ({ status: 200, body: numbers }),
    // The head counts what's playing, on every tab.
    "GET /api/v1/activity/sessions": () => ({
      status: 200,
      body: { items: [], totals: { playing: 0, paused: 0, kbps: 0, away_kbps: 0, transcoder: 0, converting_video: 0 } },
    }),
    "GET /api/v1/activity/sending": () => ({ status: 200, body: { items: [], clients: 0, kbps: 0 } }),
    "GET /api/v1/activity/dashboard": (_, url) => {
      asked.push(url.search);
      return {
        status: 200,
        body: {
          range: url.searchParams.get("range") ?? "24h",
          buckets: day24(),
          video_limit: 4,
          hardware_share: 0.91,
          minutes_at_limit: 12,
        },
      };
    },
    ...Object.fromEntries(
      Object.entries(more).map(([route, handler]) => [
        route,
        (body: unknown, url: URL) => {
          asked.push(url.search);
          return handler(body, url);
        },
      ]),
    ),
  });
  return { sent, asked };
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("the dashboard's charts say what matters, read out under the arrow keys, and change range", async () => {
  const { asked } = signedIn();
  // Activity opens on Now playing; the Dashboard is a tab of it.
  start("/activity");
  await userEvent.click(await screen.findByRole("link", { name: "Dashboard" }));
  await waitFor(() => expect(at.current).toBe("/activity/dashboard"));
  expect(await screen.findByRole("heading", { level: 1, name: "Activity" })).toBeTruthy();
  const streams = await screen.findByRole("region", { name: "Sessions, by how they play" });
  expect(within(streams).getByText(/at once\. Ordered by how much the server does/).textContent).toMatch(
    /Busiest at .+: 8 sessions at once/,
  );
  // A legend, as there's more than one series.
  for (const key of ["Direct Play", "Direct Stream or Audio Transcoding", "Video Transcoding"])
    expect(within(streams).getAllByText(key).length).toBeGreaterThan(0);

  const conversions = screen.getByRole("region", { name: "The transcoder's video conversions" });
  expect(conversions.textContent).toMatch(/At the limit of 4 for 12 min in all\. 91% converted with the hardware/);
  expect(screen.getByRole("region", { name: "The processor" }).textContent).toMatch(
    /Bosh averaged \d+%; the whole computer \d+%/,
  );
  expect(screen.getByRole("region", { name: "Memory" }).textContent).toMatch(
    /Bosh averaged 1\.2\sGB; the whole computer 6\sGB of 16\sGB/,
  );

  // The arrow keys read each hour; End is this hour.
  const plot = within(streams).getByRole("group", { name: /Use the left and right arrows to read each hour/ });
  fireEvent.focus(plot);
  fireEvent.keyDown(plot, { key: "Home" });
  fireEvent.keyDown(plot, { key: "ArrowRight" });
  fireEvent.keyDown(plot, { key: "End" });
  await waitFor(() => expect(plot.textContent).toMatch(/This hour.*Direct Play: 1.*Total: 1/));

  // Show as a table: a row an hour.
  expect(within(streams).getAllByRole("row")).toHaveLength(25);

  await userEvent.click(screen.getByRole("radio", { name: "The last 7 days" }));
  await waitFor(() => expect(asked).toContain("?range=7d"));
  expect(at.current).toBe("/activity/dashboard?range=7d");
});

test("free space names what each disk holds, and a low one says what that affects", async () => {
  signedIn();
  start("/activity/dashboard");
  const free = await screen.findByRole("region", { name: "Free space" });
  await waitFor(() => expect(within(free).getAllByRole("listitem")).toHaveLength(2));
  const [first, second] = within(free).getAllByRole("listitem");
  expect(first?.textContent).toMatch(/The data folder and transcoding.*2\.1\sTB free of 4\.0\sTB/);
  expect(first?.textContent).not.toMatch(/Space is low/);
  expect(second?.textContent).toMatch(
    /Movies.*3\.0\sGB free of 8\.0\sTB.*Space is low\. What counts as low is set in Settings → Playback\..*New files may not fit/,
  );
  expect(screen.getByText("Space is low on the disk with Movies.")).toBeTruthy();
});

test("a low disk's row says only what happens there, or what to do", async () => {
  const on = (...held: string[]) => ({
    free_bytes: 3e9,
    total_bytes: 5e11,
    low: true,
    holds: held.map((what) => ({ what, path: `/${what}/${held.length}` })),
  });
  const disks = [on("data", "transcoding"), on("backups"), on("data", "transcoding", "backups", "library")];
  signedIn({ "GET /api/v1/activity/server": () => ({ status: 200, body: { ...numbers, disks } }) });
  start("/activity/dashboard");
  const free = await screen.findByRole("region", { name: "Free space" });
  await waitFor(() => expect(within(free).getAllByRole("listitem")).toHaveLength(3));
  const low = "Space is low. What counts as low is set in Settings → Playback.";
  expect([...free.querySelectorAll(".m-warn")].map((line) => line.textContent)).toEqual([
    `${low} New downloads wait until there's room. Conversions may not fit.`,
    `${low} Backups may not fit: make room, or keep them on a bigger disk.`,
    // One disk with everything asks once.
    `${low} New downloads wait until there's room. Conversions may not fit. Backups and new files may not fit: make room, or keep them on a bigger disk.`,
  ]);
});

test("History lists plays by day, filters them in the address, shows earlier ones and says how long they're kept", async () => {
  const now = Date.now();
  const startOfToday = new Date();
  startOfToday.setHours(0, 0, 0, 0);
  const today = Math.max(startOfToday.getTime() + 60_000, now - hour);
  const yesterday = startOfToday.getTime() - 3 * hour;
  const { asked } = signedIn({
    "GET /api/v1/activity/history": (_, url) => {
      if (url.searchParams.get("after"))
        return { status: 200, body: { items: [play("3", yesterday - 30 * hour)], choices, kept: "1y" } };
      if (url.searchParams.get("profile") === "pk") return { status: 200, body: { items: [], choices, kept: "1y" } };
      return {
        status: 200,
        body: {
          items: [
            play("1", today, { ended: null, finished: false, position_ms: 10 * 60_000 }),
            play("2", yesterday, {
              work: {
                id: "w2",
                kind: "episode",
                title: "Bad Dates",
                season: 5,
                episode: 1,
                show: { id: "s", name: "Slow Horses" },
                // The show's own order isn't the one it aired in.
                place: { season: 2, number: 6, also_numbers: [7] },
              },
              library: { id: "ls", name: "Shows" },
              method: "direct",
              finished: false,
              position_ms: 41 * 60_000,
              duration_ms: 100 * 60_000,
            }),
            // Brought from Plex when the household moved in.
            play("4", yesterday - hour, {
              device: { name: "Living Room TV", kind: "plex", app: "Plex", version: "" },
              method: "direct",
            }),
            // And one whose copy's length wasn't known.
            play("5", yesterday - 2 * hour, {
              device: { name: "iOS", kind: "plex", app: "Plex", version: "" },
              method: "direct",
              played_ms: 0,
              position_ms: null,
              duration_ms: null,
            }),
            // An episode with no place on its show's page any more.
            play("6", yesterday - 2.5 * hour, {
              work: {
                id: "w6",
                kind: "episode",
                title: "Gone",
                season: 1,
                episode: 2,
                show: { id: "s6", name: "Old Show" },
              },
            }),
            // Two episodes in one file.
            play("7", yesterday - 3 * hour, {
              work: {
                id: "w7",
                kind: "episode",
                title: "Pilot",
                season: 1,
                episode: 1,
                show: { id: "s7", name: "Harbor Lights" },
                place: { season: 1, number: 1, also_numbers: [2] },
              },
            }),
          ],
          next: "1700000000000.abc",
          choices,
          kept: "1y",
        },
      };
    },
  });
  start("/activity/history");
  expect(await screen.findByRole("heading", { level: 2, name: "Today" })).toBeTruthy();
  expect(screen.getByRole("heading", { level: 2, name: "Yesterday" })).toBeTruthy();
  const rows = screen.getAllByRole("listitem");
  expect(rows[0]?.textContent).toMatch(
    /Film 1.*2020 · Movies.*Priya.*Living Room Apple TV.*Video Transcoding.*47 min.*Watching now/,
  );
  expect(rows[1]?.textContent).toMatch(/Slow Horses.*S5 E1 · “Bad Dates” · Shows.*Direct Play.*Stopped at 41%/);
  expect(rows[2]?.textContent).toMatch(/Film 4.*Living Room TV.*Played on Plex.*47 min.*Finished/);
  expect(rows[2]?.textContent).not.toMatch(/Direct Play/);
  expect(rows[3]?.textContent).toMatch(/Film 5.*iOS.*Played on Plex.*Finished/);
  expect(rows[3]?.textContent).not.toMatch(/Under a minute/);
  expect(rows[5]?.textContent).toMatch(/Harbor Lights.*S1 E1–2 · “Pilot”/);
  // A row's title is a link to its work; an episode's opens its row on its show's page, by the show's own order.
  expect(within(rows[0]!).getByRole("link", { name: "Film 1" }).getAttribute("href")).toBe("/works/w1");
  expect(within(rows[1]!).getByRole("link", { name: "Slow Horses" }).getAttribute("href")).toBe(
    "/works/s/season-2/episode-6",
  );
  expect(within(rows[4]!).getByRole("link", { name: "Old Show" }).getAttribute("href")).toBe("/works/s6");
  expect(screen.getByText("Plays are kept for a year.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Change in Settings → Server" }).getAttribute("href")).toBe(
    "/settings/server#server-history",
  );

  await userEvent.click(screen.getByRole("button", { name: "Show earlier plays" }));
  expect(await screen.findByText("Film 3")).toBeTruthy();
  expect(asked).toContain("?after=1700000000000.abc");
  expect(screen.queryByRole("button", { name: "Show earlier plays" })).toBeNull();

  await userEvent.selectOptions(screen.getByLabelText("Profile"), "pk");
  expect(await screen.findByRole("heading", { name: "No plays match" })).toBeTruthy();
  expect(at.current).toBe("/activity/history?profile=pk");
  await userEvent.click(screen.getAllByRole("button", { name: "Clear filters" })[0]!);
  await waitFor(() => expect(at.current).toBe("/activity/history"));
  expect(await screen.findByText("Film 1")).toBeTruthy();
});

test("a server with no plays yet says what History will show", async () => {
  signedIn({
    "GET /api/v1/activity/history": () => ({
      status: 200,
      body: { items: [], choices: { profiles: [], libraries: [], devices: [] }, kept: "forever" },
    }),
  });
  start("/activity/history");
  expect(await screen.findByRole("heading", { name: "No plays yet" })).toBeTruthy();
  expect(screen.getByText("Plays are kept forever.")).toBeTruthy();
  expect(screen.queryByLabelText("Profile")).toBeNull();
});

test("a member reaching Activity is told who runs the server by name, where the server says", async () => {
  signedIn({}, { ...me, profile: { ...me.profile, role: "member" }, server: { owner: "Simon" } });
  start("/activity/history");
  expect(await screen.findByText(/Ask Simon, who runs this server, if you need something from it\.$/)).toBeTruthy();
});

test("a member reaching Activity reads who it's for, and asks nothing of the server", async () => {
  const { sent } = signedIn({}, { ...me, profile: { ...me.profile, role: "member" } });
  start("/activity/history");
  expect(await screen.findByRole("heading", { level: 1, name: "Activity" })).toBeTruthy();
  expect(screen.getByText(/Activity is for the server's administrators/)).toBeTruthy();
  expect(screen.getByText(/Ask the owner/)).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Home" })).toBeTruthy();
  expect(sent.some((s) => s.route.startsWith("GET /api/v1/activity"))).toBe(false);
});

test("Settings → Server → History asks before a shorter time, naming the plays that go; a longer one just saves", async () => {
  let keep = "1y";
  const { sent, asked } = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Den",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "GET /api/v1/server/history": () => ({ status: 200, body: { keep } }),
    "PUT /api/v1/server/history": (body) => {
      keep = (body as { keep: string }).keep;
      return { status: 200, body: { keep } };
    },
    "GET /api/v1/server/history/kept-out": () => ({
      status: 200,
      body: { plays: 1204, any: true, before: "2026-08-26T00:00:00Z" },
    }),
  });
  start("/settings/server");
  const select = await screen.findByLabelText("Keep plays for");
  expect((select as HTMLSelectElement).value).toBe("1y");

  await userEvent.selectOptions(select, "3m");
  const dialog = await screen.findByRole("dialog", { name: /Remove 1,204 plays from before Aug 2\d, 2026\?/ });
  expect(asked).toContain("?keep=3m");
  expect(sent.some((s) => s.route === "PUT /api/v1/server/history")).toBe(false);
  await userEvent.click(within(dialog).getByRole("button", { name: "Keep 3 months" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/server/history").map((s) => s.body)).toEqual([{ keep: "3m" }]),
  );
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  await userEvent.selectOptions(screen.getByLabelText("Keep plays for"), "forever");
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/server/history").map((s) => s.body)).toEqual([
      { keep: "3m" },
      { keep: "forever" },
    ]),
  );
  expect(sent.filter((s) => s.route === "GET /api/v1/server/history/kept-out")).toHaveLength(1);
});

test("how long plays are kept keeps the focus as it's asked about and saved, and the last chosen is the one saved", async () => {
  let keep = "1y";
  const save = held();
  const ask = held();
  const { sent } = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Den",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "GET /api/v1/server/history": () => ({ status: 200, body: { keep } }),
    "PUT /api/v1/server/history": async (body, url) => {
      await save.route(body, url);
      keep = (body as { keep: string }).keep;
      return { status: 200, body: { keep } };
    },
    "GET /api/v1/server/history/kept-out": ask.route,
  });
  const puts = () => sent.filter((s) => s.route === "PUT /api/v1/server/history").map((s) => s.body);
  start("/settings/server");
  const select = await screen.findByLabelText<HTMLSelectElement>("Keep plays for");
  await userEvent.selectOptions(select, "3m");
  await ask.sent();
  expect(select.disabled).toBe(false);
  expect(select.value).toBe("3m");
  expect(document.activeElement).toBe(select);
  // Chosen before what the shorter time removes was known: nothing's asked about it.
  await userEvent.selectOptions(select, "2y");
  await save.sent();
  await ask.answer({ status: 200, body: { plays: 12, any: true, before: "2026-08-26T00:00:00Z" } });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(puts()).toEqual([{ keep: "2y" }]);
  expect(select.disabled).toBe(false);
  await userEvent.selectOptions(select, "forever");
  expect(select.value).toBe("forever");
  expect(puts()).toHaveLength(1);
  await save.answer({ status: 200 });
  await waitFor(() => expect(puts()).toEqual([{ keep: "2y" }, { keep: "forever" }]));
  await save.answer({ status: 200 });
  await waitFor(() => expect(keep).toBe("forever"));
  expect(select.value).toBe("forever");
  expect(document.activeElement).toBe(select);
});

test("a shorter time asked about while another is saved isn't shown as confirmed, nor asked again once cancelled", async () => {
  const save = held();
  const waiting: (() => void)[] = [];
  const { sent } = signedIn({
    "GET /api/v1/server/settings": () => ({
      status: 200,
      body: {
        name: "Den",
        language: "en",
        country: "US",
        time_zone: "Europe/London",
        time_zone_set: false,
        host_time_zone: "Europe/London",
      },
    }),
    "GET /api/v1/server/history": () => ({ status: 200, body: { keep: "1y" } }),
    "PUT /api/v1/server/history": save.route,
    "GET /api/v1/server/history/kept-out": async () => {
      await new Promise<void>((done) => waiting.push(done));
      return { status: 200, body: { plays: 12, any: true, before: "2026-08-26T00:00:00Z" } };
    },
  });
  start("/settings/server");
  const select = await screen.findByLabelText<HTMLSelectElement>("Keep plays for");
  await userEvent.selectOptions(select, "2y");
  await save.sent();
  // Chosen, put back and chosen again: two answers to come about it.
  for (const time of ["3m", "2y", "3m"]) await userEvent.selectOptions(select, time);
  await waitFor(() => expect(waiting).toHaveLength(2));
  await act(async () => waiting.shift()!());
  const dialog = await screen.findByRole("dialog");
  const confirm = within(dialog).getByRole("button", { name: "Keep 3 months" });
  expect(confirm.hasAttribute("aria-busy")).toBe(false);
  await save.answer(broken);
  await waitFor(() => expect(screen.getByText(/Something went wrong/)).toBeTruthy());
  expect(within(dialog).queryByText(/Something went wrong/)).toBeNull();
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  // What wasn't saved is still said, and what's saved shown.
  expect(screen.getByText(/Something went wrong/)).toBeTruthy();
  expect(select.value).toBe("1y");
  await act(async () => waiting.shift()!());
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(sent.filter((s) => s.route === "PUT /api/v1/server/history")).toHaveLength(1);
  // Until another's chosen.
  await userEvent.selectOptions(select, "3m");
  await waitFor(() => expect(waiting).toHaveLength(1));
  expect(screen.queryByText(/Something went wrong/)).toBeNull();
});

test("another administrator shortening how long plays are kept is told every account's go, with no count", async () => {
  signedIn(
    {
      "GET /api/v1/server/settings": () => ({
        status: 200,
        body: {
          name: "Den",
          language: "en",
          country: "US",
          time_zone: "Europe/London",
          time_zone_set: false,
          host_time_zone: "Europe/London",
        },
      }),
      "GET /api/v1/server/history": () => ({ status: 200, body: { keep: "1y" } }),
      "GET /api/v1/server/history/kept-out": () => ({
        status: 200,
        body: { any: true, before: "2026-08-26T00:00:00Z" },
      }),
    },
    { ...me, profile: { ...me.profile, role: "admin" } },
  );
  start("/settings/server");
  await userEvent.selectOptions(await screen.findByLabelText("Keep plays for"), "3m");
  const dialog = await screen.findByRole("dialog", { name: /^Remove the plays from before Aug 2\d, 2026\?$/ });
  expect(within(dialog).getByText(/Every account's plays from before then go/)).toBeTruthy();
});

test("the network says what was sent at home and away, and who Bosh is sending to now", async () => {
  const sending = {
    items: [
      {
        profile: { id: "pp", name: "Priya" },
        device: { kind: "jellyfin", name: "Living Room Apple TV", app: "Swiftfin 1.3" },
        address: "203.0.113.5",
        home: false,
        place: {
          kind: "country",
          country: "PT",
          places_by: { text: "IP Geolocation by DB-IP", link: "https://db-ip.com" },
        },
        kbps: 11_800,
      },
      {
        profile: { id: "ps", name: "Sam" },
        device: { kind: "browser", user_agent: "Mozilla/5.0 (Windows NT 10.0) Firefox/140.0" },
        address: "192.168.1.20",
        home: true,
        kbps: 2_400,
      },
      { profile: null, device: null, address: "198.51.100.9", home: false, kbps: 1 },
      // The clients past the most counted apart, together: three of them.
      { profile: null, device: null, address: null, home: null, kbps: 1, clients: 3 },
    ],
    // Past the lines listed: the line and "more" count them all, each of
    // those together too.
    clients: 12,
    kbps: 14_500,
  };
  signedIn({ "GET /api/v1/activity/sending": () => ({ status: 200, body: sending }) });
  start("/activity/dashboard");
  const network = await screen.findByRole("region", { name: "The network" });
  // 19 hours of 1 GB, one of 40 MB, and the busiest's 12 GB: 31 GB, 3 of it away.
  expect(network.textContent).toMatch(/Busiest at .+: 12\sGB sent\. 10% of everything sent went away from home\./);
  // An hour with nothing counted: no total, which would read as nothing sent.
  const netPlot = within(network).getByRole("group", { name: /Use the left and right arrows/ });
  fireEvent.focus(netPlot);
  fireEvent.keyDown(netPlot, { key: "Home" });
  await waitFor(() => expect(netPlot.textContent).toMatch(/At home: –, Away from home: –/));
  expect(netPlot.textContent).not.toMatch(/Total/);
  for (const key of ["At home", "Away from home"]) expect(within(network).getAllByText(key).length).toBeGreaterThan(0);
  expect(within(network).getAllByRole("row")).toHaveLength(25);
  // A quiet hour beside the busy one keeps its own unit, not 0.0 GB.
  expect(within(network).getAllByText(/^40\sMB$/).length).toBeGreaterThan(0);
  // The axis keeps one unit.
  const ticks = [...network.querySelectorAll("line.grid + text.tick")].map((tick) => tick.textContent ?? "");
  expect(ticks.length).toBeGreaterThan(1);
  for (const tick of ticks) expect(tick).toMatch(/\sGB$/);

  const now = screen.getByRole("region", { name: "Sending now" });
  await waitFor(() => expect(now.textContent).toMatch(/To 12 clients, 14\.5\sMbps in all, over the last 10 seconds\./));
  const lines = within(now).getAllByRole("listitem");
  expect(lines.map((line) => line.textContent?.replace(/\s/g, " "))).toEqual([
    "Priya11.8 MbpsLiving Room Apple TV · Swiftfin 1.3 · Portugal · 203.0.113.5",
    "Sam2.4 MbpsFirefox on Windows · Home network · 192.168.1.20",
    "198.51.100.91 kbpsAway from home",
    "Others1 kbpsMore clients than Bosh counts apart, together",
  ]);
  // 12 less the six the lines shown are.
  expect(now.textContent).toMatch(/And 6 more, slower\./);
  expect(within(now).getByRole("link", { name: "IP Geolocation by DB-IP" })).toBeTruthy();
});

test("the network says when nothing was sent, and nobody is being sent anything", async () => {
  signedIn({
    "GET /api/v1/activity/dashboard": (_, url) => ({
      status: 200,
      body: {
        range: url.searchParams.get("range") ?? "24h",
        buckets: day24().map((b) => ({ ...b, sent_home: undefined, sent_away: undefined })),
        minutes_at_limit: 0,
      },
    }),
  });
  start("/activity/dashboard");
  const network = await screen.findByRole("region", { name: "The network" });
  expect(network.textContent).toMatch(/Nothing was sent in this time\./);
  const now = screen.getByRole("region", { name: "Sending now" });
  await waitFor(() => expect(now.textContent).toMatch(/Bosh isn't sending anything right now\./));
});

test("who Bosh is sending to stays under an as-of line when a later ask fails", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    let fails = false;
    const line = {
      profile: { id: "pp", name: "Priya" },
      device: null,
      address: "192.168.1.40",
      home: true,
      kbps: 2_000,
    };
    signedIn({
      "GET /api/v1/activity/sending": () =>
        fails
          ? { status: 500, body: { error: { code: "internal" } } }
          : { status: 200, body: { items: [line], clients: 1, kbps: line.kbps } },
    });
    start("/activity/dashboard");
    const now = await screen.findByRole("region", { name: "Sending now" });
    await waitFor(() => expect(now.textContent).toMatch(/To 1 client, 2\sMbps, over the last 10 seconds\./));
    fails = true;
    await vi.advanceTimersByTimeAsync(40_000);
    await waitFor(() => expect(now.textContent).toMatch(/As of .+: Bosh couldn't read who it's sending to since\./));
    expect(within(now).getAllByRole("listitem")).toHaveLength(1);
  } finally {
    vi.useRealTimers();
  }
});

test("every run has a name: its kind's card, else the queue's words, else background work", async () => {
  const { runKindName } = await import("./work");
  for (const [kind, name] of [
    ["playback.prune_history", "Clearing old play history"],
    ["live.due", "Live TV guide"],
    ["scan.walks", "Scans"],
    ["background.rank", "Ordering background work"],
    ["integrations.health", "Checking connections"],
    ["something.new", "Background work"],
  ]) {
    expect(runKindName(kind!)).toBe(name);
  }
});

test("Downloads lists the queue by day: what converts, what waits for which device, twins told apart, and asks again when it changes", async () => {
  const stream = events();
  const asked = new Date();
  asked.setHours(9, 30, 0, 0);
  const alex = { id: "pa", name: "Alex" };
  const iphone = (id: string, seen: string) => ({ id, name: "iPhone · Bosh app", seen });
  let items = [
    {
      id: "c1",
      work: "w1",
      title: "Arrival",
      profile: alex,
      device: iphone("d1", new Date(Date.now() - 2 * 86_400_000).toISOString()),
      size: "720p",
      state: "converting",
      progress: 0.42,
      left_ms: 12 * 60_000,
      asked: asked.toISOString(),
      picture: { address: "/api/v1/works/w1/artwork/backdrop?v=1", width: 1280, height: 720, hash: "1" },
    },
    {
      id: "c2",
      work: "w2",
      title: "S1 E2 · Deadline",
      show: "The Night Desk",
      profile: alex,
      device: iphone("d2", new Date(Date.now() - 21 * 86_400_000).toISOString()),
      size: "540p",
      state: "collecting",
      bytes: 1e9,
      fetched_bytes: 2.5e8,
      asked: asked.toISOString(),
    },
  ];
  signedIn({
    "GET /api/v1/activity/downloads": () => ({
      status: 200,
      body: { items, in_use_bytes: 3.2e9, budget_bytes: 50e9 },
    }),
    "GET /api/v1/activity/downloads/count": () => ({ status: 200, body: { count: items.length } }),
  });
  start("/activity/downloads");
  const strip = await screen.findByLabelText("Downloads now");
  // The tab's count, read alone; each work's picture, as the queue says it.
  expect(await screen.findByText("2", { selector: ".count" })).toBeTruthy();
  expect(document.querySelector('img[src="/api/v1/works/w1/artwork/backdrop?v=1"]')).toBeTruthy();
  expect(within(strip).getByText("2 downloads")).toBeTruthy();
  expect(within(strip).getByText("1 person")).toBeTruthy();
  expect(within(strip).getByText("Arrival, for Alex")).toBeTruthy();
  expect(await within(strip).findByText(/^of 50/)).toBeTruthy();
  // An episode under its show; the two iPhones of one name told apart by when each opened Bosh.
  expect(screen.getByText("The Night Desk")).toBeTruthy();
  expect(screen.getByText("Downloading · 25 %")).toBeTruthy();
  expect(screen.getByText("Converting · 42 %")).toBeTruthy();
  expect(screen.getByText("about 12 min")).toBeTruthy();
  expect(screen.getByText(/iPhone · Bosh app \(opened 3 weeks ago\)/)).toBeTruthy();
  // The queue changes: asked again on the event.
  items = items.slice(1);
  stream.send("activity_downloads");
  await waitFor(() => expect(screen.queryByText("Arrival")).toBeNull());
  await waitFor(() => expect(screen.getByText("1", { selector: ".count" })).toBeTruthy());
  expect(screen.getByText("iPhone · Bosh app")).toBeTruthy();
});

test("a browser is called by the name given it, else by its user agent", () => {
  const browser = { kind: "browser" as const, user_agent: "Mozilla/5.0 (Windows NT 10.0) Firefox/140.0" };
  expect(deviceWords({ ...browser, name: "Studio PC" })).toBe("Studio PC");
  expect(deviceWords({ ...browser, name: null })).toBe("Firefox on Windows");
});

test("in History, each name written right to left has its own direction, and the line keeps its order", async () => {
  const work = {
    id: "w2",
    kind: "episode",
    title: HEBREW,
    season: 5,
    episode: 1,
    show: { id: "s", name: ARABIC },
    place: { season: 5, number: 1, also_numbers: [] },
  };
  const names = {
    work,
    profile: { id: "pp", name: HEBREW },
    library: { id: "ls", name: ARABIC },
    device: { name: HEBREW, kind: "browser", app: "Bosh", version: "1" },
  };
  signedIn({
    "GET /api/v1/activity/history": () => ({
      status: 200,
      body: { items: [play("1", Date.now() - hour, names)], choices, kept: "1y" },
    }),
  });
  start("/activity/history");
  const row = (await screen.findByRole("link", { name: ARABIC })).closest("li")!;
  expect(row.textContent).toMatch(new RegExp(`S5 E1 · “${HEBREW}” · ${ARABIC}`));
  expect(leftToRight(row)).toEqual([]);
});

test("in Activity's downloads, each name written right to left has its own direction", async () => {
  const item = {
    id: "c1",
    work: "w1",
    title: HEBREW,
    show: ARABIC,
    profile: { id: "pa", name: HEBREW },
    device: { id: "d1", name: ARABIC, seen: new Date().toISOString() },
    size: "720p",
    state: "converting",
    progress: 0.42,
    left_ms: 12 * 60_000,
    asked: new Date().toISOString(),
  };
  signedIn({
    "GET /api/v1/activity/downloads": () => ({
      status: 200,
      body: { items: [item], in_use_bytes: 1, budget_bytes: 9 },
    }),
    "GET /api/v1/activity/downloads/count": () => ({ status: 200, body: { count: 1 } }),
  });
  start("/activity/downloads");
  await screen.findAllByText(ARABIC);
  expect(leftToRight(screen.getByRole("main"))).toEqual([]);
});
