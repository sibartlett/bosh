import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import { Failure } from "../api";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import type { components } from "../schema";
import { forgetShellShown } from "../shell/Shell";
import { at, DROPPED, me, noConnection, serve, settled, start, twoTabs, UNREACHABLE, type Route } from "../testing";
import { aboutSpan, comingTime, nextWords, nightState, quietShort, ranAt, runWords, settle, spanWords } from "./work";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.activity();

type Kind = components["schemas"]["BackgroundKind"];
type Summary = components["schemas"]["KindSummaryView"];
type Run = components["schemas"]["RunView"];

const HOUR = 3_600_000;
const ago = (ms: number) => new Date(Date.now() - ms).toISOString();
const soon = (ms: number) => new Date(Date.now() + ms).toISOString();
/** 3 AM in New York, the server's zone, so runs hours apart are in one night, noon to noon, whenever this runs. */
function atThree() {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-11-27T08:00:00Z"));
}

const hours = { learned: true, from: 3, to: 7, zone: "America/New_York", now: false };
const previews = (more: Partial<Kind> = {}): Kind => ({
  kind: "previews",
  files: 7162,
  done: 941,
  to_go: 6221,
  failed: 0,
  bytes: 7e9,
  done_last_week: 900,
  nights_left: 47,
  off_for: [],
  state: "waiting",
  making: [],
  retrying: [],
  waiting: "quiet_hours",
  asked_now: false,
  can_make_now: true,
  ...more,
});
const run = (kind: string, more: Partial<Run> = {}): Run => ({
  id: `${kind}-run`,
  job: `${kind}-job`,
  kind,
  class: "new",
  subject: null,
  started: ago(2 * HOUR + 4000),
  ended: ago(2 * HOUR),
  outcome: "finished",
  stopped_for: null,
  done: 0,
  failed: 0,
  skipped: 0,
  summary: null,
  error: null,
  ...more,
});
const summary = (kind: string, more: Partial<Summary> = {}): Summary => ({
  kind,
  state: "idle",
  last_run: null,
  last_checked: ago(60_000),
  next: null,
  next_check: soon(60_000),
  ...more,
});
const kinds = (more: Summary[] = []) => {
  const base = [
    summary("playback.previews", { state: "waiting", next: soon(5 * HOUR) }),
    summary("scan.location", { last_run: run("scan.location", { done: 2, summary: "Found 2 new files" }) }),
    summary("playback.probe", { last_run: run("playback.probe", { done: 2 }) }),
    summary("metadata.match"),
    summary("metadata.artwork"),
    summary("backups.daily", { next: soon(8 * HOUR), last_run: run("backups.daily", { summary: "418 MB, checked" }) }),
    summary("live.guide", { next: soon(3 * HOUR) }),
    summary("metadata.pictures_clear_up", { next: soon(6 * HOUR) }),
    summary("background.rank"),
  ];
  return { items: base.map((k) => more.find((m) => m.kind === k.kind) ?? k) };
};
type Item = components["schemas"]["RunItemView"];
const item = (id: string, more: Partial<Item> = {}): Item => ({
  item: id,
  title: id,
  path: `/m/${id}.mkv`,
  error: null,
  retried: false,
  still_failed: !!more.error && !more.retried,
  again: false,
  ...more,
});
/** A run's items as the server answers them: those asked for, a page at a time. */
const itemsOf =
  (of: Run, items: () => Item[]): Route =>
  (_, url) => {
    const failed = url.searchParams.get("failed");
    const from = Number(url.searchParams.get("after") ?? 0);
    const to = from + Number(url.searchParams.get("limit") ?? 50);
    const asked = items().filter((i) => failed === null || (failed === "true" ? !!i.error : !i.error && !i.again));
    return {
      status: 200,
      body: {
        run: of,
        retries: true,
        to_try: items().filter((i) => i.still_failed && !i.retried).length,
        items: asked.slice(from, to),
        ...(to < asked.length ? { next: String(to) } : {}),
      },
    };
  };
const queue = { running: [], waiting: [], kind: null, retrying: [], retrying_total: 0, coming: [] };

function signedIn(more: Record<string, Route> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/activity/sessions": () => ({
      status: 200,
      body: { items: [], totals: { playing: 0, paused: 0, kbps: 0, away_kbps: 0, transcoder: 0, converting_video: 0 } },
    }),
    "GET /api/v1/jobs/kinds": () => ({ status: 200, body: kinds() }),
    "GET /api/v1/jobs": () => ({ status: 200, body: queue }),
    "GET /api/v1/jobs/stats": () => ({ status: 200, body: { days: 30, time_zone: "America/New_York", items: [] } }),
    "GET /api/v1/jobs/busy": () => ({ status: 200, body: { time_zone: "America/New_York", half_hours: [] } }),
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews()] },
    }),
    "GET /api/v1/libraries/background/previews/failed": () => ({ status: 200, body: { items: [], total: 0 } }),
    ...more,
  });
}

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

const card = async (name: string) =>
  (await screen.findByRole("listitem", { name: new RegExp(`^${name}$`) })) as HTMLElement;
/** The group a row sits in, by its heading: "Working", "Scheduled", … */
const groupOf = (row: HTMLElement) =>
  within(row.closest("section") as HTMLElement).getAllByRole("heading", { level: 3 })[0]!.textContent;

test("times say their day where it isn't plain", () => {
  const evening = new Date(2026, 10, 26, 20, 0);
  expect(nextWords(new Date(2026, 10, 27, 3, 0), evening)).toMatch(/^Next tonight, 3:00\sAM$/);
  expect(nextWords(new Date(2026, 10, 27, 6, 0), evening)).toMatch(/^Next tomorrow, 6:00\sAM$/);
  expect(nextWords(new Date(2026, 10, 26, 21, 0), new Date(2026, 10, 26, 8, 0))).toMatch(/^Next tonight/);
  expect(nextWords(new Date(2026, 10, 26, 11, 0), new Date(2026, 10, 26, 8, 0))).toMatch(/^Next at 11:00\sAM$/);
  expect(nextWords(new Date(2026, 11, 3, 3, 0), evening)).toBe("Next on Dec 3");
  expect(ranAt(new Date(2026, 10, 26, 3, 0), evening)).toMatch(/^this morning, 3:00\sAM$/);
  expect(ranAt(new Date(2026, 10, 25, 20, 31), evening)).toMatch(/^last night, 8:31\sPM$/);
  expect(comingTime(new Date(2026, 10, 27, 3, 0), evening)).toMatch(/^3:00\sAM$/);
  expect(comingTime(new Date(2026, 10, 27, 13, 0), evening)).toMatch(/^Tomorrow, 1:00\sPM$/);
  expect(quietShort(3, 7)).toMatch(/^3–7\sAM$/);
  expect(quietShort(23, 4)).toMatch(/^11\sPM–4\sAM$/);
  expect(spanWords(107_000)).toMatch(/^1\smin 47\ss$/);
});

test.each([
  [400, "under a second"],
  [499, "under a second"],
  [500, "about 1 s"],
  [4_000, "about 4 s"],
  [107_000, "about 1 min 47 s"],
])("a figure of %i ms is about so long, unless it's under a second", (ms, words) => {
  expect(aboutSpan(ms).replaceAll("\u00a0", " ")).toBe(words);
});

test.each<[string, Partial<Run>, string]>([
  // Made or read none: only what failed.
  ["playback.previews", { failed: 1 }, "1 video couldn't be made"],
  ["playback.previews", { failed: 2 }, "2 videos couldn't be made"],
  [
    "playback.previews",
    { failed: 2, outcome: "stopped", stopped_for: "playback" },
    "2 videos couldn't be made · stopped partway",
  ],
  ["playback.probe", { failed: 1 }, "1 file couldn't be read"],
  ["metadata.artwork", { failed: 1 }, "1 picture couldn't be fetched"],
  ["metadata.artwork", { failed: 1234 }, "1,234 pictures couldn't be fetched"],
  ["metadata.match", { failed: 2 }, "2 titles couldn't be identified"],
  ["scan.location", { failed: 2 }, "2 folders can't be read"],
  // Some of each.
  ["playback.previews", { done: 3, failed: 1 }, "made 3, but 1 failed"],
  ["playback.probe", { done: 40, failed: 2 }, "read 40 files, but 2 failed"],
  ["metadata.artwork", { done: 1234, failed: 2 }, "fetched 1,234 pictures, but 2 failed"],
  ["playback.probe", { failed: 2, outcome: "canceled" }, "canceled, but 2 failed"],
  ["backups.now", { failed: 1, outcome: "canceled" }, "canceled"],
  // The server's line says what failed.
  ["live.guide", { failed: 1, summary: "The guide couldn't be read" }, "The guide couldn't be read"],
  ["scan.location", { done: 1, failed: 1, summary: "Files: 1 added; can't read A" }, "Files: 1 added; can't read A"],
  // What it waits for comes after.
  [
    "metadata.artwork",
    { failed: 2, outcome: "waiting", waiting_for: "sources" },
    "2 pictures couldn't be fetched · waiting for artwork sites to answer",
  ],
  // One thing, not a count of them.
  ["live.guide", { done: 1 }, "updated the guide"],
  ["live.refresh", { done: 1 }, "updated the lineup"],
  ["live.guide", { failed: 1 }, "it failed"],
  // With why, where the run kept it, in the words of the guide's or the download's own page.
  [
    "live.guide",
    { failed: 1, summary: "The guide couldn't be read", error: "live.not_found" },
    "The guide couldn't be read. There's nothing at its address or path.",
  ],
  [
    "live.refresh",
    { failed: 1, summary: "The lineup couldn't be read", error: "dns_down" },
    "The lineup couldn't be read. This server's DNS isn't answering. Check its network settings, then try again.",
  ],
  // Why is left out where it only says so again.
  [
    "live.refresh",
    { failed: 1, summary: "The lineup couldn't be read", error: "live.malformed" },
    "The lineup couldn't be read",
  ],
  // A key this client has no words for is never shown.
  [
    "live.guide",
    { failed: 1, summary: "The guide couldn't be read", error: "live.new_one" },
    "The guide couldn't be read",
  ],
  [
    "playback.downloads",
    { failed: 1, summary: "The download couldn't be made", error: "conversion" },
    "The download couldn't be made. The server couldn't convert it.",
  ],
  [
    "playback.downloads",
    { failed: 1, summary: "The download couldn't be made", error: "no_room" },
    "The download couldn't be made. The server's disk doesn't have room for it.",
  ],
  [
    "playback.downloads",
    { failed: 1, summary: "The download couldn't be made", error: "copy_gone" },
    "The download couldn't be made. The copy to make it from is no longer in the library.",
  ],
  [
    "playback.downloads",
    { failed: 1, summary: "The download couldn't be made", error: "new_one" },
    "The download couldn't be made",
  ],
  // One of a kind this client doesn't know keeps its key unshown too.
  ["live.new_kind", { failed: 1, error: "live.not_found" }, "it failed"],
  ["backups.now", { failed: 1, summary: "The backup failed: no folder" }, "The backup failed: no folder"],
  ["playback.downloads", { done: 1 }, "converted"],
  // A kind with no words of its own names nothing it can't be sure of.
  ["something.new", { done: 1234 }, "1,234 done"],
  ["something.new", { failed: 2 }, "2 failed"],
  // None failed.
  ["metadata.artwork", { done: 1 }, "fetched 1 picture"],
  ["metadata.match", { done: 1 }, "identified 1 title"],
  ["metadata.refresh", { done: 1234 }, "refreshed 1,234 titles"],
  ["metadata.refresh", { summary: "1 box set read again" }, "1 box set read again"],
  ["playback.previews", {}, "nothing new"],
  ["playback.previews", { skipped: 2 }, "nothing new"],
  ["playback.previews", { outcome: "stopped", stopped_for: "playback" }, "stopped partway"],
  ["playback.previews", { done: 3 }, "made 3"],
  // One that stopped partway says so after what it did, whatever its kind.
  ["playback.previews", { done: 3, outcome: "stopped" }, "made 3 · stopped partway"],
  ["playback.previews", { done: 3, failed: 1, outcome: "stopped" }, "made 3, but 1 failed · stopped partway"],
  ["playback.probe", { done: 40, outcome: "stopped" }, "read 40 files · stopped partway"],
  ["metadata.artwork", { done: 9, outcome: "stopped" }, "fetched 9 pictures · stopped partway"],
  ["metadata.match", { done: 2, outcome: "stopped", summary: "2 titles" }, "identified 2 titles · stopped partway"],
  ["scan.location", { done: 1, outcome: "stopped", summary: "Files: 1 added" }, "Files: 1 added · stopped partway"],
  ["something.new", { done: 5, outcome: "stopped" }, "5 done · stopped partway"],
])("a run of %s that did %j says %s", (kind, did, words) => {
  expect(runWords(run(kind, did))).toBe(words);
});

test("a last run that made none says what failed, in Tasks as in Past runs", async () => {
  const [made, read] = [run("playback.previews", { failed: 2 }), run("playback.probe", { failed: 1 })];
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([summary("playback.previews", { last_run: made }), summary("playback.probe", { last_run: read })]),
    }),
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [made, read] } }),
  });
  start("/activity/tasks");
  expect(within(await card("Seek previews")).getByText(/^Last ran .*: 2 videos couldn't be made$/)).toBeTruthy();
  expect(within(await card("Reading files")).getByText(/^Last ran .*: 1 file couldn't be read$/)).toBeTruthy();
  const past = screen.getByRole("region", { name: "Past runs" });
  expect(await within(past).findByText("2 videos couldn't be made")).toBeTruthy();
  expect(within(past).getByText("1 file couldn't be read")).toBeTruthy();
  expect(screen.queryByText(/nothing new/)).toBeNull();
});

test("a guide or a backup that failed says what failed once, under its row, with no count", async () => {
  const guide = run("live.guide", { failed: 1, summary: "The guide couldn't be read", error: "live.guide_cut_off" });
  const backup = run("backups.daily", { failed: 1, summary: "The backup failed: the backups folder isn't there" });
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([
        summary("live.guide", { next: soon(3 * HOUR), last_run: guide }),
        // With the daily one off, there's no next.
        summary("backups.daily", { last_run: backup }),
      ]),
    }),
  });
  start("/activity/tasks");
  const [guides, backups] = [await card("Live TV guide"), await card("Backups")];
  expect(
    within(guides)
      .getAllByText(/couldn't/)
      .map((p) => p.textContent),
  ).toEqual(["The guide couldn't be read. It stopped part way."]);
  expect(within(guides).getByText(/^Last ran .*: it failed$/)).toBeTruthy();
  expect(within(guides).getByText(/^Next /)).toBeTruthy();
  expect(within(backups).getByText("The backup failed: the backups folder isn't there")).toBeTruthy();
  expect(within(backups).getByText(/^Last ran .*: it failed$/)).toBeTruthy();
  expect(within(backups).getByText("Its last run failed")).toBeTruthy();
  for (const row of [guides, backups]) {
    expect(groupOf(row)).toBe("Needs attention");
    expect(row.textContent).not.toMatch(/\bfiles?\b/);
  }
});

describe("with several guides", () => {
  const why = { failed: 1, summary: "The guide couldn't be read" };
  const read = run("live.guide", { id: "read", job: "a", done: 1 });
  const cutOff = run("live.guide", { ...why, id: "cut", job: "b", error: "live.guide_cut_off", ended: ago(3 * HOUR) });
  const gone = run("live.guide", { ...why, id: "gone", job: "c", error: "live.not_found", ended: ago(4 * HOUR) });
  const lineup = run("live.refresh", { failed: 1, summary: "The lineup couldn't be read", ended: ago(3 * HOUR) });
  /** The Live TV guide's row, with its kinds as given. */
  const shown = async (guide: Partial<Summary>, more: Summary[] = [], retrying: object[] = []) => {
    signedIn({
      "GET /api/v1/jobs/kinds": () => {
        const { items } = kinds([
          summary("live.guide", { next: soon(3 * HOUR), last_run: read, failing: [], ...guide }),
        ]);
        return { status: 200, body: { items: [...items, ...more] } };
      },
      "GET /api/v1/jobs": () => ({ status: 200, body: { ...queue, retrying, retrying_total: retrying.length } }),
    });
    start("/activity/tasks");
    return card("Live TV guide");
  };

  test("one that failed stays under Needs attention once another was read after it", async () => {
    const row = await shown({ failing: [cutOff] });
    expect(within(row).getByText("The guide couldn't be read. It stopped part way.")).toBeTruthy();
    expect(within(row).getByText(/^Last ran .*: updated the guide, but 1 failed$/)).toBeTruthy();
    expect(within(row).getByText(/^Next /)).toBeTruthy();
    expect(groupOf(row)).toBe("Needs attention");
    // See which leads to the kind's failed runs, as it does for the last one.
    await userEvent.click(within(row).getByRole("button", { name: "Live TV guide: see which failed" }));
    expect(screen.getByRole("radio", { name: /^Failed/ })).toHaveProperty("checked", true);
    expect(screen.getByRole("combobox", { name: "Kind" })).toHaveProperty("value", "guide");
  });

  test("two that failed are counted, a lineup among them", async () => {
    const lineups = summary("live.refresh", { last_run: lineup, failing: [lineup] });
    const row = await shown({ failing: [cutOff] }, [lineups]);
    expect(within(row).getByText("2 failed")).toBeTruthy();
    expect(within(row).getByText(/^Last ran .*: updated the guide, but 2 failed$/)).toBeTruthy();
    expect(groupOf(row)).toBe("Needs attention");
  });

  const named = (connection: string) => ({ library: null, path: null, connection });

  test("the one that failed is named", async () => {
    const row = await shown({ failing: [{ ...cutOff, subject: named("Antenna") }] });
    expect(within(row).getByText("Antenna: The guide couldn't be read. It stopped part way.")).toBeTruthy();
  });

  test("two that failed are named after how many, a connection once", async () => {
    const [antenna, cable] = [
      { subject: named("Antenna"), connection: "a" },
      { subject: named("Cable"), connection: "c" },
    ];
    const lineups = summary("live.refresh", { last_run: lineup, failing: [{ ...lineup, ...antenna }] });
    const row = await shown(
      {
        failing: [
          { ...cutOff, ...antenna },
          { ...gone, ...cable },
        ],
      },
      [lineups],
    );
    expect(within(row).getByText("2 failed: Antenna and Cable")).toBeTruthy();
  });

  test("a name written right to left keeps its place, and a long one is cut", async () => {
    const [hebrew, long] = ["אנטנה", "The antenna on the roof of the house by the lake"];
    const row = await shown({
      failing: [
        { ...cutOff, subject: named(hebrew), connection: "a" },
        { ...gone, subject: named(long), connection: "c" },
      ],
    });
    const box = within(row).getByText(/^2 failed: /);
    expect([...box.querySelectorAll("bdi")].map((b) => b.firstChild?.textContent)).toEqual([
      hebrew,
      "The antenna on the roof of the house by…",
    ]);
  });

  test("a row at work on one names it", async () => {
    const work = { id: "w", kind: "live.guide", class: "live", holds: [], started: ago(1000), done: 0, failed: 0 };
    signedIn({
      "GET /api/v1/jobs/kinds": () => ({ status: 200, body: kinds([summary("live.guide", { state: "running" })]) }),
      "GET /api/v1/jobs": () => ({
        status: 200,
        body: { ...queue, running: [{ ...work, subject: named("Antenna") }] },
      }),
    });
    start("/activity/tasks");
    expect(await within(await card("Live TV guide")).findByText("Working on Antenna")).toBeTruthy();
  });

  test.each([
    ["it's trying both", { retried: 1, not_tried: [] }, /^Trying 2 again\./],
    [
      "one was read since",
      { retried: 0, not_tried: [{ reason: "settled", files: 1 }] },
      /^Trying 1 again\..* 1 is done or gone since: nothing to try again\.$/,
    ],
  ])("Try it again tries what the box names first too, and says when %s", async (_, answer, words) => {
    const again = { id: "d", kind: "live.guide", class: "live", subject: null, attempts: 1, next: soon(HOUR) };
    const guides = summary("live.guide", { state: "retrying", last_run: read, failing: [] });
    const lineups = summary("live.refresh", { last_run: lineup, failing: [{ ...lineup, id: "unread" }] });
    const sent = signedIn({
      "GET /api/v1/jobs/kinds": () => ({ status: 200, body: { items: [...kinds([guides]).items, lineups] } }),
      "GET /api/v1/jobs": () => ({ status: 200, body: { ...queue, retrying: [again], retrying_total: 1 } }),
      "POST /api/v1/jobs/d/run-now": () => ({ status: 202, body: {} }),
      "POST /api/v1/jobs/runs/unread/retry": () => ({ status: 202, body: answer }),
    });
    start("/activity/tasks");
    const row = await card("Live TV guide");
    await userEvent.click(await within(row).findByRole("button", { name: "Live TV guide: try the failures again" }));
    await screen.findByText(words);
    const asked = sent.filter((s) => s.route.startsWith("POST /api/v1/jobs")).map((s) => s.route);
    expect(asked.sort()).toEqual(["POST /api/v1/jobs/d/run-now", "POST /api/v1/jobs/runs/unread/retry"]);
  });

  test("Try them again counts a connection's guide and lineup as one, as the box does", async () => {
    const again = { id: "d", kind: "live.guide", class: "live", subject: null, attempts: 1, next: soon(HOUR) };
    const antenna = { subject: named("Antenna"), connection: "a" };
    const guides = summary("live.guide", {
      state: "retrying",
      last_run: read,
      failing: [{ ...cutOff, ...antenna, id: "guide" }],
    });
    const lineups = summary("live.refresh", {
      last_run: lineup,
      failing: [{ ...lineup, ...antenna, id: "lineup" }],
    });
    signedIn({
      "GET /api/v1/jobs/kinds": () => ({ status: 200, body: { items: [...kinds([guides]).items, lineups] } }),
      "GET /api/v1/jobs": () => ({ status: 200, body: { ...queue, retrying: [again], retrying_total: 1 } }),
      "POST /api/v1/jobs/d/run-now": () => ({ status: 202, body: {} }),
      "POST /api/v1/jobs/runs/guide/retry": () => ({ status: 202, body: { retried: 1, not_tried: [] } }),
      // Read since: the other is tried, so the connection is.
      "POST /api/v1/jobs/runs/lineup/retry": () => ({
        status: 202,
        body: { retried: 0, not_tried: [{ reason: "settled", files: 1 }] },
      }),
    });
    start("/activity/tasks");
    const row = await card("Live TV guide");
    await userEvent.click(await within(row).findByRole("button", { name: "Live TV guide: try the failures again" }));
    expect((await screen.findByText(/^Trying 2 again\./)).textContent).not.toContain("done or gone");
  });

  test.each([
    ["the lineup that couldn't be read", ["Antenna"], "Updating the guide now, and the lineup that couldn't be read."],
    ["how many there are", ["Antenna", "Cable"], "Updating the guide now, and the 2 lineups that couldn't be read."],
    ["the guide alone when no lineup failed", [], "Updating the guide now."],
  ])("Update now says it reads %s", async (_, names, words) => {
    const failing = names.map((name) => ({ ...lineup, id: name, connection: name, subject: named(name) }));
    const lineups = summary("live.refresh", { last_run: lineup, failing });
    signedIn({
      "GET /api/v1/jobs/kinds": () => ({
        status: 200,
        body: { items: [...kinds([summary("live.guide", { last_run: read, failing: [] })]).items, lineups] },
      }),
      "POST /api/v1/live/guides/refresh": () => ({ status: 202, body: {} }),
    });
    start("/activity/tasks");
    const row = await card("Live TV guide");
    await userEvent.click(within(row).getByRole("button", { name: "Live TV guide: update now" }));
    expect(await screen.findByText(words)).toBeTruthy();
  });

  test("a connection whose guide and lineup both failed is one failure, with why", async () => {
    const connection = "tuner";
    const lineups = summary("live.refresh", { last_run: lineup, failing: [{ ...lineup, connection }] });
    const row = await shown({ last_run: gone, failing: [{ ...gone, connection }] }, [lineups]);
    expect(within(row).getByText("The lineup couldn't be read")).toBeTruthy();
    expect(within(row).getByText(/^Last ran .*: it failed$/)).toBeTruthy();
  });

  test("the last run says that it failed where the others did too", async () => {
    const row = await shown({ last_run: cutOff, failing: [cutOff, gone] });
    expect(within(row).getByText("2 failed")).toBeTruthy();
    expect(within(row).getByText(/^Last ran .*: it failed$/)).toBeTruthy();
  });

  test("one that's been removed is no longer a failure to look at", async () => {
    const row = await shown({ last_run: gone });
    expect(groupOf(row)).toBe("Scheduled");
    expect(within(row).queryByRole("button", { name: /see which/ })).toBeNull();
    expect(within(row).getByText(/^Last ran .*: The guide couldn't be read\. There's nothing at/)).toBeTruthy();
  });

  test("a connection's two that failed in the same second are said by the one that's the last run", async () => {
    const [connection, ended] = ["tuner", ago(HOUR)];
    const lineups = { ...lineup, connection, ended };
    const guide = { ...gone, connection, ended };
    const row = await shown({ last_run: guide, failing: [guide] }, [
      summary("live.refresh", { last_run: lineups, failing: [lineups] }),
    ]);
    expect(within(row).getByText(/^The guide couldn't be read\. There's nothing at/)).toBeTruthy();
    expect(within(row).getByText(/^Last ran .*: it failed$/)).toBeTruthy();
  });

  // Whichever of a connection's two failed last, and for another connection's too.
  test.each([
    ["another's", "other", 3 * HOUR],
    ["the same connection's, failed later", "tuner", HOUR],
    ["the same connection's, failed earlier", "tuner", 5 * HOUR],
  ])("one that failed needs attention while a job waits to try again: %s", async (_, connection, since) => {
    const again = { id: "d", kind: "live.guide", class: "live", subject: null, attempts: 1, next: soon(HOUR) };
    const failed = { outcome: "failed", error: "busy", ended: ago(2 * HOUR), connection: "tuner" } as const;
    const waits = run("live.guide", { ...failed, id: "waits", job: "d" });
    const unread = { ...lineup, connection, ended: ago(since) };
    const lineups = summary("live.refresh", { last_run: unread, failing: [unread] });
    const row = await shown({ state: "retrying", last_run: waits, failing: [waits] }, [lineups], [again]);
    expect(
      await within(row).findByText("The lineup couldn't be read. 1 run failed and waits to try again."),
    ).toBeTruthy();
    // The last run says why itself where the box doesn't.
    const said = since < 2 * HOUR ? "it failed" : "busy";
    expect(within(row).getByText(new RegExp(`^Last ran .*: ${said}$`))).toBeTruthy();
    expect(within(row).getByRole("button", { name: /try the failures/i })).toBeTruthy();
    expect(groupOf(await card("Live TV guide"))).toBe("Needs attention");
  });
});

test.each<[string, Partial<Run>]>([
  ["couldn't be read", { failed: 1, summary: "The guide couldn't be read" }],
  ["ended in a failure", { outcome: "failed", error: "The guide couldn't be read" }],
])("a guide that %s says why itself while a run waits to try again", async (_, how) => {
  const guide = run("live.guide", how);
  const lineup = { id: "j", kind: "live.refresh", class: "live", subject: null, running: false, attempts: 1 };
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([summary("live.guide", { state: "retrying", last_run: guide })]),
    }),
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: { ...queue, retrying: [{ ...lineup, next: soon(HOUR), last_error: "the database" }], retrying_total: 1 },
    }),
  });
  start("/activity/tasks");
  const row = within(await card("Live TV guide"));
  expect(await row.findByText("1 run failed and waits to try again")).toBeTruthy();
  expect(row.getByText(/^Last ran .*: The guide couldn't be read$/)).toBeTruthy();
});

describe("with several folders", () => {
  const read = run("scan.location", { id: "read", job: "a", done: 2, summary: "Files: 2 added" });
  const closed = run("scan.location", {
    id: "closed",
    job: "b",
    failed: 1,
    summary: "Can't read Heat (1995)",
    ended: ago(3 * HOUR),
    subject: { library: "Movies", path: "/films" },
  });
  const shown = async (scans: Partial<Summary>) => {
    const items = kinds([summary("scan.location", { last_run: read, ...scans })]);
    signedIn({ "GET /api/v1/jobs/kinds": () => ({ status: 200, body: items }) });
    start("/activity/tasks");
    return card("Scans");
  };

  test("one that has a folder it can't read stays listed once another was scanned after it", async () => {
    const row = await shown({ failing: [{ ...closed, failed_now: 1 }] });
    expect(groupOf(row)).toBe("Needs attention");
    expect(within(row).getByText("Up to date, but for 1 folder")).toBeTruthy();
    expect(within(row).getByText("Movies: 1 folder can't be read")).toBeTruthy();
    // What the last scan did is said as it is: its own folder was read.
    expect(within(row).getByText(/^Last ran .*: Files: 2 added$/)).toBeTruthy();
    expect(within(row).getByRole("button", { name: "Scans: see which failed" })).toBeTruthy();
  });

  test("the folders that can't be read now are counted together", async () => {
    const other = { ...closed, id: "other", subject: { library: "Shows", path: "/shows" } };
    const row = await shown({
      failing: [
        { ...closed, failed_now: 2 },
        { ...other, failed_now: 1 },
      ],
    });
    expect(within(row).getByText("Up to date, but for 3 folders")).toBeTruthy();
    expect(within(row).getByText("3 folders can't be read")).toBeTruthy();
  });

  test("one whose scan failed says why, whether it's the last run or not", async () => {
    const broke = { ...closed, failed: 0, summary: null, outcome: "gave_up", error: "The disk is full." } as const;
    const row = await shown({ failing: [broke] });
    expect(within(row).getByText("Movies: The disk is full.")).toBeTruthy();
    expect(within(row).getByText("Up to date, but for 1 folder")).toBeTruthy();
    cleanup();
    const last = await shown({ last_run: broke, failing: [broke] });
    expect(within(last).getByText("Its last run failed")).toBeTruthy();
    expect(within(last).getByText(/^Last ran .*: it failed$/)).toBeTruthy();
  });

  test("the last one says why its scan failed where others are only counted with it", async () => {
    const broke = { ...closed, failed: 0, summary: null, outcome: "gave_up", error: "The disk is full." } as const;
    const other = { ...closed, id: "other", subject: { library: "Shows", path: "/shows" }, failed_now: 1 };
    const row = await shown({ last_run: broke, failing: [broke, other] });
    expect(within(row).getByText("Its last run failed")).toBeTruthy();
    expect(within(row).getByText(/^Last ran .*: The disk is full\.$/)).toBeTruthy();
  });

  test("one that can be read again, or was removed, is no longer said", async () => {
    const row = await shown({ last_run: closed, failing: [] });
    expect(groupOf(row)).toBe("Up to date");
    expect(within(row).queryByRole("button", { name: /see which/ })).toBeNull();
  });
});

test("Past runs sets apart a connection's name written right to left", async () => {
  const subject = { library: null, path: null, connection: "אנטנה" };
  signedIn({
    "GET /api/v1/jobs/runs": () => ({
      status: 200,
      body: { items: [run("live.guide", { id: "a", subject, done: 1 })], total: 1, next: null },
    }),
  });
  start("/activity/tasks");
  expect((await screen.findByText("אנטנה")).tagName).toBe("BDI");
});

test("Past runs names the connection whose guide or lineup a run read, for as long as there's one", async () => {
  const subject = { library: null, path: null, connection: "Antenna" };
  const items = [
    run("live.guide", { id: "a", subject, done: 1 }),
    run("live.refresh", { id: "b", subject: { ...subject, connection: "Cable" }, outcome: "failed", error: "Busy." }),
    run("live.guide", { id: "c", job: "gone", done: 1, ended: ago(4 * HOUR) }),
  ];
  signedIn({ "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items } }) });
  start("/activity/tasks");
  const past = await screen.findByRole("region", { name: "Past runs" });
  expect(await within(past).findByText("Antenna")).toBeTruthy();
  const what = [...past.querySelectorAll(".tk-what")].map((w) => [...w.children].map((c) => c.textContent));
  expect(what.map(([, name]) => name)).toEqual(["Antenna", "Cable", undefined]);
});

test("a kind's row names what it counts", async () => {
  const last = (kind: string, failed: number) => summary(kind, { last_run: run(kind, { done: 1, failed }) });
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([last("metadata.artwork", 2), last("playback.probe", 1), last("playback.previews", 0)]),
    }),
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: {
        quiet_hours: hours,
        kinds: [previews({ state: "done", waiting: null, done: 7160, to_go: 0, failed: 2 })],
      },
    }),
  });
  start("/activity/tasks");
  const artwork = within(await card("Artwork"));
  expect(artwork.getByText("Up to date, but for 2 pictures")).toBeTruthy();
  expect(artwork.getByText("2 pictures couldn't be fetched")).toBeTruthy();
  expect(artwork.getByText(/^Last ran .*: fetched 1 picture, but 2 failed$/)).toBeTruthy();
  expect(within(await card("Reading files")).getByText("Up to date, but for 1 file")).toBeTruthy();
  const made = within(await card("Seek previews"));
  expect(made.getByText("Up to date, but for 2 videos")).toBeTruthy();
  expect(made.getByText("2 videos couldn't be made")).toBeTruthy();
});

test("a kind's past runs don't say about under a second", async () => {
  const day = { start: ago(2 * HOUR), runs: 4, done: 40, failed: 0, skipped: 0, busy_ms: 8_000, checks: 0 };
  const stats = { kind: "playback.probe", days: [day], nights: null, runs: 4, failed_runs: 0, done: 40, failed: 0 };
  signedIn({
    "GET /api/v1/jobs/stats": () => ({
      status: 200,
      body: {
        days: 30,
        time_zone: "America/New_York",
        items: [{ ...stats, skipped: 0, busy_ms: 8_000, checks: 0, per_item_ms: 200 }],
      },
    }),
  });
  start("/activity/tasks?kind=reading");
  expect(await screen.findByText("under a second")).toBeTruthy();
  expect(screen.queryByText(/about under/)).toBeNull();
});

test("a run that ended waiting says what for, never nothing new", () => {
  const waiting = (waiting_for: string | null, more: Partial<Run> = {}) =>
    runWords(run("moving_in.plex", { outcome: "waiting", waiting_for, ...more }));
  expect(waiting("files")).toBe("waiting for files to be scanned");
  expect(waiting("plex")).toBe("waiting for Plex to answer");
  expect(waiting("sign_in")).toBe("waiting for the Plex sign-in");
  expect(waiting("backup")).toBe("waiting for the backup to finish");
  expect(waiting(null)).toBe("waiting");
  expect(waiting("something_new")).toBe("waiting");
  expect(waiting("disk_space")).toBe("waiting for room on the server's disk");
  expect(waiting("space_for_downloads")).toBe("waiting for room in the space for downloads");
  // What it did before it waited comes first.
  expect(waiting("plex", { done: 3 })).toBe("3 done · waiting for Plex to answer");
  expect(waiting("files", { summary: "1 step done, 240 titles read" })).toBe(
    "1 step done, 240 titles read · waiting for files to be scanned",
  );
  expect(runWords(run("moving_in.plex"))).toBe("nothing new");
});

test("a night is tonight until its quiet hours end, across midnight too", () => {
  const start = new Date(2026, 11, 1, 12);
  const h = (day: number, hour: number) => new Date(2026, 11, day, hour);
  expect(nightState(start, 1, 6, h(1, 20))).toBe("later");
  expect(nightState(start, 1, 6, h(2, 3))).toBe("now");
  expect(nightState(start, 1, 6, h(2, 7))).toBe("done");
  expect(nightState(start, 22, 6, h(1, 23))).toBe("now");
  expect(nightState(start, 22, 6, h(2, 5))).toBe("now");
  expect(nightState(start, 22, 6, h(2, 6))).toBe("done");
});

test("several requests all go, and any failure shows", async () => {
  const asked: string[] = [];
  const go = (name: string, ok: boolean) =>
    Promise.resolve().then(() => {
      asked.push(name);
      if (!ok) throw new Error(name);
      return name;
    });
  await expect(settle([go("a", true), go("b", true)])).resolves.toEqual(["a", "b"]);
  await expect(settle([go("c", false), go("d", true)])).rejects.toThrow("c");
  expect(asked).toEqual(["a", "b", "c", "d"]);
  await expect(settle([])).resolves.toEqual([]);
  // What finished or went meanwhile isn't a failure.
  await expect(settle([Promise.reject(new Failure(404, "gone")), go("e", true)])).resolves.toEqual([undefined, "e"]);
});

test("a row per kind, grouped: seek previews waiting is scheduled, the rest up to date or scheduled; Ordering has none", async () => {
  signedIn();
  start("/activity/tasks");
  const seek = await card("Seek previews");
  expect(within(seek).getByText(/^Waits for quiet hours, 3–7/)).toBeTruthy();
  expect(within(seek).getByRole("link", { name: "Seek previews: change quiet hours" }).getAttribute("href")).toBe(
    "/settings/server#quiet-hours",
  );
  expect(within(seek).getByText("941")).toBeTruthy();
  expect(within(seek).getByText("6,221 to go, about 47 nights")).toBeTruthy();
  expect(within(seek).getByRole("button", { name: "Seek previews: make them now" })).toBeTruthy();
  expect(within(seek).getByRole("button", { name: "Pause Seek previews" })).toBeTruthy();
  expect(within(seek).getByRole("button", { name: "Seek previews: see the last 7 nights" })).toBeTruthy();
  expect(groupOf(seek)).toBe("Scheduled");

  const scans = await card("Scans");
  expect(groupOf(scans)).toBe("Up to date");
  expect(within(scans).getByText("Up to date")).toBeTruthy();
  expect(within(scans).getByText(/^Last ran .*: Found 2 new files$/)).toBeTruthy();
  // Nothing to pause when it's up to date.
  expect(within(scans).queryByRole("button", { name: /^Pause/ })).toBeNull();
  const backups = await card("Backups");
  expect(groupOf(backups)).toBe("Scheduled");
  expect(within(backups).getByText(/^Next/)).toBeTruthy();
  expect(within(backups).getByRole("button", { name: "Backups: back up now" })).toBeTruthy();
  expect(screen.queryByRole("listitem", { name: /Ordering/ })).toBeNull();
  // Within a group, most urgent first: seek previews, waiting for quiet hours, come last.
  expect(backups.compareDocumentPosition(seek) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // The order line, and Coming up without frequent checks.
  expect(screen.getByText(/^Work goes in one order/)).toBeTruthy();
  const coming = screen.getByRole("region", { name: "Coming up" });
  expect(within(coming).getByText("Quiet hours start: seek previews carry on, 6,221 to go")).toBeTruthy();
  expect(within(coming).getByText("The nightly backup")).toBeTruthy();
  expect(within(coming).getByText("The Live TV guide updates")).toBeTruthy();
  expect(within(coming).getByText("Clearing unused pictures")).toBeTruthy();
});

test("groups show in order, empty ones hidden; a scan names its library, its folder in the tooltip", async () => {
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([summary("scan.location", { state: "running" }), summary("metadata.artwork", { state: "paused" })]),
    }),
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: {
        ...queue,
        running: [
          {
            id: "j",
            kind: "scan.location",
            class: "new",
            holds: [],
            started: ago(1000),
            done: 0,
            failed: 0,
            subject: { library: "TV Shows", path: "/volume1/data/media/tv" },
          },
        ],
      },
    }),
  });
  start("/activity/tasks");
  const scans = await card("Scans");
  expect(groupOf(scans)).toBe("Working");
  const state = await within(scans).findByText("Working on TV Shows");
  expect(state.getAttribute("title")).toBe("/volume1/data/media/tv");
  expect(within(scans).queryByText(/volume1/)).toBeNull();
  expect(within(scans).getByRole("button", { name: "Pause Scans" })).toBeTruthy();
  expect(within(scans).getByRole("button", { name: "Scans: its past runs" })).toBeTruthy();
  expect(groupOf(await card("Artwork"))).toBe("Paused");
  const list = scans.closest(".wl-list") as HTMLElement;
  expect(
    within(list)
      .getAllByRole("heading", { level: 3 })
      .map((h) => h.textContent),
  ).toEqual(["Working", "Scheduled", "Up to date", "Paused"]);
  // Every action is the same quiet button.
  for (const action of within(list).getAllByRole("button")) expect(action.className).toContain("act-small");
});

test("moving in from Plex says its step, step N of M, with a bar and Open", async () => {
  const steps = ["backup", "libraries", "people", "reading", "finding", "plays", "collections", "playlists"];
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: { items: [...kinds().items, summary("moving_in.plex", { state: "running" })] },
    }),
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: {
        state: "running",
        signed_in: true,
        report: false,
        run: {
          id: "00000000-0000-0000-0000-000000000001",
          kind: "first",
          server_id: "x",
          server_name: "Plex",
          started: Date.now(),
          step: "finding",
          steps,
          progress: {},
        },
      },
    }),
  });
  start("/activity/tasks");
  const move = await card("Moving in from Plex");
  expect(groupOf(move)).toBe("Working");
  expect(await within(move).findByText("Finding titles here: step 5 of 8")).toBeTruthy();
  const bar = within(move).getByRole("progressbar", { name: "Moving in: step 5 of 8" });
  expect(bar.getAttribute("max")).toBe("8");
  expect(within(move).getByRole("link", { name: "Moving in from Plex: open" }).getAttribute("href")).toBe(
    "/settings/moving-in",
  );
  expect(within(move).queryByRole("button", { name: /past runs/ })).toBeNull();
});

test("a library of one video says so once its preview is made", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "done", waiting: null, files: 1, done: 1, to_go: 0 })] },
    }),
  });
  start("/activity/tasks");
  expect(within(await card("Seek previews")).getByText("The one video has them.")).toBeTruthy();
});

test.each([
  { say: "some failed", files: 64, done: 62, more: { failed: 2 }, state: "Up to date, but for 2 videos" },
  { say: "the one video failed", files: 1, done: 0, more: { failed: 1 }, state: "Up to date, but for 1 video" },
  {
    say: "one is being tried again",
    files: 64,
    done: 63,
    more: { retrying: [{ file: "a", title: "Heat (1995)", making: false, progress: null }] },
    state: "Up to date, but for 1 video",
  },
])("seek previews don't say every video has them when $say", async ({ files, done, more, state }) => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "done", waiting: null, files, done, to_go: 0, ...more })] },
    }),
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  expect(within(seek).getByText(state)).toBeTruthy();
  expect(within(seek).queryByText(/ha(s|ve) them\.$/)).toBeNull();
});

test("a run waiting to try again is scheduled, previews turned off are set aside, a lost Plex sign-in needs attention", async () => {
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: {
        items: [
          ...kinds([summary("live.guide", { state: "retrying" })]).items,
          summary("moving_in.plex", { state: "running" }),
        ],
      },
    }),
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: {
        ...queue,
        retrying: [
          { id: "g", kind: "live.guide", class: "new", queued: ago(HOUR), attempts: 1, next: soon(HOUR), error: "x" },
        ],
        retrying_total: 1,
      },
    }),
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "off" })] },
    }),
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: { state: "needs_sign_in", signed_in: false, report: false },
    }),
  });
  start("/activity/tasks");
  const guide = await card("Live TV guide");
  await waitFor(() => expect(within(guide).getByText(/failed and waits to try again/)).toBeTruthy());
  expect(groupOf(await card("Live TV guide"))).toBe("Scheduled");
  expect(groupOf(await card("Seek previews"))).toBe("Paused");
  const move = await card("Moving in from Plex");
  await waitFor(() => expect(within(move).getByText("Waiting for the Plex sign-in")).toBeTruthy());
  expect(groupOf(await card("Moving in from Plex"))).toBe("Needs attention");
});

test("Make them now asks, and Back to quiet hours takes its place with focus; Pause pauses only that kind", async () => {
  let answer = previews();
  const sent = signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "POST /api/v1/libraries/background/previews/now": () => {
      answer = previews({ asked_now: true, can_make_now: false, state: "making", waiting: null });
      return { status: 204 };
    },
    "POST /api/v1/jobs/kinds/playback.previews/pause": () => ({ status: 204 }),
  });
  start("/activity/tasks");
  let seek = await card("Seek previews");
  await userEvent.click(within(seek).getByRole("button", { name: "Seek previews: make them now" }));
  // Made now, the row moves from Scheduled to Working, and focus follows it there.
  const back = await screen.findByRole("button", { name: "Seek previews: back to quiet hours" });
  await waitFor(() => expect(document.activeElement).toBe(back));
  seek = await card("Seek previews");
  expect(groupOf(seek)).toBe("Working");
  expect(within(seek).getByText("Making them now, as you asked")).toBeTruthy();
  await userEvent.click(within(seek).getByRole("button", { name: "Pause Seek previews" }));
  await waitFor(() =>
    expect(sent.some((s) => s.route === "POST /api/v1/jobs/kinds/playback.previews/pause")).toBe(true),
  );
  expect(sent.some((s) => s.route.includes("/pause") && !s.route.includes("playback.previews"))).toBe(false);
});

test("states in words: giving way, paused, no transcoder, and working in quiet hours", async () => {
  let answer = previews({ waiting: "playback", can_make_now: false });
  let list = kinds();
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "GET /api/v1/jobs/kinds": () => ({ status: 200, body: list }),
  });
  start("/activity/tasks");
  let seek = await card("Seek previews");
  expect(within(seek).getByText("Giving way: something's playing")).toBeTruthy();
  expect(within(seek).getByText("It picks up a minute after playback stops.")).toBeTruthy();
  expect(within(seek).queryByRole("button", { name: "Seek previews: make them now" })).toBeNull();
  cleanup();

  answer = previews({ state: "paused", waiting: null, paused: { by: "Simon", since: ago(60_000) } });
  list = kinds([summary("playback.previews", { state: "paused" })]);
  start("/activity/tasks");
  seek = await card("Seek previews");
  expect(within(seek).getByText("Paused")).toBeTruthy();
  expect(within(seek).getByText(/^By Simon, today at .*Nothing more runs until it's resumed\.$/)).toBeTruthy();
  expect(within(seek).getByRole("button", { name: "Resume Seek previews" })).toBeTruthy();
  cleanup();

  answer = previews({ waiting: "transcoder", can_make_now: false });
  list = kinds();
  start("/activity/tasks");
  seek = await card("Seek previews");
  expect(within(seek).getByText("Can't run without the transcoder")).toBeTruthy();
  expect(within(seek).getByRole("link", { name: "Seek previews: transcoder settings" }).getAttribute("href")).toBe(
    "/settings/playback",
  );
  cleanup();

  answer = previews({
    state: "making",
    waiting: null,
    can_make_now: false,
    making: [{ file: "f", since: ago(1000), title: "The X-Files S06E14", why: "quiet_hours" }],
  });
  start("/activity/tasks");
  seek = await card("Seek previews");
  expect(within(seek).getByText("Working on The X-Files S06E14")).toBeTruthy();
  expect(within(seek).getByText(/^In quiet hours, until 7:00\sAM\./)).toBeTruthy();
});

test("failures put an up-to-date kind under Needs attention, with Try them again and See which", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "done", to_go: 0, done: 7160, failed: 2 })] },
    }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: {
        total: 2,
        items: ["a", "b"].map((file) => ({
          file,
          failed: ago(HOUR),
          library: { id: "l", name: "Movies" },
          path: `/media/Movies/${file}.mkv`,
          reason: "unreadable",
          root: "/media/Movies",
          said: "",
        })),
      },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": () => ({ status: 204 }),
    "POST /api/v1/libraries/background/previews/failed/b/retry": () => ({ status: 204 }),
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  expect(groupOf(seek)).toBe("Needs attention");
  expect(within(seek).getByText("Up to date, but for 2 videos")).toBeTruthy();
  expect(within(seek).getByText("2 videos couldn't be made")).toBeTruthy();
  await userEvent.click(within(seek).getByRole("button", { name: "Seek previews: try the failures again" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route.endsWith("/retry")).map((s) => s.route)).toEqual([
      "POST /api/v1/libraries/background/previews/failed/a/retry",
      "POST /api/v1/libraries/background/previews/failed/b/retry",
    ]),
  );
  await userEvent.click(within(seek).getByRole("button", { name: "Seek previews: see which failed" }));
  await waitFor(() => expect(at.current).toBe("/activity/tasks?kind=previews&show=failed"));
  const history = screen.getByRole("heading", { name: "Past runs", level: 2 });
  await waitFor(() => expect(document.activeElement).toBe(history));
  // The files that failed are History's rows, each with Try again.
  expect(await screen.findByRole("button", { name: "Try again: /media/Movies/a.mkv" })).toBeTruthy();
});

test("what went wrong trying failures again isn't said of the ones that fail after", async () => {
  let answer = previews({ state: "done", to_go: 0, done: 7161, failed: 1 });
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 1, items: [failure("a")] },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": () => {
      // It got there all the same.
      answer = { ...answer, failed: 0, retrying: [{ file: "a", making: false, title: "Heat" }] };
      return { status: 503, body: { code: "unavailable", message: "The transcoder isn't answering." } };
    },
  });
  start("/activity/tasks");
  await userEvent.click(
    within(await card("Seek previews")).getByRole("button", { name: "Seek previews: try the failures again" }),
  );
  await screen.findByText(/^Trying it again|^Trying 1 video again|^Trying the video again/);
  answer = { ...answer, failed: 1, retrying: [] };
  await screen.findByRole("button", { name: "Seek previews: try the failures again" }, { timeout: 8_000 });
  expect(screen.queryByText("The transcoder isn't answering.")).toBeNull();
}, 15_000);

const notTried = (reason: string, message: string) => ({
  status: 409,
  body: { code: "conflict", message, details: { reason } },
});

test("Try them again says and shows how many couldn't be tried and why, and goes only when some were", async () => {
  let answer = previews({ state: "done", to_go: 0, done: 7158, failed: 4 });
  const retry = (file: string) => `POST /api/v1/libraries/background/previews/failed/${file}/retry` as const;
  let offline = true;
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 4, items: ["a", "b", "c", "d"].map((f) => failure(f)) },
    }),
    [retry("a")]: () => {
      if (offline) return notTried("offline", "It's offline.");
      answer = { ...answer, failed: 3, retrying: [{ file: "a", making: false, title: "Heat" }] };
      return { status: 202 };
    },
    [retry("b")]: () => notTried("offline", "It's offline."),
    [retry("c")]: () => notTried("off", "They're off."),
    [retry("d")]: () => ({
      status: 404,
      body: { code: "not_found", message: "It's gone.", details: { reason: "settled" } },
    }),
  });
  start("/activity/tasks");
  const again = await within(await card("Seek previews")).findByRole("button", {
    name: "Seek previews: try the failures again",
  });
  const rest =
    "1 couldn't be tried: seek previews are off for its library. 1 is done or gone since: nothing to try again.";
  await userEvent.click(again);
  // Shown, and read out.
  const none = `2 couldn't be tried: their folders are offline. ${rest}`;
  await waitFor(() => expect(screen.getAllByText(none)).toHaveLength(2));
  expect(within(await card("Seek previews")).getByText(none)).toBeTruthy();
  expect(document.activeElement).toBe(again);

  offline = false;
  await userEvent.click(again);
  const some = `1 couldn't be tried: its folder is offline. ${rest}`;
  const trying = "Trying 1 again. If it fails the same way, it stays listed.";
  expect(await screen.findByText(`${trying} ${some}`)).toBeTruthy();
  const seek = await card("Seek previews");
  await within(seek).findByText("Trying it again");
  expect(within(seek).getByText(some)).toBeTruthy();
  const which = within(seek).getByRole("button", { name: "Seek previews: see which failed" });
  await waitFor(() => expect(document.activeElement).toBe(which));
});

test("the video being made says how far it's got, after its name, and when asked", async () => {
  const making = [
    { file: "f", since: ago(1000), title: "The X-Files S06E14", why: "quiet_hours" as const, progress: 38 },
  ];
  let answer = previews({ state: "making", waiting: null, can_make_now: false, making });
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
  });
  start("/activity/tasks");
  let seek = await card("Seek previews");
  expect(within(seek).getByText("Working on The X-Files S06E14").textContent).toBe(
    "Working on The X-Files S06E14 · 38\u00a0%",
  );
  cleanup();

  answer = previews({
    state: "making",
    waiting: null,
    asked_now: true,
    can_make_now: false,
    making: [{ ...making[0]!, why: "asked", progress: 71 }],
  });
  start("/activity/tasks");
  seek = await card("Seek previews");
  expect(
    within(seek).getByText(/^Working on The X-Files S06E14, 71\s%\. It still gives way when something plays\.$/),
  ).toBeTruthy();
});

/** A run that failed for good some hours ago, its error naming it. */
const failed = (id: string, hours: number) =>
  run("playback.probe", { id, outcome: "gave_up", error: `${id} isn't a video.`, ended: ago(hours * HOUR) });
const failure = (file: string, more: Record<string, unknown> = {}) => ({
  file,
  failed: ago(HOUR),
  library: { id: "l", name: "Movies" },
  path: `/media/Movies/${file}.mkv`,
  reason: "unreadable",
  root: "/media/Movies",
  said: "",
  ...more,
});

test("failures being tried again say which it's on and how far, in place of Try them again", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: {
        quiet_hours: hours,
        kinds: [
          previews({
            state: "done",
            to_go: 0,
            done: 7159,
            failed: 1,
            retrying: [
              { file: "b", making: false, title: "Heat" },
              { file: "a", making: true, progress: 38, title: "The X-Files S07E12" },
            ],
          }),
        ],
      },
    }),
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  // Still failures till they're made.
  expect(within(seek).getByText("Up to date, but for 3 videos")).toBeTruthy();
  const box = within(seek)
    .getByText(/^Trying 2 videos again/)
    .closest(".wl-fail") as HTMLElement;
  expect(box.classList.contains("is-trying")).toBe(true);
  expect(within(box).getByText(/^The X-Files S07E12: 38\s%$/)).toBeTruthy();
  expect(within(box).queryByRole("button", { name: "Seek previews: try the failures again" })).toBeNull();
  expect(within(box).getByRole("button", { name: "Seek previews: see which failed" })).toBeTruthy();
});

test("a failure being made again with no figure yet says it's being made, not next in line", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: {
        quiet_hours: hours,
        kinds: [previews({ state: "making", retrying: [{ file: "a", making: true, title: "Heat (1995)" }] })],
      },
    }),
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  expect(within(seek).getByText("Heat (1995): being made")).toBeTruthy();
});

test("Past runs' Failed leaves out those made when tried again", async () => {
  signedIn({
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: {
        total: 1,
        items: [failure("made", { retry: { state: "made", ended: ago(60_000), same_way: false } }), failure("bad")],
      },
    }),
  });
  start("/activity/tasks?kind=previews&show=failed");
  const history = (await screen.findByRole("heading", { name: "Past runs", level: 2 })).closest(
    "section",
  ) as HTMLElement;
  expect(await within(history).findByText("/media/Movies/bad.mkv")).toBeTruthy();
  expect(within(history).queryByText(/^Made when tried again/)).toBeNull();
});

test("Past runs: a failure tried again says how it's going, then what came of it, in its own row", async () => {
  let asked = false;
  const sent = signedIn({
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: {
        total: 4,
        items: [
          failure("waits", { retry: { state: "waiting", same_way: false } }),
          failure("makes", { retry: { state: "making", progress: 38, same_way: false } }),
          failure("made", { retry: { state: "made", ended: ago(60_000), same_way: false } }),
          failure("again", { retry: { state: "failed", ended: ago(60_000), same_way: true } }),
          failure("fresh", asked ? { retry: { state: "waiting", same_way: false } } : {}),
        ],
      },
    }),
    "POST /api/v1/libraries/background/previews/failed/fresh/retry": () => {
      asked = true;
      return { status: 202, body: {} };
    },
  });
  start("/activity/tasks?kind=previews");
  const history = (await screen.findByRole("heading", { name: "Past runs", level: 2 })).closest(
    "section",
  ) as HTMLElement;
  const row = async (file: string) =>
    (await within(history).findByText(`/media/Movies/${file}.mkv`)).closest("li") as HTMLElement;
  const waits = await row("waits");
  expect(waits.classList.contains("is-retrying")).toBe(true);
  expect(within(waits).getByText("Trying again: next in line")).toBeTruthy();
  expect(within(waits).queryByRole("button")).toBeNull();
  expect((await row("makes")).querySelector(".tk-out")?.textContent).toBe("Trying again · 38\u00a0%");
  // Made: the path and the button go.
  expect(within(history).queryByText("/media/Movies/made.mkv")).toBeNull();
  const made = within(history)
    .getByText(/^Made when tried again, /)
    .closest("li") as HTMLElement;
  expect(made.classList.contains("is-failed")).toBe(false);
  expect(within(made).queryByRole("button")).toBeNull();
  const again = await row("again");
  expect(within(again).getByText(/^Failed again at .*, the same way\. /)).toBeTruthy();
  expect(within(again).getByRole("button", { name: "Try again: /media/Movies/again.mkv" })).toBeTruthy();

  // Try again: the row says how it's going in place of its button, focus on it.
  const fresh = await row("fresh");
  await userEvent.click(within(fresh).getByRole("button", { name: "Try again: /media/Movies/fresh.mkv" }));
  expect(sent.some((s) => s.route === "POST /api/v1/libraries/background/previews/failed/fresh/retry")).toBe(true);
  expect(await within(fresh).findByText("Trying again: next in line")).toBeTruthy();
  expect(document.activeElement).toBe(fresh.querySelector(".tk-out"));
});

test("what came of failures tried again is said once the last ends", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let retrying = [{ file: "a", making: true, progress: 81, title: "The X-Files S07E12" }];
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "done", to_go: 0, done: 7161, retrying })] },
    }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: {
        total: 1,
        items: [failure("a", { retry: { state: "made", ended: ago(1000), same_way: false } })],
      },
    }),
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  expect(within(seek).getByText("Trying it again")).toBeTruthy();
  retrying = [];
  await act(async () => {
    await vi.advanceTimersByTimeAsync(5_000);
  });
  expect(await screen.findByText("The X-Files S07E12: seek previews made.")).toBeTruthy();
});

test("a new server's cards say there's nothing to do yet, with no Add a library", async () => {
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: {
        items: kinds().items.map((k) => ({ ...k, last_run: null, last_checked: null, state: "idle" })),
      },
    }),
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ files: 0, done: 0, to_go: 0, state: "never_run" })] },
    }),
  });
  start("/activity/tasks");
  const scans = await card("Scans");
  expect(within(scans).getByText("Nothing to do yet")).toBeTruthy();
  expect(within(scans).getByText("Hasn't run yet")).toBeTruthy();
  const backups = await card("Backups");
  expect(within(backups).getByText(/^Next/)).toBeTruthy();
  expect(screen.queryByRole("link", { name: /Add a library/ })).toBeNull();
  expect(screen.getByText("Nothing has finished yet. Each job shows here as it ends.")).toBeTruthy();
});

test("History: a row per run by day, a night of seek previews as one row, failures with their reason", async () => {
  atThree();
  const night = (
    id: string,
    started: number,
    ended: number,
    done: number,
    stopped: "playback" | "quiet_hours",
    more: Partial<Run> = {},
  ) =>
    run("playback.previews", {
      ...more,
      id,
      job: "backlog",
      started: ago(started),
      ended: ago(ended),
      done,
      outcome: "stopped",
      stopped_for: stopped,
    });
  const asked: string[] = [];
  const video = (n: number, error: string | null = null) => item(`Video ${n}`, { error });
  const again = (n: number, error: string | null = null) => ({ ...video(n, error), again: true });
  const items = (id: string, list: Item[]) => itemsOf(run("playback.previews", { id }), () => list);
  signedIn({
    "GET /api/v1/jobs/runs/n1/items": items("n1", [video(1), again(2), again(4), again(5, "unreadable")]),
    // Video 2 given way to, and made again by the night's second run; which couldn't make 4, and made 5.
    "GET /api/v1/jobs/runs/n2/items": items("n2", [video(2), video(3), video(4, "unreadable"), video(5)]),
    "GET /api/v1/jobs/runs": (_, url) => {
      asked.push(url.search);
      // Neither the probe nor the previews belong to either kind of scan.
      if (url.searchParams.has("kind")) return { status: 200, body: { items: [] } };
      return {
        status: 200,
        body: {
          items: [
            run("playback.probe", {
              id: "bad",
              outcome: "gave_up",
              error: "The disk reported an error while reading it.",
              subject: { library: "Movies", path: "/media/Movies/Fall 2.mkv" },
              ended: ago(HOUR),
            }),
            night("n2", 2.5 * HOUR, 2 * HOUR, 92, "quiet_hours", { failed: 1 }),
            night("n1", 4 * HOUR, 3 * HOUR, 40, "playback", { failed: 1, done_again: 2, failed_again: 1 }),
          ],
        },
      };
    },
  });
  start("/activity/tasks");
  const history = (await screen.findByRole("heading", { name: "Past runs", level: 2 })).closest(
    "section",
  ) as HTMLElement;
  // Each file once: of 132 made and 2 not, the second run did 2 and 1 of the first's again.
  expect(await within(history).findByText("130 videos")).toBeTruthy();
  expect(within(history).getByText(/^Made, giving way once at.*1 /)).toBeTruthy();
  const which = within(history).getByRole("button", { name: "Which" });
  await userEvent.click(which);
  expect(which.getAttribute("aria-expanded")).toBe("true");
  // The night's videos, the earliest run's first, each once; what wasn't kept is counted.
  const videos = await within(history).findByText("Video 1");
  const list = videos.closest("ul") as HTMLElement;
  expect(
    within(list)
      .getAllByRole("listitem")
      .map((li) => li.textContent),
  ).toEqual(["Video 1", "Video 2", "Video 3", "Video 5", "And 126 more"]);
  expect(within(history).getByText("The disk reported an error while reading it.")).toBeTruthy();
  expect(within(history).getByText("/media/Movies/Fall 2.mkv")).toBeTruthy();

  await userEvent.selectOptions(within(history).getByRole("combobox", { name: "Kind" }), "scans");
  await waitFor(() => expect(asked).toContain("?kind=scan.location"));
  expect(asked).toContain("?kind=scan.walks");
  await userEvent.click(within(history).getByRole("radio", { name: /^Failed/ }));
  await waitFor(() => expect(asked).toContain("?kind=scan.location&failures=true"));
});

// The icons, as drawn.
const ALERT = "M12 3 2.5 20h19z M12 10v4 M12 17h.01";
const MINUS = "M5 12h14";
test.each([
  { did: { failed: 2 }, says: "2 videos couldn't be made", icon: ALERT },
  { did: { failed: 1, outcome: "stopped", stopped_for: "playback" }, says: "1 video couldn't be made", icon: ALERT },
  { did: { skipped: 3 }, says: "None made", icon: MINUS },
  { did: { outcome: "stopped", stopped_for: "playback" }, says: /^None made, giving way once at \d/, icon: MINUS },
] as const)("Past runs: a night that made none doesn't say it made any: $says", async ({ did, says, icon }) => {
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [run("playback.previews", did)] } }),
  });
  start("/activity/tasks");
  const words = await screen.findByText(says, { selector: ".tk-out span" });
  const row = words.closest("li") as HTMLElement;
  expect(within(row).queryByText(/\d+ videos?$/)).toBeNull();
  expect(within(row).queryByText(/^Made/)).toBeNull();
  expect(within(row).queryByRole("button")).toBeNull();
  expect(row.querySelector(".tk-out path")?.getAttribute("d")).toBe(icon);
});

test("History: checks that found nothing at a day's foot; a run's failed files open, and try again", async () => {
  const today = new Date();
  const dayStart = new Date(
    new Intl.DateTimeFormat("en-CA", { timeZone: "America/New_York" }).format(today) + "T00:00:00-05:00",
  );
  const sent = signedIn({
    "GET /api/v1/jobs/stats": () => ({
      status: 200,
      body: {
        days: 30,
        time_zone: "America/New_York",
        items: [
          {
            kind: "scan.walks",
            runs: 1,
            failed_runs: 0,
            done: 0,
            failed: 0,
            skipped: 0,
            busy_ms: 0,
            checks: 118,
            per_item_ms: null,
            days: [{ start: dayStart.toISOString(), runs: 1, done: 0, failed: 0, skipped: 0, busy_ms: 0, checks: 118 }],
            nights: null,
          },
        ],
      },
    }),
    "GET /api/v1/jobs/runs": () => ({
      status: 200,
      body: {
        items: [run("playback.probe", { id: "r", done: 40, failed: 2, ended: ago(60_000), started: ago(90_000) })],
      },
    }),
    "GET /api/v1/jobs/runs/r/items": itemsOf(run("playback.probe", { id: "r" }), () => [
      item("Heat (1995)", { error: "ffprobe" }),
      item("b", { title: null, error: "probe_too_long" }),
      item("Ronin (1998)"),
    ]),
    "POST /api/v1/jobs/runs/r/retry": () => ({ status: 202, body: { retried: 2, not_tried: [] } }),
  });
  start("/activity/tasks");
  const history = (await screen.findByRole("heading", { name: "Past runs", level: 2 })).closest(
    "section",
  ) as HTMLElement;
  expect(await within(history).findByText("And 118 checks that found nothing new.")).toBeTruthy();
  await userEvent.click(within(history).getByRole("button", { name: "Which" }));
  expect(
    await within(history).findByText("Heat (1995): the file couldn't be read: it may be damaged or not a video."),
  ).toBeTruthy();
  expect(within(history).getByText("/m/b.mkv: reading it took too long.")).toBeTruthy();
  // Only the failures: the files read aren't what Which is for here.
  expect(within(history).queryByText("Ronin (1998)")).toBeNull();
  await userEvent.click(
    within(history).getByRole("button", { name: "Try the files that failed again: Reading files" }),
  );
  await waitFor(() => expect(sent.map((s) => s.route)).toContain("POST /api/v1/jobs/runs/r/retry"));

  // With failures only, no checks.
  await userEvent.click(within(history).getByRole("radio", { name: /^Failed/ }));
  await waitFor(() => expect(within(history).queryByText(/checks that found nothing new/)).toBeNull());
});

test("Past runs: a day with nothing but checks shows them, once its runs would have been read", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-11-27T17:00:00Z"));
  const day = (start: string, checks: number) => ({
    start,
    runs: 0,
    done: 0,
    failed: 0,
    skipped: 0,
    busy_ms: 0,
    checks,
  });
  const scan = (id: string, ended: string) => run("scan.location", { id, started: ended, ended, done: 2 });
  signedIn({
    "GET /api/v1/jobs/stats": () => ({
      status: 200,
      body: {
        days: 30,
        time_zone: "America/New_York",
        items: [
          {
            kind: "scan.walks",
            runs: 0,
            failed_runs: 0,
            done: 0,
            failed: 0,
            skipped: 0,
            busy_ms: 0,
            checks: 27,
            per_item_ms: null,
            days: [
              day("2026-11-24T05:00:00Z", 7),
              day("2026-11-26T05:00:00Z", 11),
              // Nothing at all, not even a check.
              day("2026-11-25T05:00:00Z", 0),
              day("2026-11-27T05:00:00Z", 9),
            ],
            nights: null,
          },
        ],
      },
    }),
    "GET /api/v1/jobs/runs": (_, url) => ({
      status: 200,
      body: url.searchParams.get("after")
        ? { items: [scan("old", "2026-11-23T15:00:00Z")] }
        : { items: [scan("new", "2026-11-27T15:00:00Z"), scan("mid", "2026-11-25T15:00:00Z")], next: "more" },
    }),
  });
  start("/activity/tasks");
  const history = (await screen.findByRole("heading", { name: "Past runs", level: 2 })).closest(
    "section",
  ) as HTMLElement;
  const days = () =>
    within(history)
      .getAllByRole("region")
      .filter((r) => r !== history)
      .map((r) => [
        within(r).getByRole("heading", { level: 3 }).textContent,
        within(r).queryAllByRole("listitem").length,
        within(r).queryByText(/checks that found nothing new/)?.textContent ?? null,
      ]);
  await within(history).findByText("And 11 checks that found nothing new.");
  // November 24's runs may be on the next page: it waits for them.
  expect(days()).toEqual([
    ["Today", 1, "And 9 checks that found nothing new."],
    ["Yesterday", 0, "And 11 checks that found nothing new."],
    ["Wednesday, November 25", 1, null],
  ]);
  await userEvent.click(within(history).getByRole("button", { name: "Show earlier" }));
  await within(history).findByText("And 7 checks that found nothing new.");
  expect(days().slice(3)).toEqual([
    ["Tuesday, November 24", 0, "And 7 checks that found nothing new."],
    ["Monday, November 23", 1, null],
  ]);
});

test("a kind that has only checked is up to date, with no word that it hasn't run", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "done", to_go: 0, done: 7162 })] },
    }),
  });
  start("/activity/tasks");
  // Metadata with no provider: its runs only waited, and are folded into the checks.
  const identifying = await card("Identifying");
  expect(within(identifying).getByText("Up to date")).toBeTruthy();
  const seek = await card("Seek previews");
  expect(within(seek).getByText("Up to date")).toBeTruthy();
  for (const row of [identifying, seek]) expect(within(row).queryByText("Hasn't run yet")).toBeNull();
});

test("a kind that has only checked doesn't say it hasn't run while it's paused or waiting either", async () => {
  signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([summary("metadata.match", { state: "paused" }), summary("scan.location", { state: "waiting" })]),
    }),
  });
  start("/activity/tasks");
  for (const row of [await card("Identifying"), await card("Scans")]) {
    expect(within(row).queryByText("Hasn't run yet")).toBeNull();
  }
});

test("Past runs: a kind that has only checked shows its days of checks", async () => {
  const day = new Date();
  day.setHours(0, 0, 0, 0);
  const counts = { runs: 0, done: 0, failed: 0, skipped: 0, busy_ms: 0, checks: 9 };
  signedIn({
    "GET /api/v1/jobs/stats": () => ({
      status: 200,
      body: {
        days: 30,
        items: [
          {
            ...counts,
            kind: "metadata.match",
            failed_runs: 0,
            per_item_ms: null,
            days: [{ ...counts, start: day.toISOString() }],
            nights: null,
          },
        ],
      },
    }),
  });
  start("/activity/tasks?kind=identifying");
  expect(await screen.findByText("And 9 checks that found nothing new.")).toBeTruthy();
  expect(screen.queryByText("Nothing here yet.")).toBeNull();
});

test("Past runs: with failures only, a first page with nothing to list goes on to the next", async () => {
  let earlier: Run[] = [run("playback.probe", { id: "bad", outcome: "gave_up", error: "It isn't a video." })];
  signedIn({
    "GET /api/v1/jobs/runs": (_, url) => ({
      status: 200,
      body: url.searchParams.get("after") ? { items: earlier } : { items: [], next: "more" },
    }),
  });
  start("/activity/tasks?show=failed");
  expect(await screen.findByText("It isn't a video.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Show earlier" })).toBeNull();
  cleanup();

  earlier = [];
  start("/activity/tasks?show=failed");
  expect(await screen.findByText("Nothing failed.")).toBeTruthy();
});

test("Past runs: nothing isn't said to have failed when the earlier ones can't be read", async () => {
  signedIn({
    "GET /api/v1/jobs/runs": (_, url) =>
      url.searchParams.get("after")
        ? { status: 400, body: { code: "bad_request", message: "That page is gone." } }
        : { status: 200, body: { items: [], next: "more" } },
  });
  start("/activity/tasks?show=failed");
  expect(await screen.findByText("That page is gone.", {}, { timeout: 8_000 })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Show earlier" })).toBeTruthy();
  expect(screen.queryByText("Nothing failed.")).toBeNull();
}, 15_000);

/**
 * A button pressed by keyboard, whose request is held until focus has gone, if it's to: a browser
 * lets go of a button's focus as it's disabled, and the tests' own doesn't.
 */
function held() {
  let gone = Promise.resolve();
  return {
    pressed: () => gone,
    press: async (button: HTMLButtonElement, meanwhile?: () => void) => {
      let go = () => {};
      gone = new Promise((resolve) => (go = resolve));
      button.focus();
      await userEvent.keyboard("{Enter}");
      if (button.disabled) button.blur();
      meanwhile?.();
      go();
    },
  };
}

test("Past runs: a night's Which lists the videos its row counts, not one a later run made again", async () => {
  const first = run("playback.previews", { id: "first", done: 2, done_again: 1, failed: 1 });
  signedIn({
    // With failures only, the later run, which made everything, isn't among them.
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [first] } }),
    "GET /api/v1/jobs/runs/first/items": itemsOf(first, () => [
      item("Heat (1995)"),
      item("Ronin (1998)", { again: true }),
      item("Tenet (2020)", { error: "unreadable" }),
    ]),
  });
  start("/activity/tasks?show=failed");
  expect(await screen.findByText("1 video")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Which" }));
  expect(await screen.findByText("Heat (1995)")).toBeTruthy();
  expect(screen.queryByText("Ronin (1998)")).toBeNull();
});

test("Past runs: a night's open Which stays shown while a later run changes what it counts", async () => {
  let first = run("playback.previews", { id: "first", done: 2 });
  const stopped = run("playback.probe", { id: "stopped", job: "j", outcome: "failed", error: "The disk was away." });
  let answer = () => {};
  const later = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [stopped, first] } }),
    "GET /api/v1/jobs/runs/first/items": async (...asked) => {
      const again = first.done_again === 1;
      if (again) await later;
      return itemsOf(first, () => [item("Heat"), item("Ronin", { again })])(...asked);
    },
    "POST /api/v1/jobs/j/run-now": () => {
      first = { ...first, done_again: 1 };
      return { status: 202, body: {} };
    },
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: {
        ...queue,
        retrying: [
          {
            id: "j",
            kind: "playback.probe",
            class: "new",
            queued: ago(HOUR),
            attempts: 1,
            next: soon(HOUR),
            error: "x",
          },
        ],
      },
    }),
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  expect(await screen.findByText("Ronin")).toBeTruthy();
  // The page is read again, and the night's row says one fewer.
  await userEvent.click(screen.getByRole("button", { name: "Try again: Reading files" }));
  expect(await screen.findByText("1 video")).toBeTruthy();
  expect(screen.getByText("Heat")).toBeTruthy();
  answer();
  await waitFor(() => expect(screen.queryByText("Ronin")).toBeNull());
  expect(screen.getByText("Heat")).toBeTruthy();
});

test("Past runs: a video two runs of a night made is listed once, though only one's answer says so yet", async () => {
  const [first, second] = ["first", "second"].map((id) => run("playback.previews", { id, done: 1 }));
  const items = (of: Run) => itemsOf(of, () => [item("Heat")]);
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [second, first] } }),
    "GET /api/v1/jobs/runs/first/items": items(first!),
    "GET /api/v1/jobs/runs/second/items": items(second!),
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  expect(await screen.findAllByText("Heat")).toHaveLength(1);
});

/** The nth of a night's videos, n to m. */
const videos = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => `Video ${from + i}`);

test("Past runs: Show more reads the rest of a night's videos, across its runs, focus on the first that came", async () => {
  atThree();
  const first = run("playback.previews", {
    id: "first",
    job: "n",
    done: 57,
    started: ago(4 * HOUR),
    ended: ago(3 * HOUR),
  });
  const second = run("playback.previews", { id: "second", job: "n", done: 15, started: ago(2.5 * HOUR) });
  const busy = held();
  let refuse = false;
  const slowly =
    (route: Route): Route =>
    async (...asked) => {
      await busy.pressed();
      if (refuse) return { status: 503, body: { code: "unavailable", message: "Try again soon." } };
      return route(...asked);
    };
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [second, first] } }),
    "GET /api/v1/jobs/runs/first/items": slowly(itemsOf(first, () => videos(1, 57).map((v) => item(v)))),
    "GET /api/v1/jobs/runs/second/items": slowly(itemsOf(second, () => videos(58, 72).map((v) => item(v)))),
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  const list = (await screen.findByText("Video 1")).closest("ul") as HTMLElement;
  const shown = () =>
    within(list)
      .getAllByRole("listitem")
      .map((li) => li.textContent);
  expect(shown()).toEqual([...videos(1, 10), "And 62 more"]);
  const more = () => screen.findByRole<HTMLButtonElement>("button", { name: "Show more" });
  // One it can't read leaves it on the button, saying so.
  refuse = true;
  await busy.press(await more());
  expect(await screen.findByText("Try again soon.", {}, { timeout: 8_000 })).toBeTruthy();
  expect(document.activeElement).toBe(await more());
  refuse = false;
  await busy.press(await more());
  await waitFor(() => expect(shown()).toEqual([...videos(1, 60), "And 12 more"]));
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Video 11"));
  // The last page: the button goes, and focus still has the first it brought.
  await busy.press(await more());
  await waitFor(() => expect(shown()).toEqual(videos(1, 72)));
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Video 61"));
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
}, 15_000);

test("Past runs: a night that changes while Show more reads it lists each video once", async () => {
  const night = run("playback.previews", { id: "n", done: 30 });
  let list = videos(1, 30);
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [night] } }),
    "GET /api/v1/jobs/runs/n/items": itemsOf(night, () => list.map((v) => item(v))),
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  expect(await screen.findByText("Video 10")).toBeTruthy();
  // One more came first: the next page starts with one already listed.
  list = ["Video 0", ...list];
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByText("Video 30")).toBeTruthy();
  expect(screen.getAllByText("Video 10")).toHaveLength(1);
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Video 11"));
});

test("Past runs: Try them again says and shows why files weren't tried, and stays while they can be", async () => {
  const read = run("playback.probe", { id: "r", done: 40, failed: 3 });
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [read] } }),
    "GET /api/v1/jobs/runs/r/items": itemsOf(read, () => ["a", "b", "c"].map((id) => item(id, { error: "ffprobe" }))),
    "POST /api/v1/jobs/runs/r/retry": () => ({
      status: 202,
      body: {
        retried: 0,
        not_tried: [
          { reason: "settled", files: 1 },
          { reason: "offline", files: 2 },
        ],
      },
    }),
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  const again = await screen.findByRole("button", { name: "Try the files that failed again: Reading files" });
  await userEvent.click(again);
  const why = "1 is done or gone since: nothing to try again. 2 couldn't be tried: their folders are offline.";
  await waitFor(() => expect(screen.getAllByText(why)).toHaveLength(2));
  await waitFor(() => expect(again.getAttribute("aria-disabled")).not.toBe("true"));
  expect(document.activeElement).toBe(again);
});

test("Past runs: Try again on a file that can't be tried says why in its row", async () => {
  const why = "It can't be tried again without the transcoder.";
  signedIn({
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 1, items: [failure("a")] },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": () => notTried("no_transcoder", why),
  });
  start("/activity/tasks?kind=previews");
  const again = await screen.findByRole("button", { name: "Try again: /media/Movies/a.mkv" });
  await userEvent.click(again);
  expect(await within(again.closest("li") as HTMLElement).findByText(why)).toBeTruthy();
  expect(document.activeElement).toBe(again);
});

test("Past runs: why a file couldn't be tried isn't said of a later failure", async () => {
  const why = "It can't be tried now: the folder it's in is offline.";
  let retry: Record<string, unknown> = {};
  signedIn({
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 1, items: [failure("a", retry)] },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": () => notTried("offline", why),
  });
  const { client } = start("/activity/tasks?kind=previews");
  await userEvent.click(await screen.findByRole("button", { name: "Try again: /media/Movies/a.mkv" }));
  const row = (await screen.findByText(why, { selector: "small" })).closest("li") as HTMLElement;
  // The folder came back, and Try them again on the card tried it.
  retry = { retry: { state: "failed", ended: ago(1000), same_way: true } };
  await act(() => client.invalidateQueries({ queryKey: ["settings"] }));
  expect(await within(row).findByText(/^Failed again at/)).toBeTruthy();
  expect(within(row).queryByText(why)).toBeNull();
});

test("Past runs: Show more still brings files when the list is read again meanwhile", async () => {
  const read = run("playback.probe", { id: "r", done: 40, failed: 70 });
  const files = Array.from({ length: 70 }, (_, i) => item(`File ${i + 1}`, { error: "ffprobe" }));
  let answer = () => {};
  const answered = new Promise<void>((resolve) => (answer = resolve));
  let page = () => {};
  const paged = new Promise<void>((resolve) => (page = resolve));
  const list = itemsOf(read, () => files);
  let nexts = 0;
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [read] } }),
    "GET /api/v1/jobs/runs/r/items": async (...asked) => {
      // The next page, the first time it's asked for, is on its way till the list is read again.
      if (asked[1].searchParams.get("after") && ++nexts === 1) await paged;
      return list(...asked);
    },
    "POST /api/v1/jobs/runs/r/retry": async () => {
      await answered;
      return { status: 202, body: { retried: 0, not_tried: [{ reason: "offline", files: 70 }] } };
    },
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  await userEvent.click(await screen.findByRole("button", { name: "Try the files that failed again: Reading files" }));
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  await waitFor(() => expect(nexts).toBe(1));
  answer();
  expect(await screen.findByText(/^File 70:/)).toBeTruthy();
  expect(nexts).toBe(2);
  page();
});

test("Past runs: Show more waits for the list being read again, rather than leaving it as it was", async () => {
  const read = run("playback.probe", { id: "r", done: 40, failed: 70 });
  let retried = false;
  const files = () => Array.from({ length: 70 }, (_, i) => item(`File ${i + 1}`, { error: "ffprobe", retried }));
  let answer = () => {};
  const later = new Promise<void>((resolve) => (answer = resolve));
  let reads = 0;
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [read] } }),
    "GET /api/v1/jobs/runs/r/items": async (...asked) => {
      if (retried && ++reads === 1) await later;
      return itemsOf(read, files)(...asked);
    },
    "POST /api/v1/jobs/runs/r/retry": () => {
      retried = true;
      return { status: 202, body: { retried: 70, not_tried: [] } };
    },
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  const name = "Try the files that failed again: Reading files";
  await userEvent.click(await screen.findByRole("button", { name }));
  await waitFor(() => expect(reads).toBe(1));
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  answer();
  expect(await screen.findByText("File 70: tried again")).toBeTruthy();
  expect(screen.getByText("File 1: tried again")).toBeTruthy();
  expect(screen.queryByRole("button", { name })).toBeNull();
});

test("Past runs: Try them again that goes since they were tried elsewhere hands on its focus", async () => {
  const read = run("playback.probe", { id: "r", done: 40, failed: 1 });
  let retried = false;
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [read] } }),
    "GET /api/v1/jobs/runs/r/items": itemsOf(read, () => [item("Heat", { error: "ffprobe", retried })]),
    "POST /api/v1/jobs/runs/r/retry": () => {
      retried = true;
      return { status: 404, body: { code: "not_found", message: "Nothing to try." } };
    },
  });
  start("/activity/tasks");
  const which = await screen.findByRole("button", { name: "Which" });
  await userEvent.click(which);
  const name = "Try the files that failed again: Reading files";
  await userEvent.click(await screen.findByRole("button", { name }));
  expect(await screen.findByText("Heat: tried again")).toBeTruthy();
  expect(screen.queryByRole("button", { name })).toBeNull();
  expect(document.activeElement).toBe(which);
});

test("Past runs: a run that comes while a night's list is first read is in it", async () => {
  atThree();
  const [first, second] = ["first", "second"].map((id) =>
    run("playback.previews", { id, job: "n", done: 1, started: ago(id === "first" ? 2 * HOUR : HOUR) }),
  );
  let runs = [first];
  let answer = () => {};
  const later = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: runs } }),
    "GET /api/v1/jobs/runs/first/items": async (...asked) => {
      await later;
      return itemsOf(first!, () => [item("Heat")])(...asked);
    },
    "GET /api/v1/jobs/runs/second/items": itemsOf(second!, () => [item("Ronin")]),
  });
  const { client } = start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  runs = [second, first];
  await act(() =>
    client.invalidateQueries({ queryKey: ["activity"], predicate: (q) => q.queryKey[1] !== "run-items" }),
  );
  expect(await screen.findByText("2 videos")).toBeTruthy();
  answer();
  expect(await screen.findByText("Heat")).toBeTruthy();
  expect(await screen.findByText("Ronin")).toBeTruthy();
});

test("Trying one from its row, or finding it gone, takes it out of what the card said couldn't be tried", async () => {
  const ids = ["a", "b", "c"];
  let back = false;
  const retry = (file: string) => `POST /api/v1/libraries/background/previews/failed/${file}/retry` as const;
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "done", to_go: 0, done: 7159, failed: 3 })] },
    }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 3, items: ids.map((id) => failure(id)) },
    }),
    [retry("a")]: () => (back ? { status: 202 } : notTried("offline", "It's offline.")),
    [retry("b")]: () =>
      back
        ? { status: 404, body: { code: "not_found", message: "It's gone.", details: { reason: "settled" } } }
        : notTried("offline", "It's offline."),
    [retry("c")]: () => notTried("offline", "It's offline."),
  });
  start("/activity/tasks?kind=previews");
  const says = async (what: string) => expect(await within(await card("Seek previews")).findByText(what)).toBeTruthy();
  await userEvent.click(
    await within(await card("Seek previews")).findByRole("button", { name: "Seek previews: try the failures again" }),
  );
  await says("3 couldn't be tried: their folders are offline.");
  back = true;
  const row = (id: string) => screen.findByRole("button", { name: `Try again: /media/Movies/${id}.mkv` });
  await userEvent.click(await row("c"));
  await says("3 couldn't be tried: their folders are offline.");
  await userEvent.click(await row("a"));
  await says("2 couldn't be tried: their folders are offline.");
  await userEvent.click(await row("b"));
  await says("1 couldn't be tried: its folder is offline.");
});

test("Past runs: Try them again that goes wrong says so in the page", async () => {
  const read = run("playback.probe", { id: "r", done: 40, failed: 1 });
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [read] } }),
    "GET /api/v1/jobs/runs/r/items": itemsOf(read, () => [item("Heat", { error: "ffprobe" })]),
    "POST /api/v1/jobs/runs/r/retry": () => ({
      status: 503,
      body: { code: "unavailable", message: "Try again soon." },
    }),
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  await userEvent.click(await screen.findByRole("button", { name: "Try the files that failed again: Reading files" }));
  const list = screen.getByText(/^Heat:/).closest(".tk-which") as HTMLElement;
  expect(await within(list).findByText("Try again soon.")).toBeTruthy();
});

test("Try them again on jobs that ended meanwhile doesn't say it's trying them", async () => {
  const job = { id: "j", kind: "scan.location", class: "new", queued: ago(HOUR), attempts: 1, next: soon(HOUR) };
  signedIn({
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: { ...queue, retrying: [{ ...job, error: "The disk was away." }], retrying_total: 1 },
    }),
    "POST /api/v1/jobs/j/run-now": () => ({ status: 404, body: { code: "not_found", message: "It's gone." } }),
  });
  start("/activity/tasks");
  await userEvent.click(
    await within(await card("Scans")).findByRole("button", { name: "Scans: try the failures again" }),
  );
  await waitFor(() =>
    expect(screen.getAllByText("1 is done or gone since: nothing to try again.").length).toBeGreaterThan(0),
  );
  expect(screen.queryByText(/^Trying 1 again/)).toBeNull();
});

test("Past runs: Show earlier reads on past pages that add no row, and stops at the last", async () => {
  const pages: Record<string, { items: Run[]; next?: string }> = {
    "": { items: [failed("A", 1)], next: "2" },
    // The most the server reads at once had nothing to list.
    "2": { items: [], next: "3" },
    "3": { items: [], next: "4" },
    "4": { items: [failed("B", 2)], next: "5" },
    "5": { items: [], next: "6" },
    "6": { items: [] },
  };
  const sent = signedIn({
    "GET /api/v1/jobs/runs": (_, url) => ({ status: 200, body: pages[url.searchParams.get("after") ?? ""] }),
  });
  const asked = () => sent.filter((s) => s.route === "GET /api/v1/jobs/runs").length;
  start("/activity/tasks?show=failed");
  expect(await screen.findByText("A isn't a video.")).toBeTruthy();
  const before = asked();
  await userEvent.click(screen.getByRole("button", { name: "Show earlier" }));
  expect(await screen.findByText("B isn't a video.")).toBeTruthy();
  expect(asked() - before).toBe(3);
  // It doesn't go on by itself once it has brought something.
  await userEvent.click(await screen.findByRole("button", { name: "Show earlier" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: /^(Show earlier|Loading…)$/ })).toBeNull());
  expect(asked() - before).toBe(5);
});

test("Past runs: Show earlier keeps its place while it reads, then gives it to the first row it brought", async () => {
  let refuse = false;
  const pages: Record<string, { items: Run[]; next?: string }> = {
    "": { items: [failed("A", 1)], next: "2" },
    "2": { items: [failed("B", 2), failed("C", 3)], next: "3" },
    "3": { items: [failed("D", 4)], next: "4" },
    "4": { items: [] },
  };
  const busy = held();
  signedIn({
    "GET /api/v1/jobs/runs": async (_, url) => {
      const after = url.searchParams.get("after") ?? "";
      if (after) await busy.pressed();
      if (after && refuse) return { status: 400, body: { code: "bad_request", message: "That page is gone." } };
      return { status: 200, body: pages[after] };
    },
  });
  start("/activity/tasks?show=failed");
  const row = async (id: string) => (await screen.findByText(`${id} isn't a video.`)).closest("li");
  await row("A");
  const press = async () => busy.press(await screen.findByRole<HTMLButtonElement>("button", { name: "Show earlier" }));
  await press();
  const b = await row("B");
  await waitFor(() => expect(document.activeElement).toBe(b));
  // One it can't read leaves it on the button, to press again.
  refuse = true;
  await press();
  expect(await screen.findByText("That page is gone.")).toBeTruthy();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Show earlier" }));
  refuse = false;
  // The notice's own Try again reads them too, and goes.
  await busy.press(screen.getByRole<HTMLButtonElement>("button", { name: "Try again" }));
  const d = await row("D");
  await waitFor(() => expect(document.activeElement).toBe(d));
  // Nothing more, and the button gone: the row that was above it.
  await press();
  await waitFor(() => expect(screen.queryByRole("button", { name: /^(Show earlier|Loading…)$/ })).toBeNull());
  expect(document.activeElement).toBe(d);
});

test("Past runs: Show earlier leaves focus where it was moved to meanwhile", async () => {
  const busy = held();
  signedIn({
    "GET /api/v1/jobs/runs": async (_, url) => {
      if (!url.searchParams.get("after")) return { status: 200, body: { items: [failed("A", 1)], next: "2" } };
      await busy.pressed();
      return { status: 200, body: { items: [failed("B", 2)] } };
    },
  });
  start("/activity/tasks?show=failed");
  const kind = await screen.findByRole("combobox", { name: "Kind" });
  await busy.press(await screen.findByRole<HTMLButtonElement>("button", { name: "Show earlier" }), () => kind.focus());
  expect(await screen.findByText("B isn't a video.")).toBeTruthy();
  expect(document.activeElement).toBe(kind);
});

test("Past runs: Show earlier with nothing to give focus to gives it to the heading", async () => {
  let refuse = true;
  const busy = held();
  signedIn({
    "GET /api/v1/jobs/runs": async (_, url) => {
      if (!url.searchParams.get("after")) return { status: 200, body: { items: [], next: "2" } };
      await busy.pressed();
      if (refuse) return { status: 400, body: { code: "bad_request", message: "That page is gone." } };
      return { status: 200, body: { items: [] } };
    },
  });
  start("/activity/tasks?show=failed");
  const more = await screen.findByRole<HTMLButtonElement>("button", { name: "Show earlier" });
  refuse = false;
  await busy.press(more);
  expect(await screen.findByText("Nothing failed.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Past runs" })));
});

test("Past runs: Show earlier leaves the page where it was scrolled to while it read", async () => {
  // The rows, scrolled out of sight.
  let away = false;
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
    () => new DOMRect(0, away ? 5000 : 100, 9, 9),
  );
  const scrolled = vi.fn();
  Element.prototype.scrollIntoView = scrolled;
  const pages: Record<string, { items: Run[]; next?: string }> = {
    "": { items: [failed("A", 1)], next: "2" },
    "2": { items: [failed("B", 2)], next: "3" },
    "3": { items: [failed("C", 3)] },
  };
  const busy = held();
  signedIn({
    "GET /api/v1/jobs/runs": async (_, url) => {
      const after = url.searchParams.get("after") ?? "";
      if (after) await busy.pressed();
      return { status: 200, body: pages[after] };
    },
  });
  try {
    start("/activity/tasks?show=failed");
    const more = () => screen.findByRole<HTMLButtonElement>("button", { name: "Show earlier" });
    const row = async (id: string) => (await screen.findByText(`${id} isn't a video.`)).closest("li");
    await busy.press(await more());
    const b = await row("B");
    await waitFor(() => expect(document.activeElement).toBe(b));
    expect(scrolled).toHaveBeenCalledTimes(1);
    await busy.press(await more(), () => (away = true));
    const c = await row("C");
    await waitFor(() => expect(document.activeElement).toBe(c));
    expect(scrolled).toHaveBeenCalledTimes(1);
  } finally {
    Reflect.deleteProperty(Element.prototype, "scrollIntoView");
    vi.restoreAllMocks();
  }
});

test("Past runs: with a remote, Show earlier gives focus to the new row's own button", async () => {
  document.documentElement.setAttribute("data-pad-focus", "");
  const waiting = {
    id: "j1",
    kind: "playback.probe",
    class: "new",
    queued: ago(HOUR),
    attempts: 1,
    error: "It broke.",
  };
  signedIn({
    "GET /api/v1/jobs/runs": (_, url) => ({
      status: 200,
      body: url.searchParams.get("after")
        ? {
            items: [
              run("playback.probe", { id: "B", job: "j1", outcome: "failed", error: "B.", ended: ago(2 * HOUR) }),
            ],
          }
        : { items: [failed("A", 1)], next: "2" },
    }),
    "GET /api/v1/jobs": () => ({ status: 200, body: { ...queue, retrying: [waiting], retrying_total: 1 } }),
  });
  try {
    start("/activity/tasks?show=failed");
    const more = await screen.findByRole("button", { name: "Show earlier" });
    more.focus();
    await userEvent.keyboard("{Enter}");
    const again = await screen.findByRole("button", { name: "Try again: Reading files" });
    await waitFor(() => expect(document.activeElement).toBe(again));
  } finally {
    document.documentElement.removeAttribute("data-pad-focus");
  }
});

test("Past runs: Try again on a file keeps its place when the list says it's being tried before the answer does", async () => {
  const busy = held();
  let asked = false;
  let reading = Promise.resolve();
  signedIn({
    "GET /api/v1/libraries/background/previews/failed": async () => {
      await reading;
      return {
        status: 200,
        // One being tried has the list read again every couple of seconds.
        body: {
          total: 2,
          items: [
            failure("other", { retry: { state: "waiting", same_way: false } }),
            failure("fresh", asked ? { retry: { state: "making", same_way: false } } : {}),
          ],
        },
      };
    },
    "POST /api/v1/libraries/background/previews/failed/fresh/retry": async () => {
      asked = true;
      await answered;
      return { status: 202, body: {} };
    },
  });
  let answer = () => {};
  const answered = new Promise<void>((resolve) => (answer = resolve));
  const { client } = start("/activity/tasks?kind=previews");
  const button = await screen.findByRole<HTMLButtonElement>("button", { name: "Try again: /media/Movies/fresh.mkv" });
  const row = button.closest("li") as HTMLElement;
  await busy.press(button);
  const words = await within(row).findByText("Trying again", {}, { timeout: 4000 });
  expect(document.activeElement).toBe(words.closest(".tk-out"));
  // The answer, older news, doesn't put it back in line till the list is read again.
  let read = () => {};
  reading = new Promise((resolve) => (read = resolve));
  answer();
  await waitFor(() => expect(client.isMutating()).toBe(0));
  await act(() => new Promise((heard) => setTimeout(heard, 0)));
  expect(within(row).queryByText("Trying again: next in line")).toBeNull();
  read();
  await settled(client);
  expect(document.activeElement).toBe(words.closest(".tk-out"));
});

test("Past runs: Try again on a run keeps its place in the row, whether it's accepted or not", async () => {
  let refuse = true;
  const busy = held();
  const waiting = {
    id: "j1",
    kind: "playback.probe",
    class: "new",
    queued: ago(HOUR),
    attempts: 1,
    error: "It broke.",
  };
  signedIn({
    "GET /api/v1/jobs/runs": () => ({
      status: 200,
      body: { items: [run("playback.probe", { id: "r", job: "j1", outcome: "failed", error: "It broke." })] },
    }),
    "GET /api/v1/jobs": () => ({ status: 200, body: { ...queue, retrying: [waiting], retrying_total: 1 } }),
    "POST /api/v1/jobs/j1/run-now": async () => {
      await busy.pressed();
      return refuse ? { status: 503, body: { code: "unavailable", message: "Try again soon." } } : { status: 204 };
    },
  });
  start("/activity/tasks");
  const name = "Try again: Reading files";
  const press = async () => busy.press(await screen.findByRole<HTMLButtonElement>("button", { name }));
  await press();
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name })));
  refuse = false;
  await press();
  await waitFor(() => expect(screen.queryByRole("button", { name })).toBeNull());
  // Heard once: as focus comes to it, not from the live region too.
  expect(document.activeElement?.textContent).toBe("Trying again…");
  await new Promise(requestAnimationFrame);
  expect(screen.queryByText("It runs next.")).toBeNull();
});

test("Past runs: Try again on a run keeps its place when its job starts before the answer comes", async () => {
  const waiting = {
    id: "j1",
    kind: "playback.probe",
    class: "new",
    queued: ago(HOUR),
    attempts: 1,
    error: "It broke.",
  };
  const busy = held();
  let started = false;
  let answer = () => {};
  const answered = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/jobs/runs": () => ({
      status: 200,
      body: { items: [run("playback.probe", { id: "r", job: "j1", outcome: "failed", error: "It broke." })] },
    }),
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: started ? queue : { ...queue, retrying: [waiting], retrying_total: 1 },
    }),
    "POST /api/v1/jobs/j1/run-now": async () => {
      started = true;
      await answered;
      return { status: 204 };
    },
  });
  const { client } = start("/activity/tasks");
  const button = await screen.findByRole<HTMLButtonElement>("button", { name: "Try again: Reading files" });
  await busy.press(button);
  await waitFor(() => expect(started).toBe(true));
  await act(async () => {
    await client.refetchQueries({ queryKey: ["activity", "jobs"] });
    // The page hears of it from a timer of no length.
    await new Promise((heard) => setTimeout(heard, 0));
  });
  expect(document.activeElement).toBe(button);
  answer();
  await waitFor(() => expect(document.activeElement?.className).toBe("tk-tried"));
});

test("Past runs: with Failed chosen, a file made when tried again hands its place to the next row", async () => {
  let made = false;
  signedIn({
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: {
        total: 3,
        items: [
          failure("above", { failed: ago(HOUR) }),
          failure("fresh", {
            failed: ago(2 * HOUR),
            retry: made ? { state: "made", ended: ago(0), same_way: false } : { state: "making", same_way: false },
          }),
          failure("below", { failed: ago(3 * HOUR) }),
        ],
      },
    }),
  });
  const { client } = start("/activity/tasks?kind=previews&show=failed");
  const words = (await screen.findByText("Trying again")).closest<HTMLElement>(".tk-out")!;
  act(() => words.focus());
  made = true;
  await waitFor(() => expect(words.isConnected).toBe(false), { timeout: 4000 });
  await settled(client);
  expect(document.activeElement?.closest<HTMLElement>("[data-row]")?.dataset.row).toBe("file-below");
});

test("Past runs: Try again on a run refused as it's no longer waiting leaves its place on the row", async () => {
  const waiting = {
    id: "j1",
    kind: "playback.probe",
    class: "new",
    queued: ago(HOUR),
    attempts: 1,
    error: "It broke.",
  };
  let gone = false;
  let answer = () => {};
  const answered = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/jobs/runs": () => ({
      status: 200,
      body: { items: [run("playback.probe", { id: "r", job: "j1", outcome: "failed", error: "It broke." })] },
    }),
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: gone ? queue : { ...queue, retrying: [waiting], retrying_total: 1 },
    }),
    "POST /api/v1/jobs/j1/run-now": async () => {
      gone = true;
      await answered;
      return { status: 404, body: { code: "not_found", message: "It isn't waiting." } };
    },
  });
  const { client } = start("/activity/tasks");
  const button = await screen.findByRole<HTMLButtonElement>("button", { name: "Try again: Reading files" });
  await held().press(button);
  await waitFor(() => expect(gone).toBe(true));
  await act(async () => {
    await client.refetchQueries({ queryKey: ["activity", "jobs"] });
    await new Promise((heard) => setTimeout(heard, 0));
  });
  answer();
  await waitFor(() => expect(button.isConnected).toBe(false));
  expect((document.activeElement as HTMLElement).dataset.row).toBe("r");
});

test("Past runs: Try again on a file refused stays on its button, and moved on from, takes nothing back", async () => {
  let refuse = true;
  const busy = held();
  signedIn({
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 1, items: [failure("fresh", refuse ? {} : { retry: { state: "waiting", same_way: false } })] },
    }),
    "POST /api/v1/libraries/background/previews/failed/fresh/retry": async () => {
      await busy.pressed();
      return refuse
        ? { status: 503, body: { code: "unavailable", message: "Try again soon." } }
        : { status: 202, body: {} };
    },
  });
  start("/activity/tasks?kind=previews");
  const name = "Try again: /media/Movies/fresh.mkv";
  const button = () => screen.findByRole<HTMLButtonElement>("button", { name });
  await busy.press(await button());
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name })));
  refuse = false;
  const kind = screen.getByRole("combobox", { name: "Kind" });
  const row = (await button()).closest("li") as HTMLElement;
  await busy.press(await button(), () => kind.focus());
  expect(await within(row).findByText("Trying again: next in line")).toBeTruthy();
  expect(document.activeElement).toBe(kind);
});

test("Try them again with only some accepted keeps its place: See which, or the button when none were", async () => {
  let answer = previews({ state: "done", to_go: 0, done: 7160, failed: 2 });
  const refused = { status: 503, body: { code: "unavailable", message: "The transcoder isn't answering." } };
  let takes = false;
  const busy = held();
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 2, items: [failure("a"), failure("b")] },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": async () => {
      await busy.pressed();
      if (!takes) return refused;
      answer = { ...answer, failed: 1, retrying: [{ file: "a", making: false, title: "Heat" }] };
      return { status: 204 };
    },
    "POST /api/v1/libraries/background/previews/failed/b/retry": () => refused,
  });
  start("/activity/tasks");
  const again = async () =>
    within(await card("Seek previews")).findByRole<HTMLButtonElement>("button", {
      name: "Seek previews: try the failures again",
    });
  const press = async () => busy.press(await again());
  await press();
  await screen.findByText("The transcoder isn't answering.");
  await waitFor(async () => expect(document.activeElement).toBe(await again()));

  takes = true;
  await press();
  await screen.findByText(/^Trying it again|^Trying 1 video again|^Trying the video again/);
  const which = within(await card("Seek previews")).getByRole("button", { name: "Seek previews: see which failed" });
  await waitFor(() => expect(document.activeElement).toBe(which));
});

test("Try them again goes to See which though its button went before every answer came", async () => {
  let answer = previews({ state: "done", to_go: 0, done: 7160, failed: 2 });
  let last = () => {};
  const held = new Promise<void>((resolve) => (last = resolve));
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 2, items: [failure("a"), failure("b")] },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": () => {
      answer = { ...answer, failed: 1, retrying: [{ file: "a", making: false, title: "Heat" }] };
      return { status: 204 };
    },
    "POST /api/v1/libraries/background/previews/failed/b/retry": async () => {
      await held;
      return { status: 204 };
    },
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  const again = await within(seek).findByRole("button", { name: "Seek previews: try the failures again" });
  again.focus();
  await userEvent.keyboard("{Enter}");
  // The page is read again meanwhile, as it is every few seconds.
  await waitFor(() => expect(again.isConnected).toBe(false), { timeout: 8_000 });
  last();
  const which = within(await card("Seek previews")).getByRole("button", { name: "Seek previews: see which failed" });
  await waitFor(() => expect(document.activeElement).toBe(which));
}, 15_000);

test("Try them again leaves focus where it was moved to meanwhile", async () => {
  let answer = previews({ state: "done", to_go: 0, done: 7161, failed: 1 });
  const busy = held();
  signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: { total: 1, items: [failure("a")] },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": async () => {
      await busy.pressed();
      answer = { ...answer, failed: 0, retrying: [{ file: "a", making: false, title: "Heat" }] };
      return { status: 204 };
    },
  });
  start("/activity/tasks");
  const again = await within(await card("Seek previews")).findByRole<HTMLButtonElement>("button", {
    name: "Seek previews: try the failures again",
  });
  const kind = screen.getByRole("combobox", { name: "Kind" });
  await busy.press(again, () => kind.focus());
  await waitFor(() => expect(again.isConnected).toBe(false));
  expect(document.activeElement).toBe(kind);
});

test("Past runs: Try them again keeps its place in the row, whether it goes or stays", async () => {
  let refuse = true;
  let retried = false;
  const busy = held();
  const read = run("playback.probe", { id: "r", done: 40, failed: 2 });
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [read] } }),
    "GET /api/v1/jobs/runs/r/items": itemsOf(read, () => [
      item("Heat", { error: "ffprobe", retried }),
      item("Ronin", { error: "ffprobe", still_failed: !retried }),
    ]),
    "POST /api/v1/jobs/runs/r/retry": async () => {
      await busy.pressed();
      if (refuse) return { status: 503, body: { code: "unavailable", message: "Try again soon." } };
      // One was done since the list was read: only the other is tried, and neither is offered again.
      retried = true;
      return { status: 202, body: { retried: 1, not_tried: [{ reason: "settled", files: 1 }] } };
    },
  });
  start("/activity/tasks");
  const which = await screen.findByRole("button", { name: "Which" });
  await userEvent.click(which);
  const name = "Try the files that failed again: Reading files";
  const press = async () => busy.press(await screen.findByRole<HTMLButtonElement>("button", { name }));
  await press();
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name })));
  refuse = false;
  await press();
  await waitFor(() => expect(screen.queryByRole("button", { name })).toBeNull());
  expect(document.activeElement).toBe(which);
  expect(await screen.findByText("Heat: tried again")).toBeTruthy();
  expect(screen.getByText(/^Ronin: the file couldn't be read/)).toBeTruthy();
  // Nor once the list is opened again.
  await userEvent.click(which);
  await userEvent.click(which);
  expect(await screen.findByText(/^Ronin: the file couldn't be read/)).toBeTruthy();
  expect(screen.queryByRole("button", { name })).toBeNull();
});

test("Past runs: a file put right or gone since isn't offered to be tried again", async () => {
  const read = run("playback.probe", { id: "gone", done: 40, failed: 2 });
  const since = { error: "ffprobe", still_failed: false };
  const items = [item("f", { ...since, title: null, path: null }), item("Heat (1995)", since)];
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [read] } }),
    "GET /api/v1/jobs/runs/gone/items": itemsOf(read, () => items),
  });
  start("/activity/tasks");
  await userEvent.click(await screen.findByRole("button", { name: "Which" }));
  expect(await screen.findByText(/^Heat \(1995\): the file couldn't be read/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Try the files that failed again/ })).toBeNull();
});

test("a row that moves group stays busy, keeps focus, and says what went wrong in its new place", async () => {
  let answer = previews();
  let refuse = () => {};
  const refused = new Promise<{ status: number; body: unknown }>((resolve) => {
    refuse = () => resolve({ status: 503, body: { code: "unavailable", message: "The transcoder isn't answering." } });
  });
  const sent = signedIn({
    "GET /api/v1/libraries/background": () => ({ status: 200, body: { quiet_hours: hours, kinds: [answer] } }),
    "POST /api/v1/jobs/kinds/playback.previews/pause": () => refused,
  });
  start("/activity/tasks");
  const before = await card("Seek previews");
  expect(groupOf(before)).toBe("Scheduled");
  await userEvent.click(within(before).getByRole("button", { name: "Pause Seek previews" }));
  expect(await within(before).findByRole("button", { name: "Seek previews: asking…" })).toBeTruthy();
  // Quiet hours start while the server is still being asked.
  answer = previews({ state: "making", waiting: null });
  await waitFor(async () => expect(groupOf(await card("Seek previews"))).toBe("Working"), { timeout: 8_000 });
  const after = await card("Seek previews");
  const busy = within(after).getByRole("button", { name: "Seek previews: asking…" });
  expect(busy.getAttribute("aria-disabled")).toBe("true");
  expect(document.activeElement).toBe(busy);
  refuse();
  expect(await within(after).findByText("The transcoder isn't answering.")).toBeTruthy();
  expect(within(after).getByRole("button", { name: "Pause Seek previews" })).toBeTruthy();
  expect(sent.filter((s) => s.route.endsWith("/pause"))).toHaveLength(1);
}, 15_000);

test("Update now asks once for every guide, and Back up now isn't offered while a backup waits", async () => {
  const sent = signedIn({
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([
        summary("live.guide", { next: soon(3 * HOUR), last_run: run("live.guide", { done: 2 }) }),
        summary("backups.daily", { state: "waiting" }),
      ]),
    }),
    "POST /api/v1/live/guides/refresh": () => ({ status: 202, body: {} }),
  });
  start("/activity/tasks");
  const guide = await card("Live TV guide");
  await userEvent.click(within(guide).getByRole("button", { name: "Live TV guide: update now" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route.startsWith("POST /api/v1/live")).map((s) => s.route)).toEqual([
      "POST /api/v1/live/guides/refresh",
    ]),
  );
  const backups = await card("Backups");
  expect(within(backups).queryByRole("button", { name: "Backups: back up now" })).toBeNull();
});

test("seek previews in quiet hours say how many tonight has made", async () => {
  // The night began at noon, 13 hours ago: its quiet hours, from midnight, are on.
  const noon = new Date(Date.now() - 13 * HOUR);
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: {
        quiet_hours: { ...hours, from: 0, to: 23, now: true },
        kinds: [
          previews({
            state: "making",
            waiting: null,
            making: [{ title: "Heat", why: "quiet_hours", file: "f", since: ago(60_000) }],
          }),
        ],
      },
    }),
    "GET /api/v1/jobs/stats": () => ({
      status: 200,
      body: {
        days: 30,
        time_zone: "America/New_York",
        items: [
          {
            kind: "playback.previews",
            runs: 1,
            failed_runs: 0,
            done: 38,
            failed: 0,
            skipped: 0,
            busy_ms: 0,
            checks: 0,
            per_item_ms: null,
            days: [],
            nights: [{ start: noon.toISOString(), runs: 1, done: 38, failed: 0, skipped: 0, busy_ms: 0, checks: 0 }],
          },
        ],
      },
    }),
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  expect(await within(seek).findByText(/38 made tonight\.$/)).toBeTruthy();
});

test("seek previews' quiet hours are the server's, when its zone isn't the browser's", async () => {
  // 4:30 AM in Tokyo, the server's zone, in its quiet hours from 3 to 7; the browser's is elsewhere.
  const browser = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const zone = browser === "Asia/Tokyo" ? "America/New_York" : "Asia/Tokyo";
  const offset = zone === "Asia/Tokyo" ? 9 : -5;
  const onServer = (iso: string) => new Date(new Date(`${iso}Z`).getTime() - offset * HOUR);
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(onServer("2026-11-28T04:30:00"));
  const night = (start: string, done: number) => ({
    start: onServer(start).toISOString(),
    runs: 1,
    done,
    failed: 0,
    skipped: 0,
    busy_ms: 0,
    checks: 0,
  });
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: {
        quiet_hours: { ...hours, zone, now: true },
        kinds: [
          previews({
            state: "making",
            waiting: null,
            making: [{ title: "Heat", why: "quiet_hours", file: "f", since: ago(60_000) }],
          }),
        ],
      },
    }),
    "GET /api/v1/jobs/stats": () => ({
      status: 200,
      body: {
        days: 30,
        time_zone: zone,
        items: [
          {
            kind: "playback.previews",
            runs: 2,
            failed_runs: 0,
            done: 170,
            failed: 0,
            skipped: 0,
            busy_ms: 0,
            checks: 0,
            per_item_ms: null,
            days: [],
            nights: [night("2026-11-26T12:00:00", 132), night("2026-11-27T12:00:00", 38)],
          },
        ],
      },
    }),
  });
  start("/activity/tasks");
  const seek = await card("Seek previews");
  expect(await within(seek).findByText(/^In quiet hours, until 7:00\sAM\. 38 made tonight\.$/)).toBeTruthy();
  expect(within(seek).getByText(/^Last night, 3–7\sAM: made 132$/)).toBeTruthy();
});

test("Coming up is in the order things happen, quiet hours' end among them", async () => {
  // 4:30 AM on the server's clock, in quiet hours to 7; the guide updates at 6, the backup tomorrow at 3.
  const browser = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const zone = browser === "Asia/Tokyo" ? "America/New_York" : "Asia/Tokyo";
  const offset = zone === "Asia/Tokyo" ? 9 : -5;
  const onServer = (iso: string) => new Date(new Date(`${iso}Z`).getTime() - offset * HOUR);
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(onServer("2026-11-28T04:30:00"));
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: {
        quiet_hours: { ...hours, zone, now: true },
        kinds: [previews({ state: "making", waiting: null })],
      },
    }),
    "GET /api/v1/jobs/stats": () => ({ status: 200, body: { days: 30, time_zone: zone, items: [] } }),
    "GET /api/v1/jobs/kinds": () => ({
      status: 200,
      body: kinds([
        summary("backups.daily", { next: onServer("2026-11-29T03:00:00").toISOString() }),
        summary("live.guide", { next: onServer("2026-11-28T06:00:00").toISOString() }),
        summary("metadata.pictures_clear_up", { next: onServer("2026-11-28T09:12:00").toISOString() }),
      ]),
    }),
  });
  start("/activity/tasks");
  const coming = await screen.findByRole("region", { name: "Coming up" });
  await waitFor(() => expect(within(coming).getAllByRole("listitem")).toHaveLength(4));
  expect(
    within(coming)
      .getAllByRole("listitem")
      .map((li) => li.querySelector("span")?.textContent),
  ).toEqual([
    "The Live TV guide updates",
    expect.stringMatching(/^Quiet hours end\./),
    "Clearing unused pictures",
    "The nightly backup",
  ]);
  expect(within(coming).getByText("9:12 AM")).toBeTruthy();
});

test("Try them again, stopped partway by another tab's switch of profile, says the rest weren't", async () => {
  signedIn({
    "GET /api/v1/libraries/background": () => ({
      status: 200,
      body: { quiet_hours: hours, kinds: [previews({ state: "done", to_go: 0, done: 7161, failed: 1 })] },
    }),
    "GET /api/v1/libraries/background/previews/failed": () => ({
      status: 200,
      body: {
        total: 1,
        items: [
          {
            file: "a",
            failed: ago(HOUR),
            library: { id: "l", name: "Movies" },
            path: "/media/Movies/a.mkv",
            reason: "unreadable",
            root: "/media/Movies",
            said: "",
          },
        ],
      },
    }),
    "POST /api/v1/libraries/background/previews/failed/a/retry": () => ({ status: 204 }),
  });
  const { done, switchAfter } = twoTabs();
  const { client } = start("/activity/tasks");
  const seek = await card("Seek previews");
  switchAfter("GET /api/v1/libraries/background/previews/failed", client);
  await userEvent.click(within(seek).getByRole("button", { name: "Seek previews: try the failures again" }));
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual([]);
});

test("Past runs: a run whose job is gone as it's tried again says so in its row, though Try again goes", async () => {
  const waiting = {
    id: "j1",
    kind: "playback.probe",
    class: "new",
    queued: ago(HOUR),
    attempts: 1,
    error: "It broke.",
  };
  const failedRun = run("playback.probe", { id: "r", job: "j1", outcome: "failed", error: "It broke." });
  let gone = false;
  signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [failedRun] } }),
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: { ...queue, retrying: gone ? [] : [waiting], retrying_total: gone ? 0 : 1 },
    }),
    "POST /api/v1/jobs/j1/run-now": () => {
      gone = true;
      return { status: 404, body: { code: "not_found", message: "That job is over." } };
    },
  });
  const { client } = start("/activity/tasks");
  const again = await screen.findByRole("button", { name: "Try again: Reading files" });
  const row = within(again.closest("li")!);
  await userEvent.click(again);
  await row.findByText("That job is over.");
  await act(() => client.invalidateQueries({ queryKey: ["activity"] }));
  await waitFor(() => expect(row.queryByRole("button", { name: "Try again: Reading files" })).toBeNull());
  expect(row.getByText("That job is over.")).toBeTruthy();
});

test("Past runs: with no connection, Try again on a run says so in its row, and isn't sent later", async () => {
  const waiting = {
    id: "j1",
    kind: "playback.probe",
    class: "new",
    queued: ago(HOUR),
    attempts: 1,
    error: "It broke.",
  };
  const failedRun = run("playback.probe", { id: "r", job: "j1", outcome: "failed", error: "It broke." });
  let gone = false;
  const sent = signedIn({
    "GET /api/v1/jobs/runs": () => ({ status: 200, body: { items: [failedRun] } }),
    "GET /api/v1/jobs": () => ({
      status: 200,
      body: { ...queue, retrying: gone ? [] : [waiting], retrying_total: gone ? 0 : 1 },
    }),
  });
  const { client } = start("/activity/tasks");
  const again = await screen.findByRole("button", { name: "Try again: Reading files" });
  const row = within(again.closest("li")!);
  const { back } = noConnection(client);
  await userEvent.click(again);
  expect(await row.findByText(UNREACHABLE)).toBeTruthy();
  expect(row.getByRole("button", { name: "Try again: Reading files" })).toBeTruthy();
  await back();
  expect(sent.some((s) => s.route.startsWith("POST"))).toBe(false);
  // Run in its turn meanwhile, the row no longer says so.
  gone = true;
  await act(() => client.invalidateQueries({ queryKey: ["activity"] }));
  await waitFor(() => expect(row.queryByText(UNREACHABLE)).toBeNull());
});
