// Home's status strip: one slim line above the rows for a move from Plex
// and the first scans, never two.
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "./ahead";
import { at, events, me, serve, start, type Handler } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

vi.mock("hls.js", () => ({ default: class {} }));

const libraries = [
  { id: "l1", name: "Movies", kind: "movies" },
  { id: "l2", name: "TV Shows", kind: "shows" },
];
const member = { account: { id: "b", name: "Alex" }, profile: { id: "q", name: "Alex", role: "member" } };
const scan = (found: number, grouped: number, more: Record<string, unknown> = {}) => ({
  scanning: true,
  first: true,
  listed: true,
  found,
  to_read: found,
  read: grouped,
  grouped,
  files: grouped,
  identified: grouped,
  fetched: grouped,
  ...more,
});
const shows = scan(6638, 595, { seconds_left: 540 });
const movies = scan(1342, 1000, { seconds_left: 120 });
const finding = { history_coming: false, step: "finding", steps: 13, steps_done: 4 };
const heat = { id: "w1", kind: "movie", title: "Heat", year: 1995, copies: 1, available: true, origin: "provider" };

function signedIn(routes: Record<string, Handler> = {}, moving_in: unknown = null, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [{ kind: "recently_added", title: "Recently Added in Movies", library: "l1", items: [heat] }],
        moving_in,
      },
    }),
    ...routes,
  });
}

/** The strips Home shows. */
const strips = () => document.querySelectorAll(".home-strip");

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test("a move from Plex leads the strip, with the first scan it waits on as its progress", async () => {
  const stream = events();
  signedIn({ "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: shows }) }, finding);
  start("/");
  const strip = await screen.findByRole("region", { name: "Moving in from Plex" });
  expect(strip.textContent).toContain("finding titles here (step 5 of 13)");
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  const bar = await within(strip).findByRole("progressbar", { name: "TV Shows' first scan, files ready" });
  expect((bar as HTMLProgressElement).value).toBeCloseTo(595 / 6638);
  expect(within(strip).getByText("595 / 6,638")).toBeTruthy();
  expect(within(strip).getByText("~9 min")).toBeTruthy();
  expect(
    within(strip).getByText("595 of 6,638 files ready. About 9 minutes left. What's found so far can be played."),
  ).toBeTruthy();
  // One strip, one action: the scan's own isn't shown beside it.
  expect(strips()).toHaveLength(1);
  expect(screen.queryByRole("region", { name: /Scanning|First scan/ })).toBeNull();
  expect(within(strip).getAllByRole("link")).toHaveLength(1);
  await userEvent.click(within(strip).getByRole("link", { name: "See how it's going" }));
  expect(at.current).toBe("/settings/moving-in");
});

test("several first scans: the one with the most left, and the other library", async () => {
  const stream = events();
  signedIn({
    "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: movies }),
    "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: shows }),
  });
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  const strip = await screen.findByRole("region", { name: "Scanning TV Shows" });
  await within(strip).findByText("595 / 6,638");
  expect(strips()).toHaveLength(1);
  const details = within(strip).getByRole("link", { name: "See the scan" });
  expect(within(strip).getByText("Also scanning Movies")).toBeTruthy();
  expect(details.getAttribute("href")).toBe("/settings/libraries");
});

test("a member sees the other library, without a scan link", async () => {
  const stream = events();
  signedIn(
    {
      "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: movies }),
      "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: shows }),
    },
    null,
    member,
  );
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  const strip = await screen.findByRole("region", { name: "Scanning TV Shows" });
  expect(await within(strip).findByText("Also scanning Movies")).toBeTruthy();
  expect(within(strip).queryByRole("link")).toBeNull();
});

test("a move needing the sign-in says why, with the one thing to do", async () => {
  const stream = events();
  signedIn(
    { "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: shows }) },
    {
      ...finding,
      waiting: "sign_in",
    },
  );
  const { client } = start("/");
  const strip = await screen.findByRole("region", { name: "Moving in from Plex" });
  expect(within(strip).getByText("Your Plex sign-in ended. Sign in again to carry on.")).toBeTruthy();
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  // The scan's status has come, so its progress would show by now.
  await waitFor(() => expect(client.getQueryData(["scan", "l2"])).toEqual(shows));
  const signIn = within(strip).getByRole("link", { name: "Sign in with Plex" });
  expect(signIn.getAttribute("href")).toBe("/settings/moving-in");
  expect(within(strip).getAllByRole("link")).toHaveLength(1);
  // Waiting, the scan's progress gives way to the reason.
  expect(within(strip).queryByRole("progressbar")).toBeNull();
  expect(strips()).toHaveLength(1);
});

test("a move given an account that doesn't own its server asks for the one that does", async () => {
  signedIn({}, { ...finding, waiting: "sign_in", wrong_account: true });
  start("/");
  const strip = await screen.findByRole("region", { name: "Moving in from Plex" });
  expect(
    within(strip).getByText("This Plex account doesn't own the server. Sign in with the one that does to carry on."),
  ).toBeTruthy();
  expect(within(strip).queryByText(/sign-in ended/)).toBeNull();
  expect(within(strip).getByRole("link", { name: "Sign in with Plex" })).toBeTruthy();
});

test("a move waiting for Plex says so", async () => {
  signedIn({}, { ...finding, waiting: "plex" });
  start("/");
  const strip = await screen.findByRole("region", { name: "Moving in from Plex" });
  expect(within(strip).getByText("Waiting for Plex to answer. Bosh asks again every minute.")).toBeTruthy();
  expect(within(strip).getByRole("link", { name: "See how it's going" })).toBeTruthy();
});

test("a profile whose Plex history is coming sees one quiet line, with the first scan, and nothing of the workings", async () => {
  const stream = events();
  signedIn({ "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: shows }) }, { history_coming: true }, member);
  start("/");
  const strip = await screen.findByRole("region", { name: "From Plex" });
  expect(within(strip).getByText("What you watched on Plex is on its way.")).toBeTruthy();
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  expect(await within(strip).findByRole("progressbar", { name: "TV Shows' first scan, files ready" })).toBeTruthy();
  expect(strips()).toHaveLength(1);
  expect(within(strip).queryByRole("link")).toBeNull();
});

test("scans that have finished say so in one strip, dismissed together", async () => {
  const stream = events();
  let status: Record<string, Record<string, unknown>> = { l1: movies, l2: shows };
  signedIn({
    "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: status.l1 }),
    "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: status.l2 }),
  });
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  await screen.findByRole("region", { name: "Scanning TV Shows" });
  status.l1 = { ...movies, scanning: false, first: false, files: 1342 };
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await screen.findByText("1,342 files in Movies are ready.");
  expect(screen.getByRole("link", { name: "See the scan" })).toBeTruthy();
  cleanup();
  start("/");
  await screen.findByText("1,342 files in Movies are ready.");
  await screen.findByRole("region", { name: "Scanning TV Shows" });
  status.l2 = { ...shows, scanning: false, first: false, files: 6638 };
  stream.send("scan_finished", { library: "l2", location: "o2", scan: 2 });
  const done = await screen.findByRole("region", { name: "First scan finished" });
  expect(within(done).getByText("1,342 files in Movies are ready.")).toBeTruthy();
  expect(within(done).getByText("6,638 files in TV Shows are ready.")).toBeTruthy();
  expect(strips()).toHaveLength(1);
  await userEvent.click(within(done).getByRole("button", { name: "Dismiss" }));
  expect(screen.queryByRole("region", { name: /Scanning|First scan/ })).toBeNull();
  // The focus goes to the page's heading, not the top of the document.
  expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1, name: "Home" }));
  cleanup();
  start("/");
  await screen.findByRole("link", { name: "Heat 1995" });
  expect(strips()).toHaveLength(0);
});

test("a first scan that finishes while a move holds the strip isn't said once the move ends", async () => {
  const stream = events();
  let status: Record<string, unknown> = shows;
  let moving: unknown = finding;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [{ kind: "recently_added", title: "Recently Added in Movies", library: "l1", items: [heat] }],
        moving_in: moving,
      },
    }),
    "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: status }),
  });
  start("/");
  const strip = await screen.findByRole("region", { name: "Moving in from Plex" });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  await within(strip).findByRole("progressbar");
  status = { ...shows, scanning: false, first: false, files: 6638 };
  stream.send("scan_finished", { library: "l2", location: "o2", scan: 2 });
  await waitFor(() => expect(within(strip).queryByRole("progressbar")).toBeNull());
  moving = null;
  stream.send("moving_in_changed", {});
  await waitFor(() => expect(screen.queryByRole("region", { name: "Moving in from Plex" })).toBeNull());
  expect(strips()).toHaveLength(0);
});

test("a first scan that ended stays finished while later scans run", async () => {
  const stream = events();
  let status: Record<string, unknown> = shows;
  signedIn({ "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: status }) });
  start("/");
  await screen.findByRole("link", { name: "Heat 1995" });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 1 });
  await screen.findByRole("region", { name: "Scanning TV Shows" });
  status = { ...shows, scanning: false, first: false, queued: false, files: 6638 };
  stream.send("scan_finished", { library: "l2", location: "o2", scan: 1 });
  await screen.findByRole("region", { name: "First scan finished" });
  // A later scan, due and then finding its files.
  for (const later of [
    { ...status, queued: true, files: 6639 },
    { ...status, queued: true, scanning: true, listed: false, files: 6640 },
  ]) {
    status = later;
    stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
    await screen.findByText(`${later.files.toLocaleString("en")} files in TV Shows are ready.`);
    expect(screen.getByRole("region", { name: "First scan finished" })).toBeTruthy();
  }
});

test("a first scan that yields goes on, never said to be less ready than before", async () => {
  const stream = events();
  let status: Record<string, unknown> = scan(100, 60);
  signedIn({ "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: status }) });
  start("/");
  await screen.findByRole("link", { name: "Heat 1995" });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 1 });
  await screen.findByText(/TV Shows scan: 50 % ready/);
  // The queue couldn't be read either: not known to be over.
  for (const queued of [true, null]) {
    status = { ...scan(0, 0), scanning: false, first: false, queued, files: queued ? 61 : 62 };
    stream.send("scan_finished", { library: "l2", location: "o2", scan: 1 });
    await screen.findByText(`${queued ? 61 : 62} so far`);
    expect(screen.getByText(/TV Shows scan: 50 % ready/)).toBeTruthy();
  }
});

test("a library being added on an empty Home keeps its form as a first scan starts", async () => {
  const stream = events();
  let rows: unknown[] = [];
  signedIn({
    "GET /api/v1/home": () => ({ status: 200, body: { rows } }),
    "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: movies }),
  });
  start("/");
  await userEvent.click(await screen.findByRole("button", { name: "Add a library" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Name" }), "Anime");
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await screen.findByRole("region", { name: "Getting ready" });
  expect((screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("Anime");
  // And as its first titles come.
  rows = [{ kind: "recently_added", title: "Recently Added", library: "l1", items: [heat] }];
  stream.send("works_changed", { libraries: ["l1"], library: "l1" });
  await screen.findByRole("link", { name: "Heat 1995 · Just found" });
  expect(screen.queryByText("Nothing here yet")).toBeNull();
  expect((screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("Anime");
});

test("a first scan that ends with Home closed during a move isn't said once the move ends", async () => {
  const stream = events();
  let moving: unknown = finding;
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [{ kind: "recently_added", title: "Recently Added", library: "l1", items: [heat] }],
        moving_in: moving,
      },
    }),
    "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: shows }),
  });
  start("/");
  const strip = await screen.findByRole("region", { name: "Moving in from Plex" });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  await within(strip).findByRole("progressbar");
  cleanup();
  moving = null;
  start("/");
  await screen.findByRole("link", { name: "Heat 1995" });
  expect(Object.keys(sessionStorage).filter((key) => key.includes("first-scans"))).toEqual([]);
  expect(strips()).toHaveLength(0);
});

test("focus on See the scan goes to Dismiss as the last scan ends", async () => {
  const stream = events();
  let status: Record<string, unknown> = shows;
  signedIn({ "GET /api/v1/libraries/l2/scan": () => ({ status: 200, body: status }) });
  start("/");
  await screen.findByRole("link", { name: "Heat 1995" });
  stream.send("scan_started", { library: "l2", location: "o2", scan: 2 });
  (await screen.findByRole("link", { name: "See the scan" })).focus();
  status = { ...shows, scanning: false, first: false, queued: false, files: 6638 };
  stream.send("scan_finished", { library: "l2", location: "o2", scan: 2 });
  const dismiss = await screen.findByRole("button", { name: "Dismiss" });
  await waitFor(() => expect(document.activeElement).toBe(dismiss));
});
