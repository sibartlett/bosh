// Settings → Libraries for administrators: its tabs, Needs a match, Files
// with problems, a library's scan on its card, and its folders' rows.
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { held } from "../forms/testing";
import { forgetShellShown } from "../shell/Shell";
import { at, events, me, nextFrame, serve, settled, start, type Route } from "../testing";
import { Icon, type IconName } from "../ui";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

/** The path an icon draws, to tell which icon a page shows. */
function drawn(name: IconName): string | null {
  const { container, unmount } = render(<Icon name={name} />);
  const d = container.querySelector("path")?.getAttribute("d") ?? null;
  unmount();
  return d;
}

const movies = { id: "l1", name: "Movies", kind: "movies" };
const folder = {
  id: "f1",
  connection: "c",
  root: "/media/Movies",
  reachable: true,
  files: 1342,
  watched: true,
  walk_every_hours: 24,
  missing: 0,
  holding: false,
  drive_away: 0,
  holding_many: false,
  last_scanned: "2026-11-24T09:31:00Z",
};
const detail = (more: Record<string, unknown> = {}) => ({
  ...movies,
  language: "en",
  country: "US",
  language_follows: true,
  country_follows: true,
  locations: [{ ...folder, ...more }],
});
const idle = {
  scanning: false,
  first: false,
  listed: true,
  found: 0,
  to_read: 0,
  read: 0,
  grouped: 0,
  files: 1342,
  identified: 1342,
  fetched: 1342,
};

const beast = {
  id: "w1",
  kind: "movie",
  library: { id: "l1", name: "Movies" },
  title: "Beast",
  year: 2026,
  path: "/media/Movies/Beast (2026)/Beast.2026.1080p.mkv",
  parsed: { title: "Beast", year: 2026, edition: "Director's Cut" },
  files: 1,
  alike: 2,
  tried: "2026-11-24T09:31:00Z",
  candidates: [
    {
      provider: "tmdb",
      id: "1180221",
      title: "Beast",
      year: 2026,
      score: 72,
      poster: "/api/v1/metadata/posters/tmdb/abc.jpg",
      reasons: [
        { kind: "title_same", good: true },
        { kind: "year_same", good: true },
        { kind: "something_new", good: true },
      ],
    },
    {
      provider: "tmdb",
      id: "760104",
      title: "The Beast",
      year: 2023,
      score: 41,
      reasons: [
        { kind: "title_partly", good: false },
        { kind: "year_off", good: false, years_off: 3 },
      ],
    },
  ],
};
const waiting = (items: unknown[]) => ({ status: 200, body: { items, total: items.length } });
const unreadable = {
  id: "p1",
  library: { id: "l1", name: "Movies" },
  path: "/media/Movies/Heat (1995)/Heat.mkv",
  kind: "unreadable",
  tries: 3,
  retry_at: "2026-11-25T10:00:00Z",
  retrying: false,
};
const rejected = {
  id: "p2",
  library: { id: "l1", name: "Movies" },
  path: "/media/Movies/Ronin (1998)/Ronin.avi",
  kind: "rejected",
  reason: "Invalid data found when processing input",
  tries: 0,
  retrying: false,
};

/** An owner signed in, with Movies, nothing waiting, and `more`. */
function signedIn(more: Record<string, Route> = {}) {
  const routes: Record<string, Route> = {
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail() }),
    "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: idle }),
    "GET /api/v1/libraries/needs-match": () => waiting([]),
    "GET /api/v1/libraries/close-calls": () => waiting([]),
    "GET /api/v1/libraries/problems": () => ({ status: 200, body: { items: [], total: 0 } }),
    ...more,
  };
  // The shared order Settings reads: the same as the list, unless a test says otherwise.
  routes["GET /api/v1/libraries/order"] ??= routes["GET /api/v1/libraries"]!;
  return serve(routes);
}

const sentTo = (sent: { route: string; body: unknown }[], route: string) => sent.filter((s) => s.route === route);

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  forgetShellShown();
});

test("Libraries has three tabs, each with what waits in it", async () => {
  signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting([beast]),
    "GET /api/v1/libraries/problems": () => ({ status: 200, body: { items: [unreadable, rejected], total: 2 } }),
  });
  start("/settings/libraries");
  const tabs = await screen.findByRole("navigation", { name: "Libraries sections" });
  expect(within(tabs).getByRole("link", { name: "Libraries" }).getAttribute("aria-current")).toBe("page");
  expect(await within(tabs).findByRole("link", { name: "Needs a match, 1 waiting" })).toBeTruthy();
  expect(await within(tabs).findByRole("link", { name: "Files with problems, 2 files" })).toBeTruthy();
  await userEvent.click(within(tabs).getByRole("link", { name: /Needs a match/ }));
  expect(at.current).toBe("/settings/libraries/match");
  expect(await screen.findByRole("heading", { level: 1, name: "Needs a match" })).toBeTruthy();
  await userEvent.click(
    within(screen.getByRole("navigation", { name: "Libraries sections" })).getByRole("link", {
      name: /Files with problems/,
    }),
  );
  expect(at.current).toBe("/settings/libraries/problems");
  expect(await screen.findByRole("heading", { level: 1, name: "Files with problems" })).toBeTruthy();
});

test("the works waiting page in: Show more asks for the next, the tab counts them all, and the end has no Show more", async () => {
  const later = { ...beast, id: "w2", title: "Ronin", path: "/media/Movies/Ronin (1998)/Ronin.mkv" };
  const sent = signedIn({
    "GET /api/v1/libraries/needs-match": (_, url) =>
      url.searchParams.get("after") === "n1"
        ? { status: 200, body: { items: [later], total: 2 } }
        : { status: 200, body: { items: [beast], next: "n1", total: 2 } },
  });
  start("/settings/libraries/match");
  const list = await screen.findByRole("list", { name: "Works waiting for a match" });
  expect(within(list).getByRole("listitem", { name: /Beast/ })).toBeTruthy();
  expect(await screen.findByRole("link", { name: "Needs a match, 2 waiting" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await within(list).findByRole("listitem", { name: /Ronin/ })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  expect(sentTo(sent, "GET /api/v1/libraries/needs-match").length).toBeGreaterThanOrEqual(2);
});

test("files with problems page in; a page that fails says so, and Show more asks again", async () => {
  let broken = true;
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/libraries/problems": (_, url) => {
      const after = url.searchParams.get("after") ?? "";
      asked.push(after);
      if (after === "n1" && broken) return { status: 500, body: { code: "internal", message: "The next page broke." } };
      return after === "n1"
        ? { status: 200, body: { items: [rejected], total: 2 } }
        : { status: 200, body: { items: [unreadable], next: "n1", total: 2 } };
    },
  });
  start("/settings/libraries/problems");
  const list = await screen.findByRole("list", { name: "Files with problems" });
  expect(within(list).getByText("/media/Movies/Heat (1995)/Heat.mkv")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByText("The next page broke.")).toBeTruthy();
  expect(asked).toContain("n1");
  // What was read stays.
  expect(within(list).getByText("/media/Movies/Heat (1995)/Heat.mkv")).toBeTruthy();
  broken = false;
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await within(list).findByText("/media/Movies/Ronin (1998)/Ronin.avi")).toBeTruthy();
  expect(screen.queryByText("The next page broke.")).toBeNull();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
});

test("a file read before the first answer of files with problems leaves the list", async () => {
  const stream = events();
  const first = held();
  let asked = 0;
  signedIn({
    "GET /api/v1/libraries/problems": async (body, url) =>
      (asked += 1) === 1 ? first.route(body, url) : { status: 200, body: { items: [], total: 0 } },
  });
  start("/settings/libraries/problems");
  // The shell asks first. A page shown only after its answer would ask again by itself.
  expect(await screen.findByRole("heading", { level: 1, name: "Files with problems" })).toBeTruthy();
  await first.sent();
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await first.answer({ status: 200, body: { items: [unreadable], total: 1 } });
  expect(await screen.findByText("No files with problems")).toBeTruthy();
  expect(asked).toBe(2);
});

const wish = {
  call: "c9",
  id: "w9",
  library: { id: "l1", name: "Movies" },
  title: "Wish",
  year: 2023,
  path: "/media/Movies/Wish (2023)/Wish (2023) Remux-1080p.mkv",
  parsed: { title: "Wish", year: 2023 },
  matched: "2026-11-24T09:31:00Z",
  settled: "votes",
  chosen: {
    provider: "tmdb",
    id: "1022796",
    kind: "movie",
    title: "Wish",
    year: 2023,
    score: 100,
    same_title: true,
    votes: 2400,
    poster: "/api/v1/metadata/posters/tmdb/wish.jpg",
    reasons: [],
  },
  runners_up: [
    {
      provider: "tmdb",
      id: "1136496",
      kind: "movie",
      title: "Wish",
      year: 2023,
      score: 100,
      same_title: true,
      votes: 3,
      reasons: [],
    },
    {
      provider: "tmdb",
      id: "1257708",
      kind: "movie",
      title: "Wish",
      year: 2023,
      score: 100,
      same_title: true,
      votes: 1,
      reasons: [],
    },
  ],
};

test("close calls are listed quietly under the works waiting, and not counted", async () => {
  signedIn({ "GET /api/v1/libraries/close-calls": () => waiting([wish]) });
  start("/settings/libraries/match");
  const list = await screen.findByRole("list", { name: /Matched, worth a look/ });
  expect(screen.getByRole("heading", { level: 2, name: /Matched, worth a look/ })).toBeTruthy();
  // Nothing waits: the tab has no count, and the empty state says so.
  expect(screen.getByRole("link", { name: "Needs a match" })).toBeTruthy();
  expect(screen.getByText("Nothing needs a match")).toBeTruthy();
  const row = within(list).getByRole("listitem", { name: "Wish (2023)" });
  expect(row.textContent).toContain("It has the most votes on TMDB: 2,400, against 3.");
  const others = within(row).getByRole("list", { name: "The others that came close to Wish (2023)" });
  expect(within(others).getAllByRole("listitem")[0]?.textContent).toContain("OverWish (2023) · TMDB 1136496· 3 votes");
  expect(row.textContent).toContain("Wish (2023) Remux-1080p.mkv");
  expect(within(row).getByRole("link", { name: "Open Wish (2023)" }).getAttribute("href")).toBe("/works/w9");
});

test("close calls page in under their heading, counted from the first page", async () => {
  const other = { ...wish, call: "c10", id: "w10", title: "Heat", year: 1995, parsed: { title: "Heat", year: 1995 } };
  signedIn({
    "GET /api/v1/libraries/close-calls": (_, url) =>
      url.searchParams.get("after") === "c1"
        ? { status: 200, body: { items: [other], total: 2 } }
        : { status: 200, body: { items: [wish], next: "c1", total: 2 } },
  });
  start("/settings/libraries/match");
  const list = await screen.findByRole("list", { name: /Matched, worth a look/ });
  expect(screen.getByRole("heading", { level: 2, name: /^Matched, worth a look\s*2$/ })).toBeTruthy();
  expect(within(list).queryByRole("listitem", { name: "Heat (1995)" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await within(list).findByRole("listitem", { name: "Heat (1995)" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
});

test("another candidate can be chosen from a close call", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/close-calls": () => waiting([wish]),
    "POST /api/v1/libraries/close-calls/c9/match": () => ({ status: 204 }),
  });
  start("/settings/libraries/match");
  const others = await screen.findByRole("list", { name: "The others that came close to Wish (2023)" });
  await userEvent.click(within(others).getByRole("button", { name: "Choose Wish (2023) · TMDB 1257708 instead" }));
  expect(sentTo(sent, "POST /api/v1/libraries/close-calls/c9/match")[0]?.body).toEqual({
    provider: "tmdb",
    id: "1257708",
  });
  const list = screen.getByRole("list", { name: /Matched, worth a look/ });
  expect(
    await within(list).findByText("Matched to Wish (2023) · TMDB 1257708 instead. Bosh is fetching its details."),
  ).toBeTruthy();
  expect(within(list).queryByRole("button", { name: /is right$/ })).toBeNull();
});

test("a work to be looked up again says so, not when it last was", async () => {
  signedIn({ "GET /api/v1/libraries/needs-match": () => waiting([{ ...beast, tried: "1970-01-01T00:00:00Z" }]) });
  start("/settings/libraries/match");
  const item = await screen.findByRole("listitem", { name: /Beast/ });
  expect(item.textContent).toContain("To be looked up again.");
  expect(item.textContent).not.toContain("1970");
});

test("a work with no metadata provider to look it up says it waits for one, until there is one", async () => {
  const stream = events();
  let waits: string | undefined = "provider";
  signedIn({
    "GET /api/v1/libraries/needs-match": () =>
      waiting([{ ...beast, tried: "1970-01-01T00:00:00Z", waiting_for: waits }]),
  });
  start("/settings/libraries/match");
  const item = await screen.findByRole("listitem", { name: /Beast/ });
  expect(item.textContent).toContain("Waiting for a metadata provider (Settings → Connections).");
  expect(item.textContent).not.toContain("To be looked up again");
  // One is connected: said without a reload.
  waits = undefined;
  act(() => stream.send("connection_health", { connection: "c1", health: null }));
  await waitFor(() => expect(item.textContent).toContain("To be looked up again."));
  expect(item.textContent).not.toContain("Waiting for a metadata provider");
});

test("a work looked up before the provider went says when it was", async () => {
  signedIn({ "GET /api/v1/libraries/needs-match": () => waiting([{ ...beast, waiting_for: "provider" }]) });
  start("/settings/libraries/match");
  const item = await screen.findByRole("listitem", { name: /Beast/ });
  expect(item.textContent).toContain("Looked up ");
  expect(item.textContent).not.toContain("Waiting for a metadata provider");
});

test("each way a close call was settled is said", async () => {
  const { settledText } = await import("./attention");
  const said = (more: Record<string, unknown>) => settledText({ ...wish, ...more } as typeof wish);
  expect(said({ settled: "runtime", chosen: { ...wish.chosen, runtime: 95 } })).toBe(
    "Its runtime, 95 min, is the one close to this copy's.",
  );
  expect(said({ settled: "accents" })).toBe("Its title is the one spelled as in the path, accents included.");
  expect(said({ settled: "popularity" })).toBe("It's the most popular on TMDB of the 2 others that scored the same.");
  expect(said({ settled: "order", runners_up: [wish.runners_up[0]] })).toBe(
    "TMDB listed it before the 1 other that scored the same.",
  );
  expect(
    said({
      settled: "score",
      chosen: { ...wish.chosen, score: 100 },
      runners_up: [{ ...wish.runners_up[0], score: 89 }],
    }),
  ).toBe("It scored 100, a little ahead of the next at 89.");
  expect(said({ settled: "something_new" })).toBe("Other candidates scored the same.");
});

test("one taken by its title alone says how far off its year is", async () => {
  const { settledText } = await import("./attention");
  const beast = {
    ...wish,
    title: "Beast",
    year: 2024,
    parsed: { title: "Beast", year: 2026 },
    chosen: { ...wish.chosen, title: "Beast", year: 2024, years_off: 2 },
  };
  const said = (more: Record<string, unknown>) => settledText({ ...beast, ...more } as typeof wish);
  expect(said({ settled: "year" })).toBe(
    "The year in the path is 2026; this one is 2024. Of those with the same title, its year is nearest.",
  );
  expect(said({ settled: "title" })).toBe(
    "The year in the path is 2026; this one is 2024. It's the only candidate with the same title.",
  );
  expect(said({ settled: "year", parsed: undefined })).toBe(
    "Its year is 2 years off the path's. Of those with the same title, its year is nearest.",
  );
  expect(settledText({ ...wish, settled: "title" } as typeof wish)).toBe(
    "It's the only candidate with the same title.",
  );
  // A name that says otherwise isn't quoted.
  expect(said({ settled: "year", parsed: { title: "Beast", year: 2025 } })).toContain("Its year is 2 years off");
  // The votes are against those as far off as it, not one further off.
  const off = (id: string, votes: number, years_off: number) => ({
    ...wish.runners_up[0],
    id,
    votes,
    score: wish.chosen.score,
    years_off,
  });
  const chosen = { ...beast.chosen, votes: 900 };
  expect(said({ settled: "votes", chosen, runners_up: [off("a", 300, 2), off("b", 5000, 10)] })).toContain(
    "900, against 300.",
  );
});

test("a candidate the runtime ruled out isn't what the votes were against", async () => {
  const { settledText } = await import("./attention");
  const ruledOut = {
    ...wish.runners_up[0],
    id: "77",
    votes: 9000,
    runtime: 40,
    runtime_agrees: false,
    ruled_out: true,
  };
  const item = {
    ...wish,
    chosen: { ...wish.chosen, runtime: 92, runtime_agrees: true },
    runners_up: [ruledOut, wish.runners_up[1]],
  };
  expect(settledText(item as typeof wish)).toBe("It has the most votes on TMDB: 2,400, against 1.");
  signedIn({ "GET /api/v1/libraries/close-calls": () => waiting([item]) });
  start("/settings/libraries/match");
  const others = await screen.findByRole("list", { name: "The others that came close to Wish (2023)" });
  // Set apart by its runtime, not its votes.
  expect(within(others).getAllByRole("listitem")[0]?.textContent).toContain("40 min");
  expect(within(others).getAllByRole("listitem")[0]?.textContent).not.toContain("9,000");
  // When no runtime agreed, none was ruled out: the votes went on among them all.
  const noneNear = {
    ...item,
    chosen: { ...item.chosen, runtime_agrees: false },
    runners_up: [{ ...ruledOut, votes: 1000, ruled_out: undefined }],
  };
  expect(settledText(noneNear as typeof wish)).toBe("It has the most votes on TMDB: 2,400, against 1,000.");
});

test("saying a close call is right takes it off, said where it was", async () => {
  let kept = false;
  const sent = signedIn({
    "GET /api/v1/libraries/close-calls": () => waiting(kept ? [] : [wish]),
    "POST /api/v1/libraries/close-calls/c9/right": () => {
      kept = true;
      return { status: 204 };
    },
  });
  start("/settings/libraries/match");
  await userEvent.click(await screen.findByRole("button", { name: "Wish (2023) is right" }));
  expect(sentTo(sent, "POST /api/v1/libraries/close-calls/c9/right")).toHaveLength(1);
  const list = screen.getByRole("list", { name: /Matched, worth a look/ });
  expect(await within(list).findByText("Kept as matched")).toBeTruthy();
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/libraries/close-calls").length).toBeGreaterThan(1));
  expect(within(list).getByText("Kept as matched")).toBeTruthy();
});

test("a work waiting shows its path, what was read from it, and its candidates with why they scored", async () => {
  signedIn({ "GET /api/v1/libraries/needs-match": () => waiting([beast]) });
  start("/settings/libraries/match");
  const item = await screen.findByRole("listitem", { name: /Beast/ });
  expect(within(item).getByText("Beast.2026.1080p.mkv")).toBeTruthy();
  expect(within(item).getByText("/media/Movies/Beast (2026)/")).toBeTruthy();
  const parsed = within(item).getByLabelText("Parsed from the path");
  expect(parsed.textContent).toContain("Title Beast");
  expect(parsed.textContent).toContain("Edition Director's Cut");
  const candidates = within(item).getByRole("list", { name: "Candidates, best first" });
  const [best, other] = within(candidates)
    .getAllByRole("listitem", { name: undefined })
    .filter((li) => li.parentElement === candidates);
  expect(best?.textContent).toContain("Score 72 out of 100");
  expect(best?.textContent).toContain("Best match");
  expect(best?.querySelector("img")?.getAttribute("src")).toBe(beast.candidates[0]?.poster);
  const why = within(best as HTMLElement).getByRole("list", { name: "Why it scored 72" });
  // A reason this client doesn't know isn't said.
  expect(
    within(why)
      .getAllByRole("listitem")
      .map((li) => li.textContent),
  ).toEqual(["For: The title matches exactly", "For: The year matches: 2026"]);
  expect(other?.textContent).toContain("Against: The year is 3 years off");
  expect(other?.textContent).not.toContain("Best match");
  expect(
    within(item).getByRole("checkbox", { name: "Also match the 2 other files named alike in Movies/Beast (2026)" }),
  ).toHaveProperty("checked", true);
});

test.each([
  ["D:\\Beast (2026)\\Beast.2026.1080p.mkv", "D:\\Beast (2026)\\", "D:\\Beast (2026)"],
  ["D:\\Films\\Beast (2026)\\Beast.2026.1080p.mkv", "D:\\Films\\Beast (2026)\\", "Films\\Beast (2026)"],
  ["\\\\nas\\films\\Beast.2026.1080p.mkv", "\\\\nas\\films\\", "nas\\films"],
  ["//nas/films\\Beast.2026.1080p.mkv", "//nas/films\\", "//nas/films"],
  // A backslash is part of a name anywhere but on Windows.
  ["/media/Odd\\Name/Beast.2026.1080p.mkv", "/media/Odd\\Name/", "media/Odd\\Name"],
])("a work waiting at %s shows its folder and its file apart", async (path, folder, alike) => {
  signedIn({ "GET /api/v1/libraries/needs-match": () => waiting([{ ...beast, path }]) });
  start("/settings/libraries/match");
  const item = await screen.findByRole("listitem", { name: /Beast/ });
  expect(within(item).getByText("Beast.2026.1080p.mkv")).toBeTruthy();
  expect(within(item).getByText(folder)).toBeTruthy();
  expect(
    within(item).getByRole("checkbox", { name: `Also match the 2 other files named alike in ${alike}` }),
  ).toBeTruthy();
});

test("choosing a candidate matches the works named alike too, and says so where it was", async () => {
  let chosen = false;
  const sent = signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting(chosen ? [] : [beast]),
    "POST /api/v1/works/w1/match": () => {
      chosen = true;
      return { status: 200, body: { work: "w1", merged: false, alike: 2 } };
    },
  });
  start("/settings/libraries/match");
  await userEvent.click(await screen.findByRole("button", { name: "Choose Beast (2026)" }));
  expect(sentTo(sent, "POST /api/v1/works/w1/match")[0]?.body).toEqual({
    provider: "tmdb",
    id: "1180221",
    alike: true,
  });
  const list = screen.getByRole("list", { name: "Works waiting for a match" });
  expect(
    await within(list).findByText(/with the 2 other files named alike\. Bosh is fetching its details/),
  ).toBeTruthy();
  // The list is read again; what was chosen stays, said, and the count goes.
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/libraries/needs-match").length).toBeGreaterThan(1));
  expect(within(list).getByText(/Matched to/).textContent).toContain("Beast (2026)");
  expect(screen.queryByRole("button", { name: /^Choose/ })).toBeNull();
  await waitFor(() => expect(screen.getByRole("link", { name: "Needs a match" })).toBeTruthy());
});

test("left unticked, a choice is the one work's alone", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting([beast]),
    "POST /api/v1/works/w1/match": () => ({ status: 200, body: { work: "w1", merged: false, alike: 0 } }),
  });
  start("/settings/libraries/match");
  await userEvent.click(await screen.findByRole("checkbox", { name: /Also match the 2 other files/ }));
  await userEvent.click(screen.getByRole("button", { name: "Choose The Beast (2023)" }));
  expect(sentTo(sent, "POST /api/v1/works/w1/match")[0]?.body).toEqual({
    provider: "tmdb",
    id: "760104",
    alike: false,
  });
  const list = screen.getByRole("list", { name: "Works waiting for a match" });
  expect(await within(list).findByText(/Bosh is fetching its details/)).toBeTruthy();
  expect(within(list).queryByText(/other files named alike\./)).toBeNull();
});

test("searching again and entering an id find other candidates", async () => {
  const heat = {
    provider: "tmdb",
    id: "949",
    title: "Heat",
    year: 1995,
    score: 95,
    reasons: [
      { kind: "title_same", good: true },
      { kind: "year_same", good: true },
    ],
  };
  const entered = {
    provider: "tmdb",
    id: "577922",
    title: "Tenet",
    year: 2020,
    score: 100,
    reasons: [{ kind: "entered", good: true }],
  };
  // The search a work page's Fix the match uses too.
  const asked: Record<string, string>[] = [];
  signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting([beast]),
    "GET /api/v1/metadata/candidates": (_, url) => {
      const query = Object.fromEntries(url.searchParams);
      asked.push(query);
      if (query.year === "99") {
        return {
          status: 422,
          body: {
            code: "invalid",
            message: "Check the fields.",
            details: { fields: { year: "Enter a year from 1870 on." } },
          },
        };
      }
      return { status: 200, body: { items: query.id ? [entered] : [heat] } };
    },
  });
  start("/settings/libraries/match");
  await userEvent.click(await screen.findByText("Not these? Search again, enter an id, or mark it as your own"));
  const title = screen.getByRole("textbox", { name: "Title" });
  const year = screen.getByRole("textbox", { name: "Year (optional)" });
  await userEvent.clear(title);
  await userEvent.click(screen.getByRole("button", { name: "Search" }));
  expect(await screen.findByText("Enter a title to search for.")).toBeTruthy();
  expect(asked).toHaveLength(0);

  await userEvent.type(title, "Heat");
  await userEvent.clear(year);
  await userEvent.type(year, "99");
  await userEvent.click(screen.getByRole("button", { name: "Search" }));
  expect(await screen.findByText("Enter a year from 1870 on.")).toBeTruthy();

  await userEvent.clear(year);
  await userEvent.type(year, "1995");
  await userEvent.click(screen.getByRole("button", { name: "Search" }));
  expect(asked.at(-1)).toEqual({ title: "Heat", year: "1995", library: "l1" });
  expect(await screen.findByRole("button", { name: "Choose Heat (1995)" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Choose Beast (2026)" })).toBeNull();

  await userEvent.selectOptions(screen.getByRole("combobox", { name: "Provider" }), "imdb");
  await userEvent.type(screen.getByRole("textbox", { name: "Id" }), " tt6723592 ");
  await userEvent.click(screen.getByRole("button", { name: "Look up" }));
  expect(asked.at(-1)).toEqual({ provider: "imdb", id: "tt6723592", library: "l1" });
  expect(await screen.findByText("Looked up by its id")).toBeTruthy();
});

test("a work waiting stays as it was asked about until its answer when the event comes first", async () => {
  const stream = events();
  let mine = false;
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting(mine ? [] : [{ ...beast, candidates: [] }]),
    "POST /api/v1/libraries/needs-match/w1/own": async () => {
      mine = true;
      await waits;
      return { status: 204 };
    },
  });
  const { client } = start("/settings/libraries/match");
  await userEvent.click(await screen.findByRole("button", { name: "Mark as your own" }));
  await waitFor(() => expect(mine).toBe(true));
  stream.send("works_changed", { libraries: ["l1"], library: "l1" });
  expect(client.isFetching()).toBe(0);
  expect(screen.getByRole("listitem", { name: /Beast/ })).toBeTruthy();
  answer();
  await waitFor(() => expect(screen.queryByRole("button", { name: "Mark as your own" })).toBeNull());
  await settled(client);
});

test("a work with no candidates offers the other ways at once, and can be marked as your own", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting([{ ...beast, alike: 0, candidates: [] }]),
    "POST /api/v1/libraries/needs-match/w1/own": () => ({ status: 204 }),
  });
  start("/settings/libraries/match");
  expect(await screen.findByText(/No candidates\. Search with another title or year/)).toBeTruthy();
  expect(screen.queryByRole("checkbox")).toBeNull();
  // Open already: Mark as your own can be pressed.
  await userEvent.click(screen.getByRole("button", { name: "Mark as your own" }));
  expect(sentTo(sent, "POST /api/v1/libraries/needs-match/w1/own")).toHaveLength(1);
  const list = screen.getByRole("list", { name: "Works waiting for a match" });
  expect(await within(list).findByText(/is now your own\. It keeps the name from its path/)).toBeTruthy();
});

test("a choice the server refuses says why, and nothing changes", async () => {
  signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting([beast]),
    "POST /api/v1/works/w1/match": () => ({
      status: 503,
      body: { code: "unavailable", message: "TMDB can't be reached just now. Try again in a minute." },
    }),
  });
  start("/settings/libraries/match");
  await userEvent.click(await screen.findByRole("button", { name: "Choose Beast (2026)" }));
  expect((await screen.findByRole("alert")).textContent).toContain("TMDB can't be reached just now.");
  expect(screen.getByRole("button", { name: "Choose Beast (2026)" })).toBeTruthy();
});

test("a file Bosh itself couldn't keep the probe of says so in its own words, not FFprobe's", async () => {
  const tooLong = { ...rejected, id: "p3", cause: "probe_too_long", reason: undefined };
  const unanswered = {
    ...rejected,
    id: "p4",
    path: "/media/Movies/Alien (1979)/Alien.mkv",
    cause: "answer_unreadable",
    reason: undefined,
  };
  const ffprobe = { ...rejected, id: "p5", path: "/media/Movies/Heat (1995)/Heat.mkv", cause: "ffprobe" };
  const unknown = {
    ...rejected,
    id: "p6",
    path: "/media/Movies/Up (2009)/Up.mkv",
    cause: "something_new",
    reason: undefined,
  };
  signedIn({
    "GET /api/v1/libraries/problems": () => ({
      status: 200,
      body: { items: [tooLong, unanswered, ffprobe, unknown], total: 4 },
    }),
  });
  start("/settings/libraries/problems");
  const list = await screen.findByRole("list", { name: "Files with problems" });
  expect(within(list).getByText("FFprobe read it, but found more in it than Bosh keeps for a file.")).toBeTruthy();
  expect(within(list).getByText("The transcoder's answer about it couldn't be read.")).toBeTruthy();
  expect(within(list).getByText("FFprobe couldn't read it: Invalid data found when processing input")).toBeTruthy();
  expect(within(list).getByText("Bosh couldn't read it."), "a cause not known here isn't put on FFprobe").toBeTruthy();
});

test("nothing waiting says so", async () => {
  signedIn();
  start("/settings/libraries/match");
  expect(await screen.findByText("Nothing needs a match")).toBeTruthy();
});

test("files with problems each say why and what to do, and can be tried again now", async () => {
  let asked = 0;
  let retried = false;
  const sent = signedIn({
    "GET /api/v1/libraries/problems": () => {
      // Tried again: it's listed as being tried, then read.
      if (retried) asked += 1;
      const items = !retried
        ? [unreadable, rejected]
        : asked < 2
          ? [{ ...unreadable, retrying: true, retry_at: null }, rejected]
          : [rejected];
      return { status: 200, body: { items, total: items.length } };
    },
    "POST /api/v1/libraries/problems/p1/retry": () => {
      retried = true;
      return { status: 202 };
    },
  });
  start("/settings/libraries/problems");
  const list = await screen.findByRole("list", { name: "Files with problems" });
  expect(within(list).getByText("It couldn't be opened, 3 times in a row.")).toBeTruthy();
  expect(within(list).getByText(/Check that its disk or share is awake/)).toBeTruthy();
  expect(within(list).getByText("FFprobe couldn't read it: Invalid data found when processing input")).toBeTruthy();
  expect(within(list).getByText(/Replace the file, then try it again/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Try Heat.mkv again now" }));
  expect(sentTo(sent, "POST /api/v1/libraries/problems/p1/retry")).toHaveLength(1);
  // It stays while it's tried, and leaves once it reads.
  expect(await screen.findByText(/Trying it again…/)).toBeTruthy();
  expect(screen.getByText("/media/Movies/Heat (1995)/Heat.mkv")).toBeTruthy();
  // It can be asked again: a file the probe passes by stays marked.
  expect(screen.getByRole("button", { name: "Try Heat.mkv again now" })).toHaveProperty("disabled", false);
  await waitFor(() => expect(screen.queryByText("/media/Movies/Heat (1995)/Heat.mkv")).toBeNull());
  expect(screen.getByText("/media/Movies/Ronin (1998)/Ronin.avi")).toBeTruthy();
});

test.each([
  ["the next file's Try again now", true],
  ["the page, with no file left,", false],
])("Try again now keeps focus while it asks and is tried, and %s has it once the file goes", async (_, more) => {
  let answer = () => {};
  const asking = new Promise<void>((resolve) => (answer = resolve));
  const rest = more ? [rejected] : [];
  let listed = [{ ...unreadable, retrying: false }, ...rest];
  const sent = signedIn({
    "GET /api/v1/libraries/problems": () => ({ status: 200, body: { items: listed, total: listed.length } }),
    "POST /api/v1/libraries/problems/p1/retry": async () => {
      await asking;
      listed = [{ ...unreadable, retrying: true }, ...rest];
      return { status: 202 };
    },
  });
  start("/settings/libraries/problems");
  const button = await screen.findByRole("button", { name: "Try Heat.mkv again now" });
  button.focus();
  await userEvent.keyboard("{Enter}");
  await waitFor(() => expect(button.getAttribute("aria-busy")).toBe("true"));
  expect(button).toHaveProperty("disabled", false);
  expect(button.getAttribute("aria-disabled")).toBe("true");
  expect(document.activeElement).toBe(button);
  // Pressed again meanwhile, it isn't asked twice.
  await userEvent.keyboard("{Enter}");
  answer();
  await waitFor(() => expect(button.getAttribute("aria-busy")).toBeNull());
  expect(button.getAttribute("aria-disabled")).toBeNull();
  expect(sentTo(sent, "POST /api/v1/libraries/problems/p1/retry")).toHaveLength(1);
  expect(document.activeElement).toBe(button);
  await nextFrame();
  // Read: the list says so the next time it's asked for.
  listed = rest;
  await waitFor(() => expect(button.isConnected).toBe(false), { timeout: 5000 });
  await waitFor(() =>
    expect(document.activeElement).toBe(
      more
        ? screen.getByRole("button", { name: "Try Ronin.avi again now" })
        : screen.getByRole("link", { name: /^Files with problems/ }),
    ),
  );
});

test("a file that fails again says so, and can be tried again", async () => {
  let retried = false;
  let asked = 0;
  signedIn({
    "GET /api/v1/libraries/problems": () => {
      if (retried) asked += 1;
      const file = retried && asked < 2 ? { ...rejected, retrying: true } : rejected;
      return { status: 200, body: { items: [file], total: 1 } };
    },
    "POST /api/v1/libraries/problems/p2/retry": () => {
      retried = true;
      return { status: 202 };
    },
  });
  start("/settings/libraries/problems");
  await userEvent.click(await screen.findByRole("button", { name: "Try Ronin.avi again now" }));
  expect(await screen.findByText(/Trying it again…/)).toBeTruthy();
  await waitFor(() => expect(screen.queryByText(/Trying it again…/)).toBeNull());
  expect(screen.getByText(/Tried again on the next scan you ask for/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "Try Ronin.avi again now" })).toHaveProperty("disabled", false);
});

test("a file tried again with no transcoder says it's tried once there's one, aloud too", async () => {
  let retried = false;
  signedIn({
    "GET /api/v1/libraries/problems": () => ({
      status: 200,
      body: {
        items: [
          retried ? { ...unreadable, retry_at: null, needs_transcoder: true } : unreadable,
          // One whose own time came with no transcoder: not a time gone by, with no reason.
          { ...unreadable, id: "p3", path: "/media/Movies/Casino.mkv", needs_transcoder: true },
        ],
        total: 2,
      },
    }),
    "POST /api/v1/libraries/problems/p1/retry": () => {
      retried = true;
      return { status: 202 };
    },
  });
  start("/settings/libraries/problems");
  const row = (await screen.findByText("/media/Movies/Heat (1995)/Heat.mkv")).closest("li") as HTMLElement;
  expect(within(row).getByText(/Tried again by itself/)).toBeTruthy();
  const other = screen.getByText("/media/Movies/Casino.mkv").closest("li") as HTMLElement;
  expect(within(other).getByText("Movies · Tried again once a transcoder is available")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Try Heat.mkv again now" }));
  expect(await within(row).findByText("Movies · Tried again once a transcoder is available")).toBeTruthy();
  await waitFor(() =>
    expect(screen.getAllByRole("status").map((s) => s.textContent)).toContain(
      "Tried again once a transcoder is available",
    ),
  );
  expect(screen.queryByText("Trying it again. It leaves the list once it reads.")).toBeNull();
});

test("a file tried again stays trying when the list can't be read again", async () => {
  let retried = false;
  signedIn({
    "GET /api/v1/libraries/problems": () =>
      retried
        ? { status: 500, body: { code: "internal", message: "Broke." } }
        : { status: 200, body: { items: [rejected], total: 1 } },
    "POST /api/v1/libraries/problems/p2/retry": () => {
      retried = true;
      return { status: 202 };
    },
  });
  start("/settings/libraries/problems");
  await userEvent.click(await screen.findByRole("button", { name: "Try Ronin.avi again now" }));
  expect(await screen.findByText("Broke.")).toBeTruthy();
  expect(screen.getByText(/Trying it again…/)).toBeTruthy();
});

test("a file in a folder that's offline can't be tried now, and says why", async () => {
  signedIn({
    "GET /api/v1/libraries/problems": () => ({ status: 200, body: { items: [unreadable], total: 1 } }),
    "POST /api/v1/libraries/problems/p1/retry": () => ({
      status: 409,
      body: { code: "conflict", message: "That file's folder is offline. It's tried again once the folder is back." },
    }),
  });
  start("/settings/libraries/problems");
  await userEvent.click(await screen.findByRole("button", { name: "Try Heat.mkv again now" }));
  expect((await screen.findByRole("alert")).textContent).toContain("That file's folder is offline.");
  expect(screen.getByRole("button", { name: "Try Heat.mkv again now" })).toHaveProperty("disabled", false);
});

test("no files with problems says so", async () => {
  signedIn();
  start("/settings/libraries/problems");
  expect(await screen.findByText("No files with problems")).toBeTruthy();
});

test("a library's card shows its scan's stages and time left while it runs, then when it was last scanned", async () => {
  const stream = events();
  let status: Record<string, unknown> = idle;
  signedIn({ "GET /api/v1/libraries/l1/scan": () => ({ status: 200, body: status }) });
  start("/settings/libraries");
  expect(await screen.findByText(/^Last scanned (today|yesterday|Nov 24)/)).toBeTruthy();

  status = {
    ...idle,
    scanning: true,
    first: true,
    listed: false,
    found: 900,
    to_read: 900,
    read: 120,
    grouped: 100,
    files: 100,
    identified: 40,
    fetched: 10,
  };
  stream.send("scan_started", { library: "l1", location: "f1", scan: 1 });
  const scan = await screen.findByRole("group", { name: "Scanning" });
  expect(within(scan).getByText("Working out the time left…")).toBeTruthy();
  const stages = within(scan)
    .getAllByRole("listitem")
    .map((li) => li.textContent);
  expect(stages).toEqual(["Found (now)900", "Read120", "Grouped100", "Identified40", "Fetched10"]);
  expect(screen.getByRole("button", { name: "Scanning…" })).toHaveProperty("disabled", true);

  status = { ...status, listed: true, seconds_left: 240 };
  expect(await within(scan).findByText("About 4 minutes left")).toBeTruthy();
  expect(within(scan).getAllByRole("listitem")[1]?.textContent).toBe("Read (now)120");

  status = idle;
  stream.send("scan_finished", { library: "l1", location: "f1", scan: 1 });
  expect(await screen.findByText(/^Last scanned/)).toBeTruthy();
  expect(screen.queryByRole("group", { name: "Scanning" })).toBeNull();
});

test("a folder's row says how it finds changes, when it was last scanned and its files", async () => {
  signedIn();
  start("/settings/libraries");
  const row = (await screen.findByText("/media/Movies")).closest("li") as HTMLElement;
  expect(within(row).getByText(/^Watching for changes · Last scanned .+ · 1,342 files$/)).toBeTruthy();
  expect(within(row).getByText("Online")).toBeTruthy();
});

test("a folder not watched is checked on a schedule, and one never scanned says so", async () => {
  signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail({ watched: false, walk_every_hours: 6, last_scanned: null, files: 0 }),
    }),
  });
  start("/settings/libraries");
  expect(await screen.findByText("Checks for changes every 6 hours · Last scanned not yet · 0 files")).toBeTruthy();
});

test("an offline folder is checking while the server says its scan is queued, ended events missed or not", async () => {
  const stream = events();
  let queued = true;
  signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail({ reachable: false, offline_since: "2026-11-20T08:00:00Z", scan_queued: queued }),
    }),
  });
  start("/settings/libraries");
  expect(await screen.findByRole("button", { name: "Checking…" })).toBeTruthy();
  // Its end missed: the stream's reset reads the folder again.
  queued = false;
  stream.send("reset", {});
  expect(await screen.findByRole("button", { name: "Check again" })).toBeTruthy();
  // Queued again by someone else, and out of the queue: the stream says
  // so, and the folder is read again, with no timer.
  queued = true;
  stream.send("scan_queued", { library: "l1", location: "f1", queued: true });
  expect(await screen.findByRole("button", { name: "Checking…" })).toBeTruthy();
  queued = false;
  stream.send("scan_queued", { library: "l1", location: "f1", queued: false });
  expect(await screen.findByRole("button", { name: "Check again" })).toBeTruthy();
});

test.each([
  ["scan_finished", { library: "l1", location: "f1", scan: 1 }],
  ["scan_queued", { library: "l1", location: "f1", queued: false }],
  ["reset", {}],
])("a check over before the folder is first read isn't left as checking: %s", async (event, data) => {
  const stream = events();
  const first = held();
  const folder = (queued: boolean) => ({
    status: 200,
    body: detail({ reachable: false, offline_since: "2026-11-20T08:00:00Z", scan_queued: queued }),
  });
  let asked = 0;
  signedIn({
    "GET /api/v1/libraries/l1": async (body, url) => ((asked += 1) === 1 ? first.route(body, url) : folder(false)),
  });
  start("/settings/libraries");
  await first.sent();
  stream.send(event, data);
  await first.answer(folder(true));
  expect(await screen.findByRole("button", { name: "Check again" })).toBeTruthy();
});

test("an offline folder says what that means, is checked again, and its files can be forgotten", async () => {
  // A date in another year is written with it.
  vi.setSystemTime("2026-12-01T12:00:00Z");
  const stream = events();
  let gone = false;
  const sent = signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail(gone ? { files: 0 } : { reachable: false, offline_since: "2026-11-20T08:00:00Z" }),
    }),
    "POST /api/v1/libraries/l1/locations/f1/scan": () => ({ status: 202 }),
    "POST /api/v1/libraries/l1/locations/f1/forget": () => {
      gone = true;
      return { status: 200, body: { files: 1342 } };
    },
  });
  const { client } = start("/settings/libraries");
  expect(await screen.findByText("Offline since Nov 20.")).toBeTruthy();
  expect(screen.getByText(/Its 1,342 files show as unavailable, and nothing has been removed/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  expect(sentTo(sent, "POST /api/v1/libraries/l1/locations/f1/scan")).toHaveLength(1);
  expect(await screen.findByRole("button", { name: "Checking…" })).toBeTruthy();
  // Another folder's scan ending isn't this one's.
  stream.send("scan_started", { library: "l1", location: "f9", scan: 9 });
  stream.send("scan_finished", { library: "l1", location: "f9", scan: 9 });
  await settled(client);
  expect(screen.getByRole("button", { name: "Checking…" })).toBeTruthy();
  // Its own ends with the folder still offline: it can be checked again.
  stream.send("scan_started", { library: "l1", location: "f1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "f1", scan: 1 });
  expect(await screen.findByRole("button", { name: "Check again" })).toBeTruthy();

  await userEvent.click(screen.getByRole("button", { name: "Forget files…" }));
  const dialog = await screen.findByRole("dialog", { name: "Forget the 1,342 unreachable files in Movies?" });
  expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(sentTo(sent, "POST /api/v1/libraries/l1/locations/f1/forget")).toHaveLength(0);

  await userEvent.click(screen.getByRole("button", { name: "Forget files…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Forget 1,342 files" }));
  expect(sentTo(sent, "POST /api/v1/libraries/l1/locations/f1/forget")).toHaveLength(1);
  await waitFor(() => expect(screen.queryByText(/Offline since/)).toBeNull());
  expect(screen.queryByRole("dialog")).toBeNull();
});

test.each([
  [
    "a drive's alone",
    { missing: 120, drive_away: 120, holding_many: false },
    "They're on a drive Bosh can't find. Bosh is keeping them until the drive is back.",
  ],
  [
    "one file",
    { missing: 1, drive_away: 1, holding_many: false },
    "It's on a drive Bosh can't find. Bosh is keeping it until the drive is back.",
  ],
  [
    "a drive's, and others going as usual",
    { missing: 121, drive_away: 120, holding_many: false },
    "120 of them are on a drive Bosh can't find. Bosh is keeping those until the drive is back.",
  ],
  [
    "a drive's, and many others",
    { missing: 1200, drive_away: 1, holding_many: true },
    "1 of them is on a drive Bosh can't find. Bosh is keeping it until the drive is back. So many of the others went at once that Bosh is keeping them too, in case they come back.",
  ],
])("a folder's row says why its missing files are kept: %s", async (_, held, words) => {
  signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail({ files: 6655, holding: true, ...held }) }),
  });
  start("/settings/libraries");
  await screen.findByText(/ missing\.$/);
  const row = screen.getByText("/media/Movies").closest("li") as HTMLElement;
  expect(within(row).getByText(words)).toBeTruthy();
});

test("a folder holding its missing files says how many, and forgets only those while it's online", async () => {
  let gone = false;
  const sent = signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail(gone ? { files: 6655 } : { files: 6655, missing: 120, holding: true }),
    }),
    "POST /api/v1/libraries/l1/locations/f1/forget-missing": () => {
      gone = true;
      return { status: 200, body: { files: 120 } };
    },
  });
  start("/settings/libraries");
  expect(await screen.findByText("120 files missing.")).toBeTruthy();
  const row = screen.getByText("/media/Movies").closest("li") as HTMLElement;
  // Online still: its pill says so, and only its missing files can go.
  expect(within(row).getByText("Online")).toBeTruthy();
  expect(within(row).getByText("So many went at once that Bosh is keeping them, in case they come back.")).toBeTruthy();
  await userEvent.click(within(row).getByRole("button", { name: "Forget files…" }));
  const dialog = await screen.findByRole("dialog", { name: "Forget the 120 missing files in Movies?" });
  expect(within(dialog).getByText("Nothing on disk is touched: Bosh only reads.")).toBeTruthy();
  expect(within(dialog).getByText(/The files there now stay\./)).toBeTruthy();
  expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Forget 120 files" }));
  expect(sentTo(sent, "POST /api/v1/libraries/l1/locations/f1/forget-missing")).toHaveLength(1);
  expect(sentTo(sent, "POST /api/v1/libraries/l1/locations/f1/forget")).toHaveLength(0);
  await waitFor(() => expect(screen.queryByText("120 files missing.")).toBeNull());
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("Settings open on another screen shows a library's folders and problems as they are now", async () => {
  const stream = events();
  let forgotten = false;
  let folders = 2;
  const other = { ...folder, id: "f2", root: "/media/More Movies" };
  const sent = signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: {
        ...detail(forgotten ? { files: 6655 } : { files: 6655, missing: 120, holding: true }),
        locations: [{ ...folder, ...(forgotten ? {} : { missing: 120, holding: true }) }, other].slice(0, folders),
      },
    }),
    "GET /api/v1/libraries/problems": () => ({
      status: 200,
      body: forgotten ? { items: [], total: 0 } : { items: [unreadable, rejected], total: 2 },
    }),
  });
  const { client } = start("/settings/libraries");
  expect(await screen.findByText("120 files missing.")).toBeTruthy();
  expect(screen.getByText("/media/More Movies")).toBeTruthy();
  const tabs = await screen.findByRole("navigation", { name: "Libraries sections" });
  expect(await within(tabs).findByRole("link", { name: "Files with problems, 2 files" })).toBeTruthy();
  // Its collections or its place among the libraries: neither is read for that.
  await settled(client);
  sent.length = 0;
  stream.send("library_changed", { library: "l1" });
  await settled(client);
  expect(sentTo(sent, "GET /api/v1/libraries/l1")).toEqual([]);
  expect(sentTo(sent, "GET /api/v1/libraries/problems")).toEqual([]);
  // Its missing files are forgotten elsewhere.
  forgotten = true;
  stream.send("library_changed", { library: "l1", files: true });
  await waitFor(() => expect(screen.queryByText("120 files missing.")).toBeNull());
  await waitFor(() => expect(within(tabs).queryByRole("link", { name: /2 files/ })).toBeNull());
  // Then a folder is taken away.
  folders = 1;
  stream.send("library_changed", { library: "l1", files: true });
  await waitFor(() => expect(screen.queryByText("/media/More Movies")).toBeNull());
  expect(screen.getByText("/media/Movies")).toBeTruthy();
});

test("a folder's Forget stays as it asked until its answer when the event comes first", async () => {
  const stream = events();
  let gone = false;
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail(gone ? { files: 6655 } : { files: 6655, missing: 120, holding: true }),
    }),
    "POST /api/v1/libraries/l1/locations/f1/forget-missing": async () => {
      gone = true;
      await waits;
      return { status: 200, body: { files: 120 } };
    },
  });
  const { client } = start("/settings/libraries");
  await userEvent.click(await screen.findByRole("button", { name: "Forget files…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Forget 120 files" }));
  await waitFor(() => expect(gone).toBe(true));
  stream.send("library_changed", { library: "l1", files: true });
  expect(client.isFetching()).toBe(0);
  expect(screen.getByRole("dialog", { name: "Forget the 120 missing files in Movies?" })).toBeTruthy();
  answer();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(screen.queryByText("120 files missing.")).toBeNull());
});

test.each([
  ["its files are forgotten on another screen", { missing: 120, holding: true }],
  ["it's back", { reachable: false, offline_since: "2026-11-20T08:00:00Z" }],
])("a folder's Forget not yet answered for closes once %s", async (_, was) => {
  const stream = events();
  let gone = false;
  signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail({ files: 6655, ...(gone ? {} : was) }),
    }),
  });
  start("/settings/libraries");
  await userEvent.click(await screen.findByRole("button", { name: "Forget files…" }));
  await screen.findByRole("dialog", { name: /^Forget the .* files in Movies\?/ });
  gone = true;
  stream.send("library_changed", { library: "l1", files: true });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.queryByRole("button", { name: "Forget files…" })).toBeNull();
  // The button that asked went too: focus is on the nearest left, its library's.
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("link", { name: "Edit Movies" })));
});

test("a folder's Forget confirmed leaves focus nearby once the folder is read again", async () => {
  let gone = false;
  let answer = () => {};
  const again = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/libraries/l1": async () => {
      if (gone) await again;
      return { status: 200, body: detail({ files: 6655, ...(gone ? {} : { missing: 120, holding: true }) }) };
    },
    "POST /api/v1/libraries/l1/locations/f1/forget-missing": () => {
      gone = true;
      return { status: 200, body: { files: 120 } };
    },
  });
  start("/settings/libraries");
  const ask = await screen.findByRole("button", { name: "Forget files…" });
  await userEvent.click(ask);
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Forget 120 files" }));
  await waitFor(() => expect(document.activeElement).toBe(ask));
  await nextFrame();
  answer();
  await waitFor(() => expect(ask.isConnected).toBe(false));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("link", { name: "Edit Movies" })));
});

test.each([["a keyboard"], ["a TV's remote"]])("a folder taken away leaves focus nearby, with %s", async (what) => {
  if (what === "a TV's remote") localStorage.setItem("bosh-tv", "1");
  let folders = [folder, { ...folder, id: "f2", root: "/media/More Movies" }];
  let answer = () => {};
  const again = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/libraries/l1": async () => {
      if (folders.length === 1) await again;
      return { status: 200, body: { ...detail(), locations: folders } };
    },
    "DELETE /api/v1/libraries/l1/locations/f2": () => {
      folders = [folder];
      return { status: 204 };
    },
  });
  start("/settings/libraries/l1");
  const ask = await screen.findByRole("button", { name: "Take /media/More Movies away…" });
  await userEvent.click(ask);
  await userEvent.click(
    within(await screen.findByRole("dialog")).getByRole("button", { name: "Take the folder away" }),
  );
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(ask));
  await nextFrame();
  answer();
  await waitFor(() => expect(ask.isConnected).toBe(false));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add a folder" })));
});

test("a folder's Forget backed out of gives focus back to what asked", async () => {
  signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail({ files: 6655, missing: 120, holding: true }) }),
  });
  start("/settings/libraries");
  const ask = await screen.findByRole("button", { name: "Forget files…" });
  await userEvent.click(ask);
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(document.activeElement).toBe(ask));
});

test("removing a library asked about while it's removed on another screen leaves focus on the way back", async () => {
  const stream = events();
  let gone = false;
  signedIn({
    "GET /api/v1/libraries/l1": () =>
      gone
        ? { status: 404, body: { code: "not_found", message: "There's nothing here." } }
        : { status: 200, body: detail() },
  });
  start("/settings/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "Remove Movies…" }));
  await screen.findByRole("dialog");
  gone = true;
  stream.send("library_changed", { library: "l1", files: true });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(document.activeElement).not.toBe(document.body));
  expect(screen.getByRole("main").contains(document.activeElement)).toBe(true);
});

test.each([
  ["an offline folder", { reachable: false, offline_since: "2026-11-20T08:00:00Z" }, "forget", "Forget 1,342 files"],
  ["a folder holding its missing files", { missing: 120, holding: true }, "forget-missing", "Forget 120 files"],
])("forgetting files of %s reads titles opened before it again", async (_, more, route, confirm) => {
  signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail(more) }),
    [`POST /api/v1/libraries/l1/locations/f1/${route}`]: () => ({ status: 200, body: { files: 1 } }),
  });
  const { client } = start("/settings/libraries");
  // Read a moment ago, so still current: a film, a show and its season.
  const read = [
    ["work", "w1"],
    ["show", "s1"],
    ["season", "s1", 1],
  ];
  for (const key of read) client.setQueryData(key, {});
  const stale = () => read.filter((key) => client.getQueryState(key)?.isInvalidated);
  await userEvent.click(await screen.findByRole("button", { name: "Forget files…" }));
  const dialog = await screen.findByRole("dialog");
  expect(stale()).toEqual([]);
  await userEvent.click(within(dialog).getByRole("button", { name: confirm }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(stale()).toEqual(read);
});

test("a folder's question about taking it away closes once it's taken away on another screen", async () => {
  const stream = events();
  const other = { ...folder, id: "f2", root: "/media/More Movies" };
  let folders = [folder, other];
  signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: { ...detail(), locations: folders } }),
  });
  start("/settings/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "Take /media/More Movies away…" }));
  await screen.findByRole("dialog");
  folders = [folder];
  stream.send("library_changed", { library: "l1", files: true });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.queryByText("/media/More Movies")).toBeNull();
  // The one folder left has nothing to press: the button after the list.
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add a folder" })));
});

test("a folder with missing files it isn't holding shows nothing of them", async () => {
  signedIn({
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail({ files: 10, missing: 2, holding: false }) }),
  });
  start("/settings/libraries");
  const row = (await screen.findByText("/media/Movies")).closest("li") as HTMLElement;
  expect(within(row).queryByText(/missing/)).toBeNull();
  expect(within(row).queryByRole("button", { name: "Forget files…" })).toBeNull();
});

test("an offline folder's row has a quiet Offline pill and its folder's icon, not the indicator's danger", async () => {
  signedIn({
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: detail({ reachable: false, offline_since: "2026-11-20T08:00:00Z" }),
    }),
  });
  start("/settings/libraries");
  const row = (await screen.findByText("/media/Movies")).closest("li") as HTMLElement;
  const pill = within(row).getByText("Offline");
  expect(pill.className).toContain("bg-well");
  expect(pill.className).not.toContain("bg-danger");
  expect(row.querySelector("svg path")?.getAttribute("d")).toBe(drawn("folder"));
});

test("a folder on a share has the disk's icon", async () => {
  signedIn({ "GET /api/v1/libraries/l1": () => ({ status: 200, body: detail({ root: "//nas/media/Movies" }) }) });
  start("/settings/libraries");
  const row = (await screen.findByText("//nas/media/Movies")).closest("li") as HTMLElement;
  expect(within(row).getByText("Online").className).toContain("bg-tint-soft");
  expect(row.querySelector("svg path")?.getAttribute("d")).toBe(drawn("disk"));
});

const severance = {
  id: "w2",
  kind: "show",
  library: { id: "l2", name: "TV Shows" },
  title: "Severence",
  path: "/media/TV/Severence {tvdb-371980}",
  parsed: { title: "Severence", tvdb_id: 371980 },
  files: 9,
  alike: 0,
  tried: "2026-11-24T09:31:00Z",
  candidates: [{ provider: "tmdb", id: "95396", kind: "show", title: "Severance", year: 2022, score: 52, reasons: [] }],
};

test("a show waiting for a match is one row, by its folder, and a film's is the film's", async () => {
  signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting([{ ...beast, candidates: [] }, severance]),
  });
  const [tv, movie] = [drawn("tv"), drawn("movie")];
  start("/settings/libraries/match");
  const show = await screen.findByRole("listitem", { name: /Severence/ });
  const icon = (name: RegExp) =>
    screen.getByRole("heading", { level: 2, name }).querySelector("path")?.getAttribute("d");
  expect(icon(/Severence/)).toBe(tv);
  expect(icon(/Beast/)).toBe(movie);
  expect(within(show).getByText("Severence {tvdb-371980}", { exact: false }).textContent).toBe(severance.path);
  expect(within(show).getByLabelText("Parsed from the path").textContent).toBe("Title SeverenceTVDB id 371980");
  expect(within(show).getByText(/TV Shows · 9 files · Looked up/)).toBeTruthy();
  expect(within(show).getByText("Show · TMDB 95396")).toBeTruthy();
  expect(within(show).queryByRole("checkbox")).toBeNull();
});

test("a show waiting is searched for and looked up among shows, by TVDB's id too", async () => {
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/libraries/needs-match": () => waiting([beast, severance]),
    "GET /api/v1/metadata/candidates": (_, url) => {
      asked.push(url.search);
      return { status: 200, body: { items: [] } };
    },
  });
  const user = userEvent.setup();
  start("/settings/libraries/match");
  const show = await screen.findByRole("listitem", { name: /Severence/ });
  await user.click(within(show).getByText(/Not these\?/));
  await user.click(within(show).getByRole("button", { name: "Search" }));
  await user.selectOptions(within(show).getByRole("combobox", { name: "Provider" }), "tvdb");
  await user.type(within(show).getByRole("textbox", { name: "Id" }), "371980");
  await user.click(within(show).getByRole("button", { name: "Look up" }));
  await waitFor(() => expect(asked).toHaveLength(2));
  expect(asked.map((search) => Object.fromEntries(new URLSearchParams(search)))).toEqual([
    { title: "Severence", library: "l2", kind: "show" },
    { provider: "tvdb", id: "371980", library: "l2", kind: "show" },
  ]);
  const film = screen.getByRole("listitem", { name: /Beast/ });
  await user.click(within(film).getByText(/Not these\?/));
  expect(within(film).queryByRole("option", { name: "TVDB" })).toBeNull();
});
