// Home while a library fills: its first scan in the status strip above the
// rows, and the works it finds arriving, marked as just found.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "./ahead";
import { count, scanLeft, when } from "./format";
import { at, events, me, serve, settled, start, type Handler } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

vi.mock("hls.js", () => ({ default: class {} }));

const movies = { id: "l1", name: "Movies", kind: "movies" };
const member = { account: { id: "b", name: "Alex" }, profile: { id: "q", name: "Alex", role: "member" } };
const scanning = {
  scanning: true,
  first: true,
  listed: true,
  found: 400,
  to_read: 400,
  read: 130,
  grouped: 120,
  files: 120,
  identified: 60,
  fetched: 20,
};
const idle = {
  scanning: false,
  first: false,
  listed: true,
  found: 0,
  to_read: 0,
  read: 0,
  grouped: 0,
  files: 400,
  identified: 400,
  fetched: 400,
};

function work(id: string, title: string, year: number, more: Record<string, unknown> = {}) {
  return {
    id,
    kind: "movie",
    title,
    year,
    copies: 1,
    available: true,
    origin: "provider",
    ids: [],
    watched: false,
    ...more,
  };
}
const row = (items: unknown[]) => ({
  rows: [{ kind: "recently_added", title: "Recently Added in Movies", library: "l1", items }],
});

function signedIn(routes: Record<string, Handler> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/home": () => ({ status: 200, body: row([work("w1", "Heat", 1995)]) }),
    ...routes,
  });
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

test("a first scan shows above Home's rows: the files ready, the time left once known, and See the scan", async () => {
  const stream = events();
  let status: Record<string, unknown> = { ...scanning, listed: false };
  signedIn({ "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: status }) });
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  const panel = await screen.findByRole("region", { name: "Scanning Movies" });
  // One slim line: the files ready, briefly; said whole to screen readers.
  expect(within(panel).getByText("120 so far")).toBeTruthy();
  expect(
    within(panel).getByText("120 files ready so far. Working out the time left… What's found so far can be played."),
  ).toBeTruthy();
  // It comes before the rows.
  const shelf = screen.getByRole("heading", { name: "Recently Added in Movies" });
  expect(panel.compareDocumentPosition(shelf) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

  status = { ...scanning, seconds_left: 300 };
  expect(await within(panel).findByText("~5 min")).toBeTruthy();
  expect(within(panel).getByText("120 / 400")).toBeTruthy();
  expect(
    within(panel).getByText("120 of 400 files ready. About 5 minutes left. What's found so far can be played."),
  ).toBeTruthy();
  expect(
    (within(panel).getByRole("progressbar", { name: "Movies' first scan, files ready" }) as HTMLProgressElement).value,
  ).toBe(0.3);

  await userEvent.click(within(panel).getByRole("link", { name: "See the scan" }));
  expect(at.current).toBe("/settings/libraries");
});

test("once it ends, Home says the library is ready until it's dismissed", async () => {
  const stream = events();
  let status: Record<string, unknown> = scanning;
  signedIn({ "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: status }) });
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  expect(await screen.findByRole("region", { name: "Scanning Movies" })).toBeTruthy();
  status = { ...idle, queued: true, files: 120 };
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await screen.findByText("120 so far");
  expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
  status = { ...idle, scanning: true, listed: false, files: 125 };
  stream.send("scan_started", { library: "l1", location: "o1", scan: 2 });
  await screen.findByText("125 so far");
  expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
  status = idle;
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 2 });
  // "First scan finished", naming the library to screen readers, as several may finish.
  const done = await screen.findByRole("region", { name: "First scan finished" });
  // The files, not the works: the scan's status counts only files.
  expect(within(done).getByText("400 files in Movies are ready.")).toBeTruthy();
  await userEvent.click(within(done).getByRole("button", { name: "Dismiss" }));
  expect(screen.queryByRole("region", { name: /Scanning|First scan/ })).toBeNull();
});

test("a member sees the first scan without a scan link", async () => {
  const stream = events();
  signedIn({ "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: scanning }) }, member);
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  const panel = await screen.findByRole("region", { name: "Scanning Movies" });
  expect(within(panel).queryByRole("link")).toBeNull();
});

test("a later scan isn't said on Home", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  const sent = signedIn({
    "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: { ...scanning, first: false } }),
  });
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/libraries/l1/scan")).toBe(true));
  expect(screen.queryByRole("region", { name: /Scanning|First scan/ })).toBeNull();
  // Nor asked for again while it runs.
  const asked = sent.filter((s) => s.route === "GET /api/v1/libraries/l1/scan").length;
  await act(() => vi.advanceTimersByTimeAsync(20_000));
  expect(sent.filter((s) => s.route === "GET /api/v1/libraries/l1/scan").length).toBe(asked);
});

test("a scan still listing is asked for until it says whether it's a first", async () => {
  const stream = events();
  let status: Record<string, unknown> = { ...scanning, first: false, listed: false };
  const sent = signedIn({ "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: status }) });
  const { client } = start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/libraries/l1/scan")).toBe(true));
  await settled(client);
  expect(screen.queryByRole("region", { name: /Scanning|First scan/ })).toBeNull();
  status = { ...scanning, first: true, listed: false };
  expect(await screen.findByRole("region", { name: "Scanning Movies" })).toBeTruthy();
});

test("a first scan explains when watching can start", async () => {
  const stream = events();
  signedIn({
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/libraries/l1/scan": () => ({
      status: 200,
      body: { ...scanning, grouped: 0, found: 0, listed: false },
    }),
  });
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  expect(await screen.findByRole("region", { name: "Getting ready" })).toBeTruthy();
  expect(screen.getByText(/You can start watching/)).toBeTruthy();
  expect(screen.getByText("0 so far")).toBeTruthy();
});

test("works a scan finds arrive marked as just found; those there before aren't", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let items = [work("w1", "Heat", 1995)];
  signedIn({
    "GET /api/v1/home": () => ({ status: 200, body: row(items) }),
    "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: scanning }),
  });
  start("/");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  // Not yet matched, as a work the scan has just let in is.
  items = [work("w2", "Ronin", 1998, { origin: "unidentified" }), work("w1", "Heat", 1995)];
  await vi.advanceTimersByTimeAsync(5000);
  const ronin = await screen.findByRole("link", { name: "Ronin 1998 · Just found" });
  expect(ronin.classList.contains("arriving")).toBe(true);
  // Said under its title too, until its poster comes.
  expect(within(ronin).getByText("1998 · Just found")).toBeTruthy();
  // The ticket mark, until its poster comes.
  expect(ronin.querySelector("path")?.getAttribute("d")).toMatch(/^M3 6h18v3\.75/);
  const heat = screen.getByRole("link", { name: "Heat 1995" });
  expect(heat.classList.contains("arriving")).toBe(false);
});

test("times and counts are said as people say them", () => {
  const now = new Date(2026, 10, 25, 15, 0);
  expect(when(null, now)).toBe("not yet");
  expect(when(new Date(2026, 10, 25, 9, 31).toISOString(), now)).toBe("today at 9:31 AM");
  expect(when(new Date(2026, 10, 24, 18, 2).toISOString(), now)).toBe("yesterday at 6:02 PM");
  expect(when(new Date(2026, 10, 18, 12, 0).toISOString(), now)).toBe("Nov 18");
  expect(when(new Date(2025, 10, 18, 12, 0).toISOString(), now)).toBe("Nov 18, 2025");
  expect(scanLeft(null)).toBe("Working out the time left…");
  expect(scanLeft(20)).toBe("Less than a minute left");
  expect(scanLeft(60)).toBe("About 1 minute left");
  expect(scanLeft(240)).toBe("About 4 minutes left");
  expect(scanLeft(3 * 3600)).toBe("About 3 hours left");
  expect(count(4810)).toBe("4,810");
});
