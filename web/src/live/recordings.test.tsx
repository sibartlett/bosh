// Live TV's recordings (specs/web.md#live-tv, "Recording"): Record and
// Record series from a program's detail, the mark in the guide, the rule
// dialog, Recordings with its conflicts, what was recorded and the rules,
// what a member sees beside an administrator, and the event stream.
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { closeLive } from "../player/store";
import { forgetShellShown } from "../shell/Shell";
import { broken, held } from "../forms/testing";
import { at, events, me, noConnection, serve, start, UNREACHABLE, type Route } from "../testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.live(), pages.player()]);

const member = { account: { id: "a", name: "Sam" }, profile: { id: "p", name: "Sam", role: "member" } };
const HOUR = 3_600_000;

const channel = (n: number, more: Record<string, unknown> = {}) => ({
  id: `ch${n}`,
  name: n === 101 ? "Seven" : n === 102 ? "Drama Box" : `Channel ${n}`,
  number: String(n),
  logo: false,
  offline: false,
  favorite: false,
  group: "g1",
  quality: "hd",
  ...more,
});

/** Later today: Silo on 101 from the hour after next, a film on 102. */
const tonight = (() => {
  const d = new Date(Date.now() + 2 * HOUR);
  d.setMinutes(0, 0, 0);
  return d.getTime();
})();
const tonightTime = new Date(tonight).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
const silo = {
  title: "Silo",
  subtitle: "The Book",
  season: 2,
  episode: 7,
  start: tonight,
  stop: tonight + HOUR,
  categories: ["Drama"],
  movie: false,
  live: false,
  new: true,
  work: "w-silo-2-7",
};
const film = {
  title: "Heart of the Beast",
  start: tonight,
  stop: tonight + 2 * HOUR,
  categories: ["Movie"],
  movie: true,
  live: false,
  new: false,
  year: 2023,
};
const nowOn = {
  title: "News",
  start: Date.now() - 10 * 60_000,
  stop: Date.now() + 50 * 60_000,
  categories: [],
  movie: false,
  live: true,
  new: false,
};

function guideRows() {
  return {
    rows: [
      { channel: channel(101), programs: [nowOn, silo] },
      { channel: channel(102), programs: [film] },
    ],
    total: 2,
    next: null,
  };
}

const libraries = [
  { id: "lib-tv", name: "TV Shows", kind: "shows", hidden: false },
  { id: "lib-movies", name: "Movies", kind: "movies", hidden: false },
];

const rule = (more: Record<string, unknown> = {}) => ({
  id: "r1",
  profile: "p",
  profile_name: "Sam",
  library: "lib-tv",
  movie: false,
  kind: "program",
  title: "Silo",
  channel: "ch101",
  channel_name: "Seven",
  padding_before: 0,
  padding_after: 0,
  keep: "all",
  keep_latest: null,
  priority: "normal",
  created: 0,
  next: tonight,
  ...more,
});

const recording = (more: Record<string, unknown> = {}) => ({
  id: "rec1",
  profile: "p",
  profile_name: "Sam",
  library: "lib-tv",
  channel: "ch101",
  channel_name: "Seven",
  program_start: tonight,
  program_stop: tonight + HOUR,
  start: tonight,
  stop: tonight + HOUR,
  title: "Silo",
  subtitle: "The Book",
  season: 2,
  episode: 7,
  state: "scheduled",
  conflicts: [],
  incomplete: false,
  rule: "r1",
  ...more,
});

/** What stopping a recording answers: the rule that went with it, a one-off's. */
const stopped = (gone: ReturnType<typeof rule> | null = null) => ({ status: 200, body: { rule: gone } });

/** Signed in to a lineup of two channels, recording, with what's given winning. */
function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/server/settings": () => ({ status: 200, body: { name: "Bosh", country: "GB", language: "en" } }),
    "GET /api/v1/live/groups": () => ({
      status: 200,
      body: {
        favorites: 0,
        recent: 0,
        items: [{ id: "g1", name: "Entertainment", channels: 2, pinned: false, region: null, start_here: false }],
      },
    }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: [], pinned: false },
    }),
    "GET /api/v1/live/guide": () => ({ status: 200, body: guideRows() }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/recordings": () => ({ status: 200, body: { items: [] } }),
    // Administration, whose confirmation has lapsed: Live TV never asks for it.
    "GET /api/v1/accounts": () => ({
      status: 403,
      body: { code: "confirmation_required", message: "Confirm it's you." },
    }),
    "GET /api/v1/works/w-silo-2-7": () => ({
      status: 404,
      body: { code: "not_found", message: "There's nothing here." },
    }),
    ...routes,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  act(() => closeLive());
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  forgetShellShown();
});

async function openSilo() {
  start("/live");
  await userEvent.click(await screen.findByRole("gridcell", { name: /^Silo, .*S2 E7/ }));
  return screen.findByRole("dialog", { name: "Silo" });
}

test("Record makes a rule of one for the program, then the detail says when it records, with options and Don't record", async () => {
  let made = false;
  const sent = signedIn({
    "POST /api/v1/live/rules": () => {
      made = true;
      return { status: 201, body: rule() };
    },
    // After the schedule: the program is marked while the rest is still read.
    "GET /api/v1/live/rules": async () => {
      await new Promise((done) => setTimeout(done, 30));
      return { status: 200, body: { items: made ? [rule()] : [] } };
    },
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: made ? [recording()] : [] } }),
    "DELETE /api/v1/live/recordings/rec1": () => {
      made = false;
      return stopped(rule());
    },
  });
  const dialog = await openSilo();
  const focused = (name: string) =>
    waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole("button", { name })));
  // What the library has: the episode isn't in it.
  expect(
    await within(dialog).findByText("This episode isn’t in your library yet. A recording would be its copy."),
  ).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Record" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/live/rules")?.body).toEqual({
      kind: "program",
      channel: "ch101",
      start: tonight,
      library: "lib-tv",
      only_this_channel: true,
    }),
  );
  expect(await within(dialog).findByText(new RegExp(`^Records .* at ${tonightTime}`))).toBeTruthy();
  expect(await within(dialog).findByRole("button", { name: "Recording options" })).toBeTruthy();
  expect(within(dialog).queryByRole("button", { name: "Record" })).toBeNull();
  await focused("Recording options");
  await userEvent.click(within(dialog).getByRole("button", { name: "Don’t record" }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/live/recordings/rec1")).toBe(true));
  expect(await within(dialog).findByRole("button", { name: "Record" })).toBeTruthy();
  await focused("Record");
});

test("Record series opens the rule dialog on the series, and New episodes only makes a new-only rule", async () => {
  const sent = signedIn({
    "POST /api/v1/live/rules": () => ({ status: 201, body: rule({ kind: "new", channel: null }) }),
  });
  const dialog = await openSilo();
  await userEvent.click(within(dialog).getByRole("button", { name: "Record series" }));
  const editor = await screen.findByRole("dialog", { name: "Record" });
  // Opening, focus is on the chosen kind.
  expect(document.activeElement).toBe(within(editor).getByRole("radio", { name: "The series" }));
  await userEvent.click(within(editor).getByRole("radio", { name: /New episodes only/ }));
  await userEvent.selectOptions(within(editor).getByRole("combobox", { name: "End late" }), "5");
  await userEvent.click(within(editor).getByRole("radio", { name: "Low" }));
  await userEvent.click(within(editor).getByRole("button", { name: "Record the series" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/live/rules")?.body).toEqual({
      kind: "new",
      channel: "ch101",
      start: tonight,
      library: "lib-tv",
      only_this_channel: false,
      padding_before: 0,
      padding_after: 300,
      keep: "all",
      keep_latest: null,
      priority: "low",
    }),
  );
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Record" })).toBeNull());
  expect(await screen.findByText("Recording the series: Silo.")).toBeTruthy();
});

test("recording from an offline channel says it's offline, by name", async () => {
  signedIn({
    "GET /api/v1/live/guide": () => {
      const guide = guideRows();
      guide.rows[0]!.channel = channel(101, { offline: true });
      return { status: 200, body: guide };
    },
  });
  await userEvent.click(within(await openSilo()).getByRole("button", { name: "Record series" }));
  const editor = await screen.findByRole("dialog", { name: "Record" });
  expect(within(editor).getByText(/ on 101 Seven/).textContent).toMatch(/101 Seven Offline$/);
});

test("a film is recorded as a movie, into a movies library, and a matched one in the library says so", async () => {
  const sent = signedIn({
    "GET /api/v1/live/guide": () => ({
      status: 200,
      body: { rows: [{ channel: channel(102), programs: [{ ...film, work: "w-beast" }] }], total: 1, next: null },
    }),
    "GET /api/v1/works/w-beast": () => ({
      status: 200,
      body: { id: "w-beast", kind: "movie", title: "Heart of the Beast", available: true, show: null },
    }),
    "POST /api/v1/live/rules": () => ({ status: 201, body: rule({ title: "Heart of the Beast" }) }),
  });
  start("/live");
  await userEvent.click(await screen.findByRole("gridcell", { name: /^Heart of the Beast/ }));
  const dialog = await screen.findByRole("dialog", { name: "Heart of the Beast" });
  expect(await within(dialog).findByText("Already in your library.")).toBeTruthy();
  expect(within(dialog).getByRole("link", { name: "Heart of the Beast in your library" }).getAttribute("href")).toBe(
    "/works/w-beast",
  );
  expect(within(dialog).queryByRole("button", { name: "Record series" })).toBeNull();
  await userEvent.click(within(dialog).getByRole("button", { name: "Record this movie" }));
  await waitFor(() =>
    expect((sent.find((s) => s.route === "POST /api/v1/live/rules")?.body as { library: string }).library).toBe(
      "lib-movies",
    ),
  );
});

test("the guide marks what records: a filled dot while it records, a ring when it's to come, with the words in its name", async () => {
  signedIn({
    "GET /api/v1/live/schedule": () => ({
      status: 200,
      body: {
        items: [
          recording(),
          recording({
            id: "rec0",
            program_start: nowOn.start,
            program_stop: nowOn.stop,
            start: nowOn.start,
            stop: nowOn.stop,
            title: "News",
            state: "recording",
          }),
        ],
      },
    }),
  });
  start("/live");
  const silo = await screen.findByRole("gridcell", { name: new RegExp(`^Silo, .*Records .* at ${tonightTime}`) });
  expect(silo.querySelector(".lv-dot.is-due")).toBeTruthy();
  const news = await screen.findByRole("gridcell", { name: /^News, .*Recording now, until/ });
  expect(news.querySelector(".lv-dot.is-now")).toBeTruthy();
});

test("a member who doesn't record has no Recordings tab and no Record, and its address goes back to the guide", async () => {
  signedIn({ "GET /api/v1/live/rules": () => ({ status: 403, body: { code: "forbidden", message: "No." } }) }, member);
  const dialog = await openSilo();
  expect(within(dialog).queryByRole("button", { name: "Record" })).toBeNull();
  expect(screen.queryByRole("link", { name: "Recordings" })).toBeNull();
  await userEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  cleanup();
  forgetShellShown();
  signedIn({ "GET /api/v1/live/rules": () => ({ status: 403, body: { code: "forbidden", message: "No." } }) }, member);
  start("/live/recordings");
  await waitFor(() => expect(at.current).toBe("/live"));
});

test("Coming up puts a conflict first: what will be missed, what took it (another's only as another recording), and raising the priority", async () => {
  const missed = recording({
    id: "rec2",
    title: "The Night Desk",
    subtitle: null,
    season: 1,
    episode: 5,
    channel: "ch102",
    channel_name: "Drama Box",
    rule: "r2",
    state: "conflict",
    reason: "conflict",
    shortage: { at: tonight + HOUR / 4, required: 3, available: 2 },
    conflicts: [
      { recording: "rec1", title: "Silo", channel_name: "Seven", yours: true },
      { recording: null, title: null, channel_name: null, yours: false },
    ],
  });
  let priority = "normal";
  const sent = signedIn(
    {
      "GET /api/v1/live/rules": () => ({
        status: 200,
        body: {
          items: [rule(), rule({ id: "r2", title: "The Night Desk", kind: "series", channel: "ch102", priority })],
        },
      }),
      "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording(), missed] } }),
      "GET /api/v1/live/recordings/rec2": () => ({
        status: 200,
        body: { ...missed, priority_preview: { priority: "high", records: true, displaced: ["Silo"], anonymous: 1 } },
      }),
      "PATCH /api/v1/live/rules/r2": (body) => {
        priority = (body as { priority: string }).priority;
        return { status: 200, body: rule({ id: "r2", title: "The Night Desk", kind: "series", priority }) };
      },
    },
    member,
  );
  start("/live/recordings");
  const clash = await screen.findByRole("region", { name: /The Night Desk will be missed/ });
  const summary = within(clash).getByRole("button", { name: /The Night Desk will be missed/ });
  expect(summary.getAttribute("aria-expanded")).toBe("false");
  await userEvent.click(summary);
  expect(summary.getAttribute("aria-expanded")).toBe("true");
  expect(within(clash).getByText("Another recording")).toBeTruthy();
  expect(within(clash).getByText(/Another profile’s recording/)).toBeTruthy();
  expect(summary.textContent).toContain("3 recordings, 2 connections");
  // A member can't add a connection: they ask.
  expect(within(clash).queryByRole("link", { name: /Add a connection/ })).toBeNull();
  expect(within(clash).getByText("Ask for another connection")).toBeTruthy();
  await userEvent.click(within(clash).getByRole("button", { name: /Raise The Night Desk’s priority/ }));
  const preview = await screen.findByRole("dialog", { name: /Raise The Night Desk/ });
  expect(await within(preview).findByText("The Night Desk will record.")).toBeTruthy();
  expect(within(preview).getByText("Silo will be missed.")).toBeTruthy();
  expect(within(preview).getByText("Another profile’s recording will be missed.")).toBeTruthy();
  expect(sent.some((s) => s.route.startsWith("PATCH"))).toBe(false);
  await userEvent.click(within(preview).getByRole("button", { name: "Raise priority" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/live/rules/r2")?.body).toEqual({ priority: "high" }),
  );
  expect(await screen.findByText("The Night Desk is high priority now.", { selector: ".lv-notice span" })).toBeTruthy();
  // Undo puts the old priority back.
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/live/rules/r2").map((s) => s.body)).toEqual([
      { priority: "high" },
      { priority: "normal" },
    ]),
  );
  expect(
    await screen.findByText("The Night Desk is back to normal priority.", { selector: ".lv-notice span" }),
  ).toBeTruthy();
  // The schedule, by day, with the one to come marked by a ring.
  const rows = screen.getAllByRole("listitem").filter((li) => li.classList.contains("lv-srow"));
  expect(rows.map((r) => within(r).getByText(/Silo|The Night Desk/, { selector: "strong" }).textContent)).toEqual([
    "Silo",
    "The Night Desk",
  ]);
  expect(within(rows[0]!).getByText("Scheduled")).toBeTruthy();
  expect(within(rows[1]!).getByText(/Will be missed/)).toBeTruthy();
  // Its airing points back to the conflict, which it opens and focuses.
  await userEvent.click(within(rows[1]!).getByRole("button", { name: /see above/ }));
  await waitFor(() => expect(document.activeElement).toBe(clash));
  expect(
    within(clash)
      .getByRole("button", { name: /The Night Desk will be missed/ })
      .getAttribute("aria-expanded"),
  ).toBe("true");
});

test("a shared channel counts once and a raise that won't help can be canceled", async () => {
  const missed = recording({
    state: "conflict",
    reason: "conflict",
    shortage: { at: tonight, required: 2, available: 1 },
    conflicts: [{ yours: false }, { yours: false }],
  });
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ priority: "normal" })] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [missed] } }),
    "GET /api/v1/live/recordings/rec1": () => ({
      status: 200,
      body: { ...missed, priority_preview: { priority: "high", records: false, anonymous: 0, displaced: [] } },
    }),
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: /3 recordings, 2 channels, 1 connection/ }));
  const trigger = screen.getByRole("button", { name: /Raise Silo’s priority/ });
  await userEvent.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: /Raise Silo/ });
  expect(await within(dialog).findByText("Silo will still be missed.")).toBeTruthy();
  expect(within(dialog).getByRole("button", { name: "Change the rule" })).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(document.activeElement).toBe(trigger));
  await userEvent.click(trigger);
  const again = await screen.findByRole("dialog", { name: /Raise Silo/ });
  await userEvent.click(await within(again).findByRole("button", { name: "Change the rule" }));
  expect(await screen.findByRole("dialog", { name: "Recording rule" })).toBeTruthy();
  expect(sent.some((s) => s.route.startsWith("PATCH"))).toBe(false);
});

test("a channel with no feed doesn't suggest raising priority or buying connections", async () => {
  signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () => ({
      status: 200,
      body: { items: [recording({ state: "conflict", reason: "no_feed" })] },
    }),
  });
  start("/live/recordings");
  const clash = await screen.findByRole("region", { name: /Silo will be missed/ });
  await userEvent.click(within(clash).getByRole("button", { name: /Silo will be missed/ }));
  expect(within(clash).getByText(/The channel has no feed to record from\./)).toBeTruthy();
  expect(within(clash).queryByRole("button", { name: /Raise/ })).toBeNull();
  expect(within(clash).queryByRole("link", { name: /Add a connection/ })).toBeNull();
  expect(within(clash).getByRole("button", { name: /Change the rule/ })).toBeTruthy();
});

test("an administrator's guide, with the confirmation lapsed, asks for no password and reads no accounts", async () => {
  const theirs = recording({ id: "rec3", profile: "q", profile_name: "Priya", rule: "r3" });
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({
      status: 200,
      body: { items: [rule(), rule({ id: "r3", profile: "q", profile_name: "Priya" })] },
    }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording(), theirs] } }),
  });
  const dialog = await openSilo();
  expect(await within(dialog).findByRole("button", { name: /Recording options/ })).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: /Recording options/ }));
  expect(await screen.findByRole("dialog", { name: "Recording rule" })).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Confirm it's you" })).toBeNull();
  expect(sent.some((s) => s.route === "GET /api/v1/accounts")).toBe(false);
});

test("an administrator sees everyone's recordings and rules, with whose they are, and may add a connection", async () => {
  const theirs = recording({
    id: "rec3",
    profile: "q",
    profile_name: "Priya",
    rule: "r3",
    title: "Ted Lasso",
    state: "conflict",
    reason: "conflict",
    conflicts: [{ recording: "rec1", title: "Silo", channel_name: "Seven", yours: false }],
  });
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({
      status: 200,
      body: {
        items: [
          rule(),
          rule({ id: "r3", profile: "q", profile_name: "Priya", title: "Ted Lasso", kind: "series", priority: "low" }),
        ],
      },
    }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording(), theirs] } }),
  });
  start("/live/recordings");
  const clash = await screen.findByRole("region", { name: /Ted Lasso will be missed/ });
  expect(await within(clash).findByText(/Priya’s rule, low priority/)).toBeTruthy();
  expect(
    within(clash)
      .getByRole("link", { name: /Add a connection/ })
      .getAttribute("href"),
  ).toBe("/settings/live-tv");
  expect(await screen.findByText(/· Seven · Priya’s rule$/)).toBeTruthy();
  await userEvent.click(screen.getByRole("link", { name: /Rules/ }));
  await waitFor(() => expect(at.current).toBe("/live/recordings/rules"));
  expect(await screen.findByText(/Keeps all · Priya’s/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: /Ted Lasso/ }));
  const editor = await screen.findByRole("dialog", { name: "Recording rule" });
  expect(within(editor).getByText("Priya’s rule. As an administrator, you can change it.")).toBeTruthy();
  expect(within(editor).getByRole("radio", { name: /^Each until Priya has watched it/ })).toBeTruthy();
  // Named from the answers: the accounts, an administration read, are never asked for.
  expect(screen.queryByRole("dialog", { name: "Confirm it's you" })).toBeNull();
  expect(sent.some((s) => s.route === "GET /api/v1/accounts")).toBe(false);
});

test("a rule is changed from the rules list, and stopped after asking in place", async () => {
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({
      status: 200,
      body: { items: [rule({ kind: "series", channel: null, keep: "latest", keep_latest: 5 })] },
    }),
    "PATCH /api/v1/live/rules/r1": (body) => ({ status: 200, body: rule({ kind: "series", ...(body as object) }) }),
    "DELETE /api/v1/live/rules/r1": () => ({ status: 204 }),
  });
  start("/live/recordings/rules");
  await userEvent.click(await screen.findByRole("button", { name: /Silo.*Every episode · Any channel/ }));
  let editor = await screen.findByRole("dialog", { name: "Recording rule" });
  expect(within(editor).getByRole("radio", { name: /The latest/ })).toHaveProperty("checked", true);
  await userEvent.click(within(editor).getByRole("radio", { name: /Each until you’ve watched it/ }));
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  await userEvent.click(within(editor).getByRole("button", { name: "Save" }));
  await waitFor(() =>
    // Nothing else, which someone else may have changed since.
    expect(sent.find((s) => s.route === "PATCH /api/v1/live/rules/r1")?.body).toEqual({
      keep: "watched",
      keep_latest: null,
      priority: "high",
    }),
  );
  await userEvent.click(await screen.findByRole("button", { name: /Silo/ }));
  editor = await screen.findByRole("dialog", { name: "Recording rule" });
  await userEvent.click(within(editor).getByRole("button", { name: "Stop recording this series…" }));
  expect(sent.some((s) => s.route === "DELETE /api/v1/live/rules/r1")).toBe(false);
  const yes = within(editor).getByRole("button", { name: "Yes, stop it: what it recorded stays" });
  expect(document.activeElement).toBe(yes);
  await userEvent.click(yes);
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/live/rules/r1")).toBe(true));
});

test("saving a rule sends each choice changed, and how many the latest are with it", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [...libraries, { ...libraries.find((l) => l.kind === "shows")!, id: "lib-more", name: "More" }] },
    }),
    "PATCH /api/v1/live/rules/r1": () => ({ status: 200, body: rule({ kind: "series" }) }),
    "GET /api/v1/live/rules": () => ({
      status: 200,
      body: { items: [rule({ kind: "series", channel: null, padding_before: 90, keep: "latest", keep_latest: 5 })] },
    }),
  });
  start("/live/recordings/rules");
  await userEvent.click(await screen.findByRole("button", { name: /Silo.*Every episode · Any channel/ }));
  const editor = await screen.findByRole("dialog", { name: "Recording rule" });
  await userEvent.click(within(editor).getByRole("radio", { name: "Only the channel it was made from" }));
  await userEvent.selectOptions(within(editor).getByLabelText("End late"), "10");
  await userEvent.selectOptions(within(editor).getByLabelText("How many to keep"), "3");
  await userEvent.selectOptions(within(editor).getByLabelText(/^Goes into/), "lib-more");
  await userEvent.click(within(editor).getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/live/rules/r1")?.body).toEqual({
      library: "lib-more",
      only_this_channel: true,
      padding_after: 600,
      keep: "latest",
      keep_latest: 3,
    }),
  );
});

/** The rule dialog of a series whose library isn't among those the page has. */
async function openOffList(more: Record<string, unknown> = {}, items: unknown[] = libraries) {
  const series = rule({ kind: "series", channel: null, library: "lib-old", ...more });
  const sent = signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items } }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [series] } }),
    "PATCH /api/v1/live/rules/r1": () => ({ status: 200, body: series }),
  });
  start("/live/recordings/rules");
  await userEvent.click(await screen.findByRole("button", { name: /Silo.*Every episode · Any channel/ }));
  const editor = await screen.findByRole("dialog", { name: "Recording rule" });
  return { editor, saved: () => sent.filter((s) => s.route.startsWith("PATCH")).map((s) => s.body) };
}

test("a rule whose library was removed shows none chosen, says so, and asks for one before it's saved", async () => {
  // One left that fits, which isn't the rule's.
  const { editor, saved } = await openOffList({ reason: "library_gone" });
  const select = await within(editor).findByLabelText<HTMLSelectElement>(/^Goes into/);
  const save = within(editor).getByRole("button", { name: "Save" });
  const gone = within(editor).getByText(/^The library this rule used was removed/);
  expect(select.selectedOptions[0]!.text).toBe("Choose a library");
  expect(select.getAttribute("aria-describedby")).toBe(gone.parentElement!.id);
  expect(save.getAttribute("aria-disabled")).toBe("true");

  // Another change alone doesn't move it to the one left.
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  // Once the error is drawn, so there's room for it clear of the foot.
  const drawn = vi.fn(() => within(editor).queryByText("Choose a library.") !== null);
  select.addEventListener("focus", drawn);
  await userEvent.click(save);
  const error = within(editor).getByText("Choose a library.");
  expect(drawn).toHaveReturnedWith(true);
  expect(select.getAttribute("aria-describedby")).toContain(error.id);
  expect(select.getAttribute("aria-invalid")).toBe("true");
  expect(document.activeElement).toBe(select);
  expect(saved()).toEqual([]);

  await userEvent.selectOptions(select, "lib-tv");
  expect(within(editor).queryByText("Choose a library.")).toBeNull();
  await userEvent.click(save);
  await waitFor(() => expect(saved()).toEqual([{ library: "lib-tv", priority: "high" }]));
});

test.each([
  { title: "Film Night", movie: true, offers: "Movies" },
  { title: "Quiz Night", movie: false, offers: "TV Shows" },
])("a one-off of $title whose library was removed offers only those it can go into", async (one) => {
  const gone = rule({ title: one.title, movie: one.movie, library: "lib-old", reason: "library_gone", next: null });
  signedIn({ "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [gone] } }) });
  start("/live/recordings/rules");
  await userEvent.click(await screen.findByRole("button", { name: new RegExp(`^${one.title}`) }));
  const editor = await screen.findByRole("dialog", { name: "Recording rule" });
  const select = await within(editor).findByLabelText<HTMLSelectElement>(/^Goes into/);
  await waitFor(() => expect([...select.options].map((o) => o.text)).toEqual(["Choose a library", one.offers]));
});

test("the rules say which one's library was removed, in place of when it records next", async () => {
  const items = [rule({ reason: "library_gone", next: null }), rule({ id: "r2", title: "News", next: null })];
  signedIn({ "GET /api/v1/live/rules": () => ({ status: 200, body: { items } }) });
  start("/live/recordings/rules");
  const gone = await screen.findByRole("button", { name: /^Silo.*Records nothing\s*Library removed$/ });
  expect(within(gone).queryByText("Next")).toBeNull();
  expect(within(gone).queryByText("Not in the guide yet")).toBeNull();
  expect(screen.getByRole("button", { name: /^News.*Next\s*Not in the guide yet$/ })).toBeTruthy();
});

test("a rule whose library was removed, with none left that fits, can't be saved", async () => {
  const { editor } = await openOffList({ reason: "library_gone" }, []);
  expect(await within(editor).findByText(/^There’s no shows library to record into/)).toBeTruthy();
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  expect(within(editor).getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
});

test("a rule into a library its person doesn't see shows none chosen, and keeps it as something else is saved", async () => {
  const { editor, saved } = await openOffList();
  const select = await within(editor).findByLabelText<HTMLSelectElement>(/^Goes into/);
  expect(select.selectedOptions[0]!.text).toBe("Choose a library");
  expect(within(editor).queryByText(/was removed/)).toBeNull();
  // Chosen, and put back as it was.
  await userEvent.selectOptions(select, "lib-tv");
  await userEvent.selectOptions(select, "Choose a library");
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  await userEvent.click(within(editor).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(saved()).toEqual([{ priority: "high" }]));
});

test("a rule being stopped can't be saved, nor one being saved stopped", async () => {
  const save = held();
  const stop = held();
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ kind: "series", channel: null })] } }),
    "PATCH /api/v1/live/rules/r1": save.route,
    "DELETE /api/v1/live/rules/r1": stop.route,
  });
  const changes = () => sent.map((s) => s.route).filter((route) => route.endsWith("/live/rules/r1"));
  start("/live/recordings/rules");
  await userEvent.click(await screen.findByRole("button", { name: /Silo.*Every episode · Any channel/ }));
  const editor = await screen.findByRole("dialog", { name: "Recording rule" });
  const button = (name: string) => within(editor).getByRole<HTMLButtonElement>("button", { name });
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));

  // Saving: the stop waits.
  await userEvent.click(button("Save"));
  await waitFor(() => expect(changes()).toEqual(["PATCH /api/v1/live/rules/r1"]));
  expect(button("Stop recording this series…").disabled).toBe(true);
  await save.answer(broken);
  await waitFor(() => expect(button("Stop recording this series…").disabled).toBe(false));

  // Stopping: neither Save nor Enter in a field sends the changes.
  await userEvent.click(button("Stop recording this series…"));
  await userEvent.click(button("Yes, stop it: what it recorded stays"));
  await waitFor(() => expect(changes()).toHaveLength(2));
  expect(button("Save").disabled).toBe(true);
  fireEvent.submit(editor.querySelector("form")!);
  await userEvent.click(button("Save"));
  expect(changes()).toEqual(["PATCH /api/v1/live/rules/r1", "DELETE /api/v1/live/rules/r1"]);
  await stop.answer({ status: 204 });
  await waitFor(() => expect(editor.isConnected).toBe(false));
});

test("a rule changed and backed out of asks first; unchanged, it closes at once", async () => {
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({
      status: 200,
      body: { items: [rule({ kind: "series", channel: null, keep: "latest", keep_latest: 5 })] },
    }),
  });
  start("/live/recordings/rules");
  const row = await screen.findByRole("button", { name: /Silo.*Every episode · Any channel/ });
  await userEvent.click(row);
  let editor = await screen.findByRole("dialog", { name: "Recording rule" });
  await userEvent.click(within(editor).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Recording rule" })).toBeNull());
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();

  await userEvent.click(row);
  editor = await screen.findByRole("dialog", { name: "Recording rule" });
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  // A TV remote's Back sends the dialog cancel, as Escape does.
  act(() => void editor.dispatchEvent(new Event("cancel", { cancelable: true })));
  const ask = await screen.findByRole("dialog", { name: "Discard changes?" });
  expect(document.activeElement).toBe(within(ask).getByRole("button", { name: "Keep editing" }));
  await userEvent.click(within(ask).getByRole("button", { name: "Keep editing" }));
  expect(within(editor).getByRole("radio", { name: "High" })).toHaveProperty("checked", true);
  await userEvent.click(within(editor).getByRole("button", { name: "Close" }));
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Discard changes?" })).getByRole("button", {
      name: "Discard changes",
    }),
  );
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Recording rule" })).toBeNull());
  expect(sent.some((s) => s.route === "PATCH /api/v1/live/rules/r1")).toBe(false);
});

test("what was recorded is listed with what it became, and deleting one asks first", async () => {
  const deleted: string[] = [];
  const sent = signedIn({
    "GET /api/v1/live/recordings": () => ({
      status: 200,
      body: {
        items: [
          recording({
            id: "rec5",
            state: "recorded",
            start: tonight - 2 * 86_400_000,
            stop: tonight - 2 * 86_400_000 + HOUR,
            size: 2_400_000_000,
            work: "w-silo-2-6",
            copy: "c1",
          }),
          recording({
            id: "rec6",
            title: "Football",
            subtitle: null,
            season: null,
            episode: null,
            state: "missed",
            reason: "no_connection",
            start: tonight - 3 * 86_400_000,
            stop: tonight - 3 * 86_400_000 + HOUR,
          }),
        ],
      },
    }),
    "DELETE /api/v1/live/recordings/rec5": (_, url) => {
      deleted.push(url.search);
      return stopped();
    },
  });
  start("/live/recordings/recorded");
  const done = await screen.findByRole("link", { name: "Silo" });
  expect(done.getAttribute("href")).toBe("/works/w-silo-2-6");
  expect(screen.getByText("2.4 GB")).toBeTruthy();
  expect(screen.getByText("Missed")).toBeTruthy();
  expect(screen.getByText("No connection was free when it started.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Delete: Silo" }));
  const ask = await screen.findByRole("dialog", { name: "Delete the recording of Silo?" });
  expect(sent.some((s) => s.route === "DELETE /api/v1/live/recordings/rec5")).toBe(false);
  await userEvent.click(within(ask).getByRole("button", { name: "Delete" }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/live/recordings/rec5")).toBe(true));
  // Said to have ended, which a stop never says: the server deletes no finished recording without it.
  expect(deleted).toEqual(["?ended=true"]);

  // Play plays the recording's own copy, from its start; a missed one has none.
  expect(screen.queryByRole("button", { name: "Play: Football" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Play: Silo" }));
  expect(at.current).toBe("/play/w-silo-2-6");
  expect(at.state).toEqual({ title: "Silo", copy: "c1", start_ms: 0 });
});

test("what was recorded pages in as the list ends, counted on its tab; a page that fails says so and Show more asks again", async () => {
  let broken = true;
  const asked: string[] = [];
  const day = 86_400_000;
  signedIn({
    "GET /api/v1/live/recordings": (_, url) => {
      const after = url.searchParams.get("after") ?? "";
      asked.push(after);
      if (after === "n1" && broken) return { status: 500, body: { code: "internal", message: "The next page broke." } };
      return after === "n1"
        ? {
            status: 200,
            body: {
              total: 2,
              items: [recording({ id: "rec8", title: "Football", state: "missed", start: tonight - 4 * day })],
            },
          }
        : {
            status: 200,
            body: {
              total: 2,
              next: "n1",
              items: [
                recording({ id: "rec7", state: "recorded", start: tonight - 2 * day, stop: tonight - 2 * day + HOUR }),
              ],
            },
          };
    },
  });
  start("/live/recordings/recorded");
  expect(await screen.findByText("Silo")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Recorded2" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByText("The next page broke.")).toBeTruthy();
  expect(asked).toContain("n1");
  expect(screen.getByText("Silo")).toBeTruthy();
  broken = false;
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByText("Football")).toBeTruthy();
  expect(screen.queryByText("The next page broke.")).toBeNull();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
});

test("the schedule is asked again when the event stream says it changed", async () => {
  const stream = events();
  let state = "scheduled";
  signedIn({ "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording({ state })] } }) });
  start("/live/recordings");
  expect(await screen.findByText("Scheduled")).toBeTruthy();
  await waitFor(() => expect(stream.opened.some((s) => s.readyState === 1)).toBe(true));
  state = "recording";
  stream.send("recording_changed", { recording: "rec1", state: "recording" });
  expect(await screen.findByText("Recording now")).toBeTruthy();
});

test("stopping a one-off under way asks first, then sends one request, which its rule goes with", async () => {
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () => ({
      status: 200,
      body: {
        items: [recording({ state: "recording", start: Date.now() - 10 * 60_000, stop: Date.now() + 50 * 60_000 })],
      },
    }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(rule()),
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Stop: Silo" }));
  const ask = await screen.findByRole("dialog", { name: "Stop recording Silo?" });
  expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
  await userEvent.click(within(ask).getByRole("button", { name: "Stop recording" }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/live/recordings/rec1")).toBe(true));
  await waitFor(() => expect(ask.isConnected).toBe(false));
  const changes = sent.filter((s) => s.route.startsWith("DELETE")).map((s) => s.route);
  expect(changes).toEqual(["DELETE /api/v1/live/recordings/rec1"]);
});

/** The page's rules, read before the recording's was made, are without it, and it can't be read by itself. */
const noRules: Record<string, Route> = {
  "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [] } }),
  "GET /api/v1/live/rules/r1": () => broken,
};

test("a recording is stopped, and Undo makes its rule again, though neither its rule nor the schedule could be read before", async () => {
  let unread = false;
  const now = recording({ state: "recording", start: Date.now() - 10 * 60_000, stop: Date.now() + 50 * 60_000 });
  const sent = signedIn({
    ...noRules,
    "GET /api/v1/live/schedule": () => (unread ? broken : { status: 200, body: { items: [now] } }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(rule()),
    "POST /api/v1/live/recordings/rec1/restore": () => ({ status: 404, body: { code: "not_found" } }),
    "POST /api/v1/live/rules": () => ({ status: 201, body: rule({ id: "r2" }) }),
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Stop: Silo" }));
  const ask = await screen.findByRole("dialog", { name: "Stop recording Silo?" });
  unread = true;
  await userEvent.click(within(ask).getByRole("button", { name: "Stop recording" }));
  await waitFor(() => expect(ask.isConnected).toBe(false));
  expect(sent.filter((s) => s.route.startsWith("DELETE")).map((s) => s.route)).toEqual([
    "DELETE /api/v1/live/recordings/rec1",
  ]);
  expect(await screen.findByText(/^Stopped recording Silo/, { selector: ".lv-notice span" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/live/rules")?.body).toMatchObject({
      kind: "program",
      channel: "ch101",
      start: tonight,
    }),
  );
  expect(sent.some((s) => s.route === "GET /api/v1/live/rules/r1")).toBe(false);
});

test("an airing that's gone while its rule can't be read isn't said not to record", async () => {
  signedIn({
    ...noRules,
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording()] } }),
    "DELETE /api/v1/live/recordings/rec1": () => ({ status: 404, body: { code: "not_found", message: "Not found." } }),
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: /^(Skip this one|Don’t record): Silo/ }));
  expect((await screen.findAllByText("Something went wrong.")).length).toBeGreaterThan(0);
  expect(screen.queryByText(/^Won’t record/)).toBeNull();
  expect(screen.queryByText("Not found.")).toBeNull();
});

const notFound = { status: 404, body: { code: "not_found", message: "Not found." } };

test.each([
  ["gone, its rule with it,", notFound, notFound],
  ["stopped already, its rule with it,", stopped(), notFound],
  ["stopped already, its rule unreadable,", stopped(), broken],
])("an airing that's %s has no Undo that can't work", async (_, answer, ruleAnswer) => {
  signedIn({
    ...noRules,
    "GET /api/v1/live/rules/r1": () => ruleAnswer,
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording()] } }),
    "DELETE /api/v1/live/recordings/rec1": () => answer,
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: /^(Skip this one|Don’t record): Silo/ }));
  expect(await screen.findByText("Won’t record Silo.", { selector: ".lv-notice span" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

/** Recordings with Silo recording and a film after it, asked whether to stop Silo. */
async function askToStop(more: Record<string, Route> = {}) {
  const now = recording({ state: "recording", start: Date.now() - 10 * 60_000, stop: Date.now() + 50 * 60_000 });
  const later = recording({ id: "rec2", title: "Heart of the Beast", rule: "r2" });
  const server = { items: [now, later] };
  const stream = events();
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: server.items } }),
    ...more,
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Stop: Silo" }));
  const ask = await screen.findByRole("dialog", { name: "Stop recording Silo?" });
  await waitFor(() => expect(stream.opened.some((s) => s.readyState === 1)).toBe(true));
  return { server, sent, stream, ask, later, deletes: () => sent.filter((s) => s.route.startsWith("DELETE")) };
}

test("Recordings keeps Stop recording? as the recording ends, and says so", async () => {
  const { server, stream, ask, later, deletes } = await askToStop();
  server.items = [later];
  stream.send("recording_changed", { recording: "rec1", state: "recorded" });
  expect(await within(ask).findByText(/^This recording has already ended/)).toBeTruthy();
  // Its row has gone from under it.
  expect(document.querySelectorAll(".lv-srow").length).toBe(1);
  expect(within(ask).queryByRole("button", { name: "Stop recording" })).toBeNull();
  await userEvent.click(within(ask).getByRole("button", { name: "Close" }));
  await waitFor(() => expect(ask.isConnected).toBe(false));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /Heart of the Beast$/ })));
  expect(deletes()).toEqual([]);
});

test("Recordings leaves alone a recording that ended without the page hearing of it", async () => {
  const { server, ask, later, deletes } = await askToStop();
  server.items = [later];
  await userEvent.click(within(ask).getByRole("button", { name: "Stop recording" }));
  expect(await within(ask).findByText(/^This recording has already ended/)).toBeTruthy();
  expect(deletes()).toEqual([]);
});

test("Stop recording? says the recording has ended when the server refuses to stop it", async () => {
  // It ends once the schedule was read, which still has it recording.
  const words = "This recording has already ended, so there's nothing to stop.";
  const { ask, deletes } = await askToStop({
    "DELETE /api/v1/live/recordings/rec1": () => ({
      status: 422,
      body: { code: "invalid", message: words, details: { fields: { id: words }, reason: "recording_ended" } },
    }),
  });
  await userEvent.click(within(ask).getByRole("button", { name: "Stop recording" }));
  expect(await within(ask).findByText(/^This recording has already ended/)).toBeTruthy();
  expect(within(ask).queryByRole("alert")).toBeNull();
  // Nothing else was asked for: its rule stays with it.
  expect(deletes().map((s) => s.route)).toEqual(["DELETE /api/v1/live/recordings/rec1"]);
  expect(within(ask).queryByRole("button", { name: "Stop recording" })).toBeNull();
  await userEvent.click(within(ask).getByRole("button", { name: "Close" }));
  await waitFor(() => expect(ask.isConnected).toBe(false));
  expect(screen.queryByText(/^Stopped recording/)).toBeNull();
});

test("skipping an airing that ended unheard says so, and its row goes", async () => {
  const words = "This recording has already ended, so there's nothing to stop.";
  const late = recording({ start: Date.now() - 60 * 60_000, stop: Date.now() - 60_000 });
  let items = [late];
  signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ kind: "series" })] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items } }),
    "DELETE /api/v1/live/recordings/rec1": () => {
      items = [];
      return {
        status: 422,
        body: { code: "invalid", message: words, details: { fields: { id: words }, reason: "recording_ended" } },
      };
    },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Skip this one: Silo" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Skip this one: Silo" })).toBeNull());
  expect((await screen.findAllByText(/^This recording has already ended/)).length).toBeGreaterThan(0);
});

test("a program's detail keeps Stop recording? as the program and its recording end, then has focus on its title", async () => {
  const stream = events();
  let items = [
    recording({
      state: "recording",
      title: "News",
      program_start: nowOn.start,
      program_stop: nowOn.stop,
      start: nowOn.start,
      stop: nowOn.stop,
    }),
  ];
  signedIn({ "GET /api/v1/live/schedule": () => ({ status: 200, body: { items } }) });
  start("/live");
  await userEvent.click(await screen.findByRole("gridcell", { name: /^News, / }));
  const detail = await screen.findByRole("dialog", { name: "News" });
  await userEvent.click(await within(detail).findByRole("button", { name: "Stop" }));
  const ask = await screen.findByRole("dialog", { name: "Stop recording News?" });
  await waitFor(() => expect(stream.opened.some((s) => s.readyState === 1)).toBe(true));
  const real = Date.now;
  const later = vi.spyOn(Date, "now").mockImplementation(() => real() + HOUR);
  try {
    items = [];
    stream.send("recording_changed", { recording: "rec1", state: "recorded" });
    expect(await within(ask).findByText(/^This recording has already ended/)).toBeTruthy();
    await userEvent.click(within(ask).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(document.activeElement).toBe(within(detail).getByRole("heading", { name: "News" })));
  } finally {
    later.mockRestore();
  }
});

test("Don't record on a one-off says so at the top of Coming up, and Undo makes its rule again", async () => {
  let gone = false;
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({
      status: 200,
      body: { items: gone ? [] : [rule({ padding_after: 120, keep: "latest", keep_latest: 3, priority: "high" })] },
    }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: gone ? [] : [recording()] } }),
    "DELETE /api/v1/live/recordings/rec1": async () => {
      // Long enough to be drawn as it works, as a server's answers are.
      await new Promise((done) => setTimeout(done, 20));
      gone = true;
      return stopped(rule({ padding_after: 120, keep: "latest", keep_latest: 3, priority: "high" }));
    },
    "POST /api/v1/live/rules": async () => {
      await new Promise((done) => setTimeout(done, 20));
      gone = false;
      return { status: 201, body: rule() };
    },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Don’t record: Silo" }));
  expect(await screen.findByText("Won’t record Silo.", { selector: ".lv-notice span" })).toBeTruthy();
  // The row went, and the button with it: focus goes to what's near, as it does once Undo goes.
  const near = () => expect(document.querySelector("main")?.contains(document.activeElement)).toBe(true);
  await waitFor(near);
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/live/rules")?.body).toEqual({
      kind: "program",
      channel: "ch101",
      start: tonight,
      library: "lib-tv",
      only_this_channel: true,
      padding_before: 0,
      padding_after: 120,
      keep: "latest",
      keep_latest: 3,
      priority: "high",
    }),
  );
  expect(await screen.findByText("Silo records again.", { selector: ".lv-notice span" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  await waitFor(near);
});

test("Skip this one on a series says so, and Undo puts the airing back on its rule", async () => {
  let skipped = false;
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ kind: "series" })] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: skipped ? [] : [recording()] } }),
    "DELETE /api/v1/live/recordings/rec1": () => {
      skipped = true;
      return stopped();
    },
    "POST /api/v1/live/recordings/rec1/restore": () => {
      skipped = false;
      return { status: 200, body: { recording: recording({ id: "rec2" }) } };
    },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Skip this one: Silo" }));
  expect(await screen.findByText("Won’t record Silo.", { selector: ".lv-notice span" })).toBeTruthy();
  expect(sent.some((s) => s.route === "DELETE /api/v1/live/rules/r1")).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Silo records again.", { selector: ".lv-notice span" })).toBeTruthy();
  expect(sent.filter((s) => s.route === "POST /api/v1/live/recordings/rec1/restore")).toHaveLength(1);
  expect(await screen.findByRole("button", { name: "Skip this one: Silo" })).toBeTruthy();
});

test("Undo after a series' Stop waits for the stop to finish, then records the rest", async () => {
  let tries = 0;
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ kind: "series" })] } }),
    "GET /api/v1/live/schedule": () => ({
      status: 200,
      body: {
        items: [recording({ state: "recording", start: Date.now() - 10 * 60_000, stop: Date.now() + 50 * 60_000 })],
      },
    }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(),
    "POST /api/v1/live/recordings/rec1/restore": () => {
      tries += 1;
      if (tries === 1)
        return {
          status: 422,
          body: {
            code: "invalid",
            message: "It's still stopping. Try again in a moment.",
            details: { fields: { id: "It's still stopping. Try again in a moment." }, reason: "still_stopping" },
          },
        };
      return { status: 200, body: { recording: recording({ id: "rec2", state: "recording" }) } };
    },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Stop: Silo" }));
  const ask = await screen.findByRole("dialog", { name: "Stop recording Silo?" });
  await userEvent.click(within(ask).getByRole("button", { name: "Stop recording" }));
  expect(
    await screen.findByText("Stopped recording Silo. What it wrote is gone.", { selector: ".lv-notice span" }),
  ).toBeTruthy();
  expect(sent.some((s) => s.route === "DELETE /api/v1/live/rules/r1")).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  expect(
    await screen.findByText("Silo records again, from now.", { selector: ".lv-notice span" }, { timeout: 3000 }),
  ).toBeTruthy();
  expect(tries).toBe(2);
});

test("Undo after a one-off's Stop makes its rule again", async () => {
  let by = "r1";
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () => ({
      status: 200,
      body: {
        items: [
          recording({ rule: by, state: "recording", start: Date.now() - 10 * 60_000, stop: Date.now() + 50 * 60_000 }),
        ],
      },
    }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(rule()),
    "POST /api/v1/live/rules": () => {
      by = "r2";
      return { status: 201, body: rule({ id: "r2" }) };
    },
    // Still stopping once, then finished: its rule's gone, so nothing's put back.
    "POST /api/v1/live/recordings/rec1/restore": () =>
      sent.filter((s) => s.route.endsWith("/restore")).length === 1
        ? {
            status: 422,
            body: {
              code: "invalid",
              message: "It's still stopping. Try again in a moment.",
              details: { reason: "still_stopping" },
            },
          }
        : {
            status: 422,
            body: { code: "invalid", message: "Only a recording skipped or stopped can be put back." },
          },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Stop: Silo" }));
  const ask = await screen.findByRole("dialog", { name: "Stop recording Silo?" });
  await userEvent.click(within(ask).getByRole("button", { name: "Stop recording" }));
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  expect(
    await screen.findByText("Silo records again, from now.", { selector: ".lv-notice span" }, { timeout: 3000 }),
  ).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/live/rules")?.body).toMatchObject({
    kind: "program",
    channel: "ch101",
    start: tonight,
  });
  // Once its stop has finished, so the rule made again doesn't find the connection still held.
  const routes = sent.map((s) => s.route);
  expect(routes.filter((r) => r.endsWith("/restore"))).toHaveLength(2);
  expect(routes.lastIndexOf("POST /api/v1/live/recordings/rec1/restore")).toBeLessThan(
    routes.indexOf("POST /api/v1/live/rules"),
  );
});

test("a skip put back into a conflict says it will be missed, and a refusal that isn't a stop finishing is said at once", async () => {
  let restores = 0;
  signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ kind: "series" })] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording(), recording({ id: "rec2" })] } }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(),
    "DELETE /api/v1/live/recordings/rec2": () => stopped(),
    "POST /api/v1/live/recordings/rec1/restore": () => ({
      status: 200,
      body: { recording: recording({ state: "conflict" }) },
    }),
    "POST /api/v1/live/recordings/rec2/restore": () => {
      restores += 1;
      return {
        status: 422,
        body: {
          code: "invalid",
          message: "Only a recording skipped or stopped can be put back, while its program is still to end.",
          details: {
            fields: { id: "Only a recording skipped or stopped can be put back, while its program is still to end." },
          },
        },
      };
    },
  });
  start("/live/recordings");
  const skips = await screen.findAllByRole("button", { name: "Skip this one: Silo" });
  await userEvent.click(skips[0]!);
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  // A caution, not a success.
  expect(
    await screen.findByText("Put back Silo, but it will be missed.", { selector: ".lv-notice.caution span" }),
  ).toBeTruthy();
  // A new note is a new chance to undo.
  await userEvent.click(screen.getAllByRole("button", { name: "Skip this one: Silo" })[1]!);
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText(/Only a recording skipped or stopped can be put back/)).toBeTruthy();
  expect(restores).toBe(1);
});

test("a skip put back with nothing to record says only that it's put back", async () => {
  signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ kind: "series" })] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording()] } }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(),
    "POST /api/v1/live/recordings/rec1/restore": () => ({ status: 200, body: { recording: null } }),
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Skip this one: Silo" }));
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Put back Silo.", { selector: ".lv-notice span" })).toBeTruthy();
});

test.each([
  [
    "lands in a conflict",
    [{ state: "conflict", reason: "conflict" }],
    "caution",
    "Put back Silo, but it will be missed.",
  ],
  ["finds nothing to record", [], "good", "Put back Silo."],
])("a one-off's Undo whose rule %s says so", async (_, after, tone, words) => {
  let made = false;
  // Another rule's recording of a program by the same name says nothing of this one.
  const other = recording({ id: "rec9", rule: "r9", channel: "ch102" });
  const remade = after.map((more) => recording({ id: "rec2", rule: "r2", ...more }));
  signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: made ? [other, ...remade] : [recording()] } }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(rule()),
    "POST /api/v1/live/rules": () => {
      made = true;
      return { status: 201, body: rule({ id: "r2" }) };
    },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Don’t record: Silo" }));
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText(words, { selector: `.lv-notice.${tone} span` })).toBeTruthy();
});

test("a one-off's Undo whose schedule can't be read says it's put back, and makes its rule once", async () => {
  let made = 0;
  let broken = false;
  signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () =>
      broken
        ? { status: 500, body: { code: "internal", message: "It broke." } }
        : { status: 200, body: { items: [recording()] } },
    // Its answer lost and sent again: stopped already, its rule gone with it.
    "DELETE /api/v1/live/recordings/rec1": () => stopped(),
    "POST /api/v1/live/rules": () => {
      made += 1;
      broken = true;
      return { status: 201, body: rule({ id: "r2" }) };
    },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Don’t record: Silo" }));
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Put back Silo.", { selector: ".lv-notice span" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  expect(made).toBe(1);
});

test.each([
  ["was dropped elsewhere", 404],
  ["stayed as the guide changed", 204],
])("a one-off to come that's gone, its rule one that %s, isn't recorded", async (_, status) => {
  let items = [recording()];
  const sent = signedIn({
    "DELETE /api/v1/live/rules/r1": () => (status === 204 ? { status } : { status, body: { code: "not_found" } }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items } }),
    "DELETE /api/v1/live/recordings/rec1": () => {
      items = [];
      return { status: 404, body: { code: "not_found", message: "Not found." } };
    },
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Don’t record: Silo" }));
  expect(await screen.findByText("Won’t record Silo.", { selector: ".lv-notice span" })).toBeTruthy();
  expect(screen.queryByText("Not found.")).toBeNull();
  expect(sent.filter((s) => s.route.startsWith("DELETE")).map((s) => s.route)).toEqual([
    "DELETE /api/v1/live/recordings/rec1",
    "DELETE /api/v1/live/rules/r1",
  ]);
});

test("a series' airing the guide has scheduled anew isn't said to be skipped", async () => {
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ kind: "series" })] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording()] } }),
    "DELETE /api/v1/live/recordings/rec1": () => ({
      status: 404,
      body: { code: "not_found", message: "Not found." },
    }),
  });
  start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: /^(Skip this one|Don’t record): Silo/ }));
  expect(await screen.findByText("Not found.")).toBeTruthy();
  expect(screen.queryByText(/^Won’t record/)).toBeNull();
  expect(sent.filter((s) => s.route === "DELETE /api/v1/live/rules/r1")).toEqual([]);
});

test("a recording's and a rule's name written right to left has its own direction, and what follows it stays in order", async () => {
  const [title, episode, name] = ["خارج الخدمة", "הפרק הראשון", "ערוץ הדרמה"];
  const named = { title, subtitle: episode, channel_name: name };
  signedIn({
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [recording(named)] } }),
    "GET /api/v1/live/recordings": () => ({
      status: 200,
      body: { items: [recording({ ...named, id: "rec5", state: "recorded", size: 2_400_000_000 })] },
    }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule({ title, channel_name: name })] } }),
  });
  for (const tab of ["", "/recorded"]) {
    start(`/live/recordings${tab}`);
    const heading = await screen.findByText(title, { selector: "strong" });
    expect(heading.dir).toBe("auto");
    const line = heading.closest(".lv-swhat")!.querySelector("small")!;
    expect(line.textContent).toContain(`${episode} · ${name}`);
    expect([...line.querySelectorAll("bdi")].map((e) => e.textContent)).toEqual([episode, name]);
    cleanup();
  }
  start("/live/recordings/rules");
  expect((await screen.findByText(title, { selector: "strong" })).dir).toBe("auto");
});

test("the rule's dialog and the program's keep an episode's name written right to left in its place", async () => {
  const [title, episode, name] = ["خارج الخدمة", "הפרק הראשון", "ערוץ הדרמה"];
  const guide = guideRows();
  Object.assign(guide.rows[0]!.channel, { name });
  Object.assign(guide.rows[0]!.programs[1]!, { title, subtitle: episode });
  signedIn({ "GET /api/v1/live/guide": () => ({ status: 200, body: guide }) });
  start("/live");
  await userEvent.click(await screen.findByRole("gridcell", { name: new RegExp(`^${title}`) }));
  const detail = await screen.findByRole("dialog", { name: title });
  expect(within(detail).getByRole("heading", { name: title }).dir).toBe("auto");
  expect(within(detail).getByText(episode, { selector: ".lv-dlg-line bdi" })).toBeTruthy();
  expect(within(detail).getByText(name, { selector: "bdi" }).parentElement!.textContent).toBe(`101 ${name}`);
  await userEvent.click(within(detail).getByRole("button", { name: /^Record series/ }));
  const what = (await screen.findByText(title, { selector: ".lv-rule-what strong" })) as HTMLElement;
  expect(what.dir).toBe("auto");
  expect([...what.parentElement!.querySelectorAll("bdi")].map((e) => e.textContent)).toContain(episode);
});

test("in a conflict, a channel's and a profile's names written right to left keep their places", async () => {
  const [channel_name, profile_name] = ["ערוץ הדרמה", "סם"];
  const missed = recording({
    channel_name,
    profile: "p2",
    profile_name,
    rule: null,
    state: "conflict",
    reason: "conflict",
  });
  signedIn({ "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [missed] } }) });
  start("/live/recordings");
  const line = await waitFor(() => {
    const found = document.querySelector(".lv-clash-list small");
    if (!found) throw new Error("No conflict yet");
    return found;
  });
  expect(line.textContent).toMatch(new RegExp(` · ${channel_name} · ${profile_name}’s recording$`));
  expect([...line.querySelectorAll("bdi")].map((e) => e.textContent)).toEqual([channel_name, profile_name]);
});

test("with no connection, Stop recording says so in its question, and isn't sent later", async () => {
  const now = recording({ state: "recording", start: Date.now() - 10 * 60_000, stop: Date.now() + 50 * 60_000 });
  const sent = signedIn({
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule()] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [now] } }),
    "DELETE /api/v1/live/recordings/rec1": () => stopped(rule()),
  });
  const { client } = start("/live/recordings");
  await userEvent.click(await screen.findByRole("button", { name: "Stop: Silo" }));
  const ask = await screen.findByRole("dialog", { name: "Stop recording Silo?" });
  const { back } = noConnection(client);
  await userEvent.click(within(ask).getByRole("button", { name: "Stop recording" }));
  expect(await within(ask).findByText(UNREACHABLE)).toBeTruthy();
  await back();
  expect(sent.some((s) => s.route.startsWith("DELETE"))).toBe(false);
});
