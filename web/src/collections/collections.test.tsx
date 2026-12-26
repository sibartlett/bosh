import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { chooseTarget } from "../remote/socket";
import {
  at,
  DROPPED,
  events,
  me,
  remoteSockets,
  serve,
  settled,
  start,
  twoTabs,
  type Handler,
  type Route,
  noConnection,
  UNREACHABLE,
  noFacts,
} from "../testing";
import { PHONE } from "../ui";
import {
  libraryNames,
  newCondition,
  newRule,
  readRule,
  ruleWords,
  writeRule,
  type Condition,
  type Group,
} from "./rules";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  document.documentElement.classList.remove("tv");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const movies = { id: "l1", name: "Movies", kind: "movies" };
const member = { account: { id: "b", name: "Alex" }, profile: { id: "q", name: "Alex", role: "member", main: false } };

const card = (id: string, title: string, year = 2020) => ({
  id,
  kind: "movie",
  title,
  year,
  copies: 1,
  available: true,
  origin: "provider",
  ids: [],
  watched: false,
  in_my_list: false,
  listable: true,
});

const lateNight = {
  id: "c1",
  title: "Late Night",
  library: "l1",
  count: 2,
  for_whoever_is_looking: false,
  sort: "custom",
  summary: "After dark.",
  made: { kind: "manual", builtin: null, home_row: null, library_row: null, kept_by: null, renamed: false, rule: null },
};
const topUnwatched = {
  id: "c2",
  title: "Top Unwatched",
  library: "l1",
  count: 0,
  for_whoever_is_looking: true,
  sort: "rule",
  made: {
    kind: "smart",
    builtin: null,
    home_row: 2,
    library_row: null,
    kept_by: "Library sync",
    renamed: false,
    rule: {
      version: 1,
      kind: "movie",
      match: { all: [{ field: "watch_state", op: "is", values: ["unwatched"] }] },
      sort: { by: "audience_rating", descending: true },
      limit: 20,
    },
  },
};

function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: movies }),
    ...routes,
  });
}

/** Moves `id` in `order` as the server does: right after `after`, or to `index`. */
function place<T extends { id: string }>(order: T[], id: string, body: unknown): T[] {
  const to = body as { after?: string; index?: number };
  const moved = order.find((e) => e.id === id)!;
  const rest = order.filter((e) => e.id !== id);
  const at = to.after !== undefined ? rest.findIndex((e) => e.id === to.after) + 1 : to.index!;
  rest.splice(at, 0, moved);
  return rest;
}

/** A page of `items` as the server gives one: `after` is the offset written as a string, `limit` 50 unless asked. */
function paged<T>(items: T[], url: URL, size = 50) {
  const from = Number(url.searchParams.get("after") ?? 0);
  const limit = Number(url.searchParams.get("limit") ?? size);
  const end = from + Math.min(limit, size);
  return { items: items.slice(from, end), ...(end < items.length ? { next: String(end) } : {}) };
}

function condition(field: string, op: string, values: Condition["values"]): Condition {
  return { ...newCondition(field), op, values };
}

test("a rule reads as a lead and a line for each condition, the viewer's as the viewer", () => {
  const rule = newRule("movie");
  rule.limit = 20;
  const any: Group = {
    key: "g",
    any: true,
    items: [condition("genre", "is", ["Thriller", "Horror"]), condition("content_rating", "is", ["R"])],
  };
  rule.match.items = [any, condition("watch_state", "is", ["unwatched"])];
  const words = ruleWords(rule);
  expect(words.lead).toBe("The first 20 movies, newest added first, where:");
  expect(words.lines).toEqual([
    "genre is “Thriller” or “Horror” or content rating is “R”",
    "the person looking hasn’t watched it",
  ]);
  // The names the lines quote, for a page to cut where they're long.
  expect(words.named).toEqual(["Thriller", "Horror", "R", "unwatched"]);
  expect(ruleWords(newRule("show")).lead).toBe("All shows, newest added first.");
  const byRating = newRule("show");
  byRating.sort = "content_rating";
  byRating.descending = false;
  expect(ruleWords(byRating).lead).toBe("All shows, rated for the youngest first.");
});

test("a rule goes to the server and back as it was, and a refusal finds its row", () => {
  const json = {
    version: 1,
    kind: "movie",
    match: {
      all: [
        { field: "director", op: "is", values: ["Chris Nolan"] },
        { any: [{ field: "added", op: "in_last", values: [30], unit: "days" }] },
      ],
    },
    sort: { by: "title", descending: false },
    limit: 5,
  };
  const rule = readRule(json);
  const written = writeRule(rule);
  expect(written.json).toEqual(json);
  const inner = rule.match.items[1] as Group;
  expect(written.places.get("1.0")).toBe(inner.items[0]?.key);
  // Counting leaves out a condition with nothing chosen, and says where the rest went.
  rule.match.items.unshift(newCondition("genre"));
  const counting = writeRule(rule, true);
  expect((counting.json.match as { all: unknown[] }).all).toHaveLength(2);
  expect(counting.places.get("0")).toBe(rule.match.items[1]?.key);
});

test("a library's Collections tab is one grid, with its count and New collection for administrators", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [lateNight, topUnwatched] } }),
  });
  start("/libraries/l1/collections");
  const late = await screen.findByRole("link", { name: "Late Night 2 movies" });
  expect(late.getAttribute("href")).toBe("/collections/c1");
  const grid = late.closest("ul")!;
  expect(within(grid).getAllByRole("listitem")).toHaveLength(2);
  expect(within(grid).getByRole("link", { name: "Top Unwatched Smart · 0 movies" })).toBeTruthy();
  expect(screen.getByText("2 collections").getAttribute("role")).toBe("status");
  expect((screen.getByLabelText("Sort") as HTMLSelectElement).value).toBe("title");
  // A few: no search.
  expect(screen.queryByRole("searchbox", { name: "Find a collection in Movies" })).toBeNull();
  expect(screen.queryByText(/categor/i)).toBeNull();
  expect(screen.getByRole("link", { name: "New collection" }).getAttribute("href")).toBe(
    "/libraries/l1/collections/new",
  );
  const sections = screen.getByRole("navigation", { name: "Sections of Movies" });
  expect(within(sections).getByRole("link", { name: "Collections" }).getAttribute("aria-current")).toBe("page");
});

test.each(["/", "/libraries/l1/recommended"])("each View collection link in %s says which collection", async (path) => {
  const row = (collection: string, title: string) => ({
    kind: "collection",
    title,
    collection,
    library: "l1",
    items: [card(`w-${collection}`, "Heat")],
  });
  const home = () => ({ status: 200, body: { rows: [row("c1", "Late Night"), row("c2", "Top Unwatched")] } });
  signedIn({ "GET /api/v1/home": home, "GET /api/v1/libraries/l1/home": home });
  start(path);
  const link = await screen.findByRole("link", { name: "View collection Late Night" });
  expect(link.getAttribute("href")).toBe("/collections/c1");
  expect(link.textContent).toBe("View collection");
  screen.getByRole("link", { name: "View collection Top Unwatched" });
});

test("the Collections tab asks the server for the order chosen, and keeps it in the address", async () => {
  const asked: string[] = [];
  signedIn(
    {
      "GET /api/v1/libraries/l1/collections": (_, url) => {
        asked.push(url.search);
        const items =
          url.searchParams.get("sort") === "updated" ? [topUnwatched, lateNight] : [lateNight, topUnwatched];
        return { status: 200, body: { items: items.map((c) => ({ ...c, made: null })) } };
      },
    },
    member,
  );
  const user = userEvent.setup();
  start("/libraries/l1/collections");
  await screen.findByRole("link", { name: "Late Night 2 movies" });
  expect(screen.queryByRole("link", { name: "New collection" })).toBeNull();
  const sort = screen.getByLabelText("Sort");
  expect(
    within(sort)
      .getAllByRole("option")
      .map((o) => o.textContent),
  ).toEqual(["A to Z", "Recently added", "Recently updated"]);
  await user.selectOptions(sort, "updated");
  await waitFor(() =>
    expect(screen.getAllByRole("link", { name: /movies/ }).map((a) => a.textContent)).toEqual([
      "Top Unwatched 0 movies",
      "Late Night 2 movies",
    ]),
  );
  expect(asked).toEqual(["", "?sort=updated"]);
  expect(at.current).toBe("/libraries/l1/collections?sort=updated");
  // A to Z again leaves the address plain.
  await user.selectOptions(sort, "title");
  await waitFor(() => expect(at.current).toBe("/libraries/l1/collections"));
});

test("past a screenful the Collections tab offers a search, and says when nothing's called that", async () => {
  const many = Array.from({ length: 25 }, (_, i) => ({
    ...lateNight,
    id: `m${i}`,
    title: `Shelf ${String(i + 1).padStart(2, "0")}`,
  }));
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/libraries/l1/collections": (_, url) => {
      const q = url.searchParams.get("q") ?? "";
      if (q) asked.push(q);
      const items = q === "shelf 1" ? many.filter((c) => c.title.startsWith("Shelf 1")) : q ? [] : many;
      return { status: 200, body: { items } };
    },
  });
  // The pause that sends a search passes when it's told to: a busy computer could make one between two letters.
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  start("/libraries/l1/collections");
  const find = await screen.findByRole("searchbox", { name: "Find a collection in Movies" });
  expect(screen.getByText("25 collections").getAttribute("role")).toBe("status");
  await user.type(find, "shelf 1");
  // Asked once the typing stopped, not for each letter.
  expect(asked).toEqual([]);
  await act(() => vi.advanceTimersByTimeAsync(250));
  expect(await screen.findByText("10 found")).toBeTruthy();
  expect(screen.getAllByRole("listitem")).toHaveLength(10);
  expect(asked).toEqual(["shelf 1"]);
  expect(at.current).toBe("/libraries/l1/collections?q=shelf+1");
  await user.clear(find);
  await user.type(find, "zebra");
  expect(await screen.findByText("No collection’s name has “zebra” in it.")).toBeTruthy();
  expect(screen.queryByText("0 found")?.className).toContain("sr-only");
  await user.click(screen.getByRole("button", { name: "Clear the search" }));
  await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(25));
  // Back in the field, so the search can be typed again.
  await waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Find a collection in Movies" })),
  );
});

test("a search that fails says so, with Try again, rather than waiting forever", async () => {
  let fail = true;
  signedIn({
    "GET /api/v1/libraries/l1/collections": (_, url) =>
      url.searchParams.get("q")
        ? fail
          ? { status: 503, body: { code: "unavailable", message: "The catalog is busy." } }
          : { status: 200, body: { items: [lateNight] } }
        : { status: 200, body: { items: [lateNight, topUnwatched] } },
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections?q=late");
  expect(await screen.findByText("The catalog is busy.")).toBeTruthy();
  expect(screen.queryByRole("list")).toBeNull();
  fail = false;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("link", { name: "Late Night 2 movies" })).toBeTruthy();
  expect(screen.getByText("1 found")).toBeTruthy();
  await waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Find a collection in Movies" })),
  );
});

test("an order that fails to load keeps Sort, so A to Z can be chosen again", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/collections": (_, url) =>
      url.searchParams.get("sort")
        ? { status: 503, body: { code: "unavailable", message: "The catalog is busy." } }
        : { status: 200, body: { items: [lateNight] } },
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections?sort=updated");
  expect(await screen.findByText("The catalog is busy.")).toBeTruthy();
  await user.selectOptions(screen.getByLabelText("Sort"), "title");
  expect(await screen.findByRole("link", { name: "Late Night 2 movies" })).toBeTruthy();
});

test("a member's empty Collections tab names who makes them, with no New collection", async () => {
  signedIn(
    {
      "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    },
    { ...member, server: { owner: "Simon" } },
  );
  start("/libraries/l1/collections");
  expect(await screen.findByText("No collections here yet")).toBeTruthy();
  expect(screen.getByText("Simon, who runs this server, makes them.")).toBeTruthy();
  expect(screen.queryByRole("link", { name: "New collection" })).toBeNull();
});

test("a collection made for whoever is looking tells a watcher so, and when they've seen it all", async () => {
  signedIn(
    {
      "GET /api/v1/collections/c2": () => ({ status: 200, body: { ...topUnwatched, made: null } }),
      "GET /api/v1/collections/c2/works": () => ({ status: 200, body: { items: [], total: 0 } }),
    },
    member,
  );
  start("/collections/c2");
  expect(await screen.findByText("Made for whoever is looking: it leaves out what you’ve watched.")).toBeTruthy();
  expect(await screen.findByText("You’ve watched everything in Top Unwatched")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Browse Movies" }).getAttribute("href")).toBe("/libraries/l1");
  expect(screen.queryByRole("button", { name: "More" })).toBeNull();
  expect(screen.queryByText(/the person looking/)).toBeNull();
});

test("an administrator reads how a smart collection is kept, and pins it to the library's home with Undo", async () => {
  let libraryRow: number | null = null;
  const sent = signedIn({
    "GET /api/v1/collections/c2": () => ({
      status: 200,
      body: { ...topUnwatched, made: { ...topUnwatched.made, library_row: libraryRow } },
    }),
    "GET /api/v1/collections/c2/works": () => ({ status: 200, body: { items: [card("w1", "Tenet")], total: 1 } }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [lateNight, topUnwatched] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "PATCH /api/v1/collections/c2": (body) => {
      const on = (body as { on_library_home?: boolean }).on_library_home;
      libraryRow = on ? 1 : null;
      return { status: 200, body: { ...topUnwatched, made: { ...topUnwatched.made, library_row: libraryRow } } };
    },
  });
  const user = userEvent.setup();
  start("/collections/c2");
  expect(await screen.findByText("Different for each person")).toBeTruthy();
  expect(screen.getByText("The first 20 movies, best rated by audiences first, where:")).toBeTruthy();
  expect(screen.getByText("the person looking hasn’t watched it")).toBeTruthy();
  expect(screen.getByText("Kept by Library sync")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "More" }));
  const menu = await screen.findByRole("dialog", { name: "More for Top Unwatched" });
  expect(within(menu).getByText("Library sync puts it back at its next run")).toBeTruthy();
  // Each row a toggle, in a group named for what they show it as.
  const rows = within(menu).getByRole("group", { name: "Show as a row on" });
  expect(within(rows).getByRole("button", { name: /^Home/ }).getAttribute("aria-pressed")).toBe("true");
  await waitFor(() => expect(within(menu).getByText("Row 2 of 2, for everyone")).toBeTruthy());
  await user.click(within(rows).getByRole("button", { name: /^Movies home/ }));
  expect(await screen.findByText("Now row 1 on Movies home.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Arrange the rows" }).getAttribute("href")).toBe("/libraries/l1/rows");
  await user.click(screen.getByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Put back as it was.")).toBeTruthy();
  expect(sent.filter((s) => s.route === "PATCH /api/v1/collections/c2").map((s) => s.body)).toEqual([
    { on_library_home: true },
    { on_library_home: false },
  ]);
});

test("an administrator chooses a collection's artwork from More: a film's poster and no backdrop", async () => {
  let shown = { ...lateNight, poster: null as unknown, backdrop: null as unknown };
  const picture = (address: string) => ({ address, hash: address, width: 600, height: 900 });
  const sent = signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: shown }),
    "GET /api/v1/collections/c1/works": () => ({ status: 200, body: { items: [card("w1", "Tenet")], total: 1 } }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/collections/c1/artwork": () => ({
      status: 200,
      body: {
        poster: {
          chosen: "automatic",
          automatic: picture("/api/v1/collections/c1/artwork/poster?v=k"),
          works: [{ work: "w1", title: "Tenet", picture: picture("/api/v1/works/w1/artwork/poster?v=p") }],
        },
        backdrop: { chosen: "automatic", works: [] },
      },
    }),
    "PATCH /api/v1/collections/c1/artwork": () => {
      shown = { ...shown, poster: picture("/api/v1/works/w1/artwork/poster?v=p") };
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start("/collections/c1");
  // Nothing to show yet: the missing art with the film's icon.
  await screen.findByRole("heading", { level: 1, name: "Late Night" });
  expect(document.querySelector(".cl-head .missing-art .missing-icon")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("button", { name: /^Choose artwork/ }));
  const dialog = await screen.findByRole("dialog", { name: "Choose artwork" });
  const automatic = await within(dialog).findByRole("radio", { name: /^Automatic/ });
  expect((automatic as HTMLInputElement).checked).toBe(true);
  expect(within(dialog).getByRole("button", { name: "Save" }).getAttribute("aria-disabled")).toBe("true");
  await user.click(within(dialog).getByRole("radio", { name: "Tenet, Its film’s poster" }));
  await user.click(within(dialog).getByRole("tab", { name: "Backdrop" }));
  await user.click(within(dialog).getByRole("radio", { name: "None, The plain head" }));
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(await screen.findByText("Saved. The new poster shows now. The page shows no backdrop.")).toBeTruthy();
  expect(sent.find((s) => s.route === "PATCH /api/v1/collections/c1/artwork")?.body).toEqual({
    poster: { kind: "work", work: "w1" },
    backdrop: { kind: "none" },
  });
  expect(screen.queryByRole("dialog", { name: "Choose artwork" })).toBeNull();
});

test("in the editor, a choice handed back by Use these can be taken back", async () => {
  const picture = (address: string) => ({ address, hash: address, width: 600, height: 900 });
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/collections/c1": () => ({ status: 200, body: lateNight }),
    "GET /api/v1/collections/c1/works": () => ({ status: 200, body: { items: [card("w1", "Tenet")], total: 1 } }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
    "GET /api/v1/collections/c1/artwork": () => ({
      status: 200,
      body: {
        poster: {
          chosen: "automatic",
          automatic: picture("/api/v1/collections/c1/artwork/poster?v=k"),
          works: [{ work: "w1", title: "Tenet", picture: picture("/api/v1/works/w1/artwork/poster?v=p") }],
        },
        backdrop: { chosen: "automatic", works: [] },
      },
    }),
  });
  const user = userEvent.setup();
  start("/collections/c1/edit");
  const choose = async () => {
    await user.click(await screen.findByRole("button", { name: /^Choose artwork/ }));
    return screen.findByRole("dialog", { name: "Choose artwork" });
  };
  let dialog = await choose();
  await user.click(await within(dialog).findByRole("radio", { name: "Tenet, Its film’s poster" }));
  await user.click(within(dialog).getByRole("button", { name: "Use these" }));
  expect(await screen.findByText("Changes when you save.")).toBeTruthy();
  // Opened on that choice, it's untouched until something else is picked.
  dialog = await choose();
  const use = within(dialog).getByRole("button", { name: "Use these" });
  expect(use.getAttribute("aria-disabled")).toBe("true");
  await user.click(await within(dialog).findByRole("radio", { name: /^Automatic/ }));
  expect(use.getAttribute("aria-disabled")).toBe("false");
  await user.click(use);
  await waitFor(() => expect(screen.queryByText("Changes when you save.")).toBeNull());
});

test.each([
  ["collection", "/collections/c1", lateNight],
  ["playlist", "/playlists/p1", { id: "p1", title: "Late Night", count: 1, covers: [], smart: false }],
])("a %s being edited keeps what's typed when works changed, and it's read again and fails", async (_, path, info) => {
  const stream = events();
  let broken = false;
  const sent = signedIn({
    [`GET /api/v1${path}`]: () =>
      broken
        ? { status: 400, body: { code: "invalid", message: "It couldn't be read." } }
        : { status: 200, body: info },
  });
  const { client } = start(`${path}/edit`);
  const name = await screen.findByLabelText<HTMLInputElement>("Name");
  await userEvent.type(name, " Films");
  await settled(client);
  broken = true;
  sent.length = 0;
  stream.send("works_changed", { libraries: ["l1"], library: "l1" });
  await settled(client);
  expect(sent.some((s) => s.route === `GET /api/v1${path}`)).toBe(true);
  expect(screen.getByLabelText<HTMLInputElement>("Name").value).toBe("Late Night Films");
});

test("an empty collection's cover is the missing art alone", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({
      status: 200,
      body: { items: [{ ...lateNight, count: 0, poster: null }] },
    }),
  });
  start("/libraries/l1/collections");
  const card = await screen.findByRole("link", { name: "Late Night 0 movies" });
  expect(card.querySelector(".missing-art")).toBeTruthy();
  expect(card.querySelector(".missing-icon")).toBeNull();
  expect(card.querySelector("img")).toBeNull();
});

test("the editor checks a condition left empty on its row, and marks the row the server refuses", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [lateNight] } }),
    "GET /api/v1/libraries/l1/genres": () => ({ status: 200, body: { items: ["Thriller"] } }),
    "POST /api/v1/rules/count": () => ({
      status: 200,
      body: { total: 7, items: [card("w1", "Tenet")], for_whoever_is_looking: false },
    }),
    "POST /api/v1/libraries/l1/collections": () => ({
      status: 422,
      body: {
        code: "rule_refused",
        message: "No director named “Chris Nolan” is in Movies.",
        details: { condition: [0], part: "values", suggestion: "Christopher Nolan" },
      },
    }),
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections/new");
  expect(await screen.findByRole("heading", { name: "New collection in Movies" })).toBeTruthy();
  await user.type(screen.getByLabelText("Name"), "Nolan");
  await user.click(screen.getByRole("button", { name: "Add a condition" }));
  await user.click(screen.getByRole("button", { name: "Make the collection" }));
  expect(await screen.findByText("Choose a genre, or remove this condition.")).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/libraries/l1/collections")).toBe(false);
  // A director named, then refused by the server: the notice at the rule's head and the row both say it.
  await user.selectOptions(screen.getByLabelText("Field"), "director");
  const value = screen.getByLabelText("Director");
  await user.type(value, "Chris Nolan{Enter}");
  await user.click(screen.getByRole("button", { name: "Make the collection" }));
  expect(await screen.findAllByText("No director named “Chris Nolan” is in Movies.")).toHaveLength(2);
  expect(screen.getByRole("link", { name: "Director, condition 1" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Use Christopher Nolan" }));
  await waitFor(() => expect(screen.queryAllByText("No director named “Chris Nolan” is in Movies.")).toHaveLength(0));
  expect(screen.getAllByText(/“Christopher Nolan”/, { selector: "li" }).length).toBeGreaterThan(0);
});

test("a list another rule uses, refused as it's made smart, says what uses it at the rule's head", async () => {
  const message =
    "A smart rule can't use a smart collection, and this one is used by “Best”. Make a new smart collection instead.";
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/collections/c2": () => ({
      status: 200,
      body: { ...topUnwatched, made: { ...topUnwatched.made, kind: "manual", rule: null, kept_by: null } },
    }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
    "PATCH /api/v1/collections/c2": () => ({
      status: 422,
      body: { code: "invalid", message, details: { condition: [], part: "rule" } },
    }),
  });
  const user = userEvent.setup();
  start("/collections/c2/edit");
  await user.click(await screen.findByRole("radio", { name: "Whatever a rule finds" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  const said = await screen.findByText(message);
  expect(said.closest("[role=alert]")).toBeTruthy();
  // Of the rule as a whole: no condition is marked for it.
  expect(screen.getAllByText(message)).toHaveLength(1);
});

test("the editor's preview counts the rule for the person asking", async () => {
  const counted: unknown[] = [];
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": (body) => {
      counted.push(body);
      return { status: 200, body: { total: 12, items: [card("w1", "Tenet")], for_whoever_is_looking: false } };
    },
  });
  start("/libraries/l1/collections/new");
  const aside = await screen.findByRole("complementary", { name: "What the rule finds" });
  await waitFor(() => expect(within(aside).getByText("12")).toBeTruthy());
  expect(within(aside).getByText("movies for Sam")).toBeTruthy();
  expect(counted[0]).toMatchObject({ library: "l1", rule: { version: 1, kind: "movie" } });
});

test("the editor of a collection a tool keeps says the tool puts it back", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/collections/c2": () => ({ status: 200, body: topUnwatched }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
  });
  start("/collections/c2/edit");
  expect(await screen.findByText("Library sync puts it back at its next run")).toBeTruthy();
});

test("the editor has no Category, and makes a collection of chosen titles", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/libraries/l1/collections": () => ({ status: 200, body: { ...lateNight, id: "c9", title: "Picks" } }),
    "GET /api/v1/collections/c9": () => ({ status: 200, body: { ...lateNight, id: "c9", title: "Picks" } }),
    "GET /api/v1/collections/c9/works": () => ({ status: 200, body: { items: [], total: 0 } }),
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections/new");
  await user.type(await screen.findByLabelText("Name"), "Picks");
  expect(screen.queryByLabelText("Category")).toBeNull();
  await user.click(screen.getByRole("radio", { name: "Titles you choose" }));
  await user.click(screen.getByRole("button", { name: "Make the collection" }));
  await waitFor(() => expect(at.current).toBe("/collections/c9"));
  const made = sent.find((s) => s.route === "POST /api/v1/libraries/l1/collections");
  expect(made?.body).toEqual({ title: "Picks", works: [], on_home: false, on_library_home: false });
});

test("leaving the editor with changes asks first; Cancel and an untouched editor don't", async () => {
  signedIn({
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  const user = userEvent.setup();
  start("/playlists/new");
  const nav = within(await screen.findByRole("navigation", { name: "Main navigation" }));
  await user.type(await screen.findByLabelText("Name"), "Picks");
  await user.click(nav.getByRole("link", { name: "Home" }));
  const dialog = await screen.findByRole("dialog", { name: "Leave without saving?" });
  expect(within(dialog).getByText("The new playlist isn’t made yet.")).toBeTruthy();
  expect(at.current).toBe("/playlists/new");
  // Cancel, which has focus, stays with the changes.
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog", { name: "Leave without saving?" })).toBeNull();
  expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Picks");
  await user.click(nav.getByRole("link", { name: "Home" }));
  await user.click(
    within(await screen.findByRole("dialog", { name: "Leave without saving?" })).getByRole("button", {
      name: "Leave without saving",
    }),
  );
  await waitFor(() => expect(at.current).toBe("/"));

  // Searching from the top bar asks too; staying keeps the field as it was.
  cleanup();
  start("/playlists/new");
  await user.type(await screen.findByLabelText("Name"), "Picks");
  const search = screen.getByRole("searchbox", { name: "Search" });
  await user.type(search, "h");
  await user.click(
    within(await screen.findByRole("dialog", { name: "Leave without saving?" })).getByRole("button", {
      name: "Cancel",
    }),
  );
  expect(at.current).toBe("/playlists/new");
  expect((search as HTMLInputElement).value).toBe("");

  // The editor's own Cancel says what it does: no question.
  cleanup();
  start("/playlists/new");
  await user.type(await screen.findByLabelText("Name"), "Picks");
  await user.click(screen.getAllByRole("link", { name: "Cancel" })[0]!);
  await waitFor(() => expect(at.current).toBe("/playlists"));
  expect(screen.queryByRole("dialog", { name: "Leave without saving?" })).toBeNull();

  // Nothing changed: nothing to ask.
  cleanup();
  start("/playlists/new");
  await screen.findByLabelText("Name");
  await user.click(
    within(await screen.findByRole("navigation", { name: "Main navigation" })).getByRole("link", { name: "Home" }),
  );
  await waitFor(() => expect(at.current).toBe("/"));
});

test("switching profile from the editor with changes asks first, before a PIN, and starts the next profile's afresh", async () => {
  let now = "p";
  const who = [
    { id: "p", name: "Sam" },
    { id: "k", name: "Kids" },
    { id: "r", name: "Robin" },
  ];
  const watching = () => ({ ...me, profile: { ...me.profile, ...who.find((w) => w.id === now) } });
  const sent = signedIn({
    "GET /api/v1/me": () => ({ status: 200, body: watching() }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: who.map((w) => ({ ...w, main: w.id === "p", current: w.id === now, pin_needed: w.id === "r" })),
    }),
    "POST /api/v1/auth/switch": (body) => {
      const { profile, pin } = body as { profile: string; pin: string | null };
      if (profile === "r" && pin !== "1234") return { status: 422, body: { code: "wrong_pin", message: "Wrong." } };
      now = profile;
      return { status: 200, body: watching() };
    },
  });
  const switches = () => sent.filter((s) => s.route === "POST /api/v1/auth/switch").length;
  const user = userEvent.setup();
  const { client } = start("/playlists/new");
  const question = () => screen.queryByRole("dialog", { name: "Leave without saving?" });
  const answer = async (name: string) => {
    const dialog = await screen.findByRole("dialog", { name: "Leave without saving?" });
    expect(within(dialog).getByText("The new playlist isn’t made yet.")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name }));
    await waitFor(() => expect(question()).toBeNull());
  };
  const name = async () => (await screen.findByLabelText("Name")) as HTMLInputElement;
  const inMenu = async (label: string) =>
    within(await screen.findByRole("dialog", { name: "User menu" })).findByRole("button", { name: label });
  await user.type(await name(), "Picks");
  await user.click(screen.getByRole("button", { name: "User menu for Sam" }));

  // Staying, by Cancel or Escape: the menu is as it was, with focus on the profile.
  await user.click(await inMenu("Switch to Kids"));
  await answer("Cancel");
  await waitFor(async () => expect(document.activeElement).toBe(await inMenu("Switch to Kids")));
  await user.click(await inMenu("Switch to Kids"));
  const dialog = await screen.findByRole("dialog", { name: "Leave without saving?" });
  // The key is the question's: the menu under it leaves it to the browser, which cancels.
  expect(fireEvent.keyDown(document.activeElement!, { key: "Escape" })).toBe(true);
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  await waitFor(async () => expect(document.activeElement).toBe(await inMenu("Switch to Kids")));
  expect(question()).toBeNull();
  expect(switches()).toBe(0);
  expect((await name()).value).toBe("Picks");

  // A profile with a PIN: asked before the PIN, and once.
  await user.click(await inMenu("Switch to Robin, asks for a PIN"));
  expect(screen.queryByLabelText(/PIN/, { selector: "input" })).toBeNull();
  await answer("Leave without saving");
  const pin = await screen.findByLabelText(/PIN/, { selector: "input" });
  await waitFor(() => expect(document.activeElement).toBe(pin));
  expect((await name()).value).toBe("Picks");
  await user.keyboard("1234{Enter}");
  await screen.findByRole("button", { name: "User menu for Robin" });
  expect(question()).toBeNull();
  await settled(client);
  // On the same page, with nothing of what Sam typed.
  expect(at.current).toBe("/playlists/new");
  expect((await name()).value).toBe("");

  // Nothing changed: nothing to ask.
  await user.click(screen.getByRole("button", { name: "User menu for Robin" }));
  await user.click(await inMenu("Switch to Kids"));
  await screen.findByRole("button", { name: "User menu for Kids" });
  expect(question()).toBeNull();
  expect(switches()).toBe(2);
});

test("a phone's bell asks before it leaves the editor's changes", async () => {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === PHONE,
    addEventListener: () => {},
    removeEventListener: () => {},
  }));
  signedIn({ "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }) });
  const user = userEvent.setup();
  start("/playlists/new");
  await user.type(await screen.findByLabelText("Name"), "Picks");
  const bell = screen.getByRole("button", { name: /^Notifications/ });
  await user.click(bell);
  const question = await screen.findByRole("dialog", { name: "Leave without saving?" });
  expect(at.current).toBe("/playlists/new");
  await user.click(within(question).getByRole("button", { name: "Cancel" }));
  expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Picks");
  await user.click(bell);
  await user.click(await screen.findByRole("button", { name: "Leave without saving" }));
  await waitFor(() => expect(at.current).toBe("/notifications"));
});

test("a press on a link outside an open menu only closes the menu: the editor asks nothing", async () => {
  signedIn({ "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }) });
  const user = userEvent.setup();
  start("/playlists/new");
  const home = within(await screen.findByRole("navigation", { name: "Main navigation" })).getByRole("link", {
    name: "Home",
  });
  await user.type(await screen.findByLabelText("Name"), "Picks");
  await user.click(screen.getByRole("button", { name: "User menu for Sam" }));
  await screen.findByRole("dialog", { name: "User menu" });
  await user.click(home);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(at.current).toBe("/playlists/new");
  // The next press is the link's.
  await user.click(home);
  expect(await screen.findByRole("dialog", { name: "Leave without saving?" })).toBeTruthy();
});

test("a member's smart playlist has no Label field", async () => {
  signedIn(
    {
      "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
      "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
    },
    member,
  );
  const user = userEvent.setup();
  start("/playlists/new");
  await user.click(await screen.findByRole("radio", { name: "Whatever a rule finds" }));
  await user.click(screen.getByRole("button", { name: "Add a condition" }));
  const field = screen.getByLabelText("Field");
  expect(within(field).queryByRole("option", { name: "Label" })).toBeNull();
  expect(within(field).getByRole("option", { name: "Genre" })).toBeTruthy();
});

test("an episode's release date is offered for rules finding shows only", async () => {
  signedIn({
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
  });
  const user = userEvent.setup();
  start("/playlists/new");
  await user.click(await screen.findByRole("radio", { name: "Whatever a rule finds" }));
  await user.click(screen.getByRole("button", { name: "Add a condition" }));
  const fields = () => within(screen.getByLabelText("Field"));
  const sorts = () => within(screen.getByLabelText("In order of"));
  for (const name of ["Any episode’s release date", "Latest episode’s release date"])
    expect(fields().queryByRole("option", { name })).toBeNull();
  expect(sorts().queryByRole("option", { name: "Newest episode first" })).toBeNull();
  await user.selectOptions(screen.getByLabelText("It lists"), "show");
  for (const name of ["Any episode’s release date", "Latest episode’s release date"])
    expect(fields().getByRole("option", { name })).toBeTruthy();
  // The order goes with the kind: only shows have a latest episode.
  await user.selectOptions(screen.getByLabelText("In order of"), "Longest without a new episode first");
  await user.selectOptions(screen.getByLabelText("It lists"), "movie");
  expect(sorts().queryByRole("option", { name: "Newest episode first" })).toBeNull();
  expect(sorts().getByRole<HTMLOptionElement>("option", { name: "Newest released first" }).selected).toBe(true);
});

const libraryId = "01a1ee56-5e00-7624-9d0b-14e781d8909d";
const vaultId = "01a1ee56-5e00-7624-9d0b-14e781d8909e";
/** As the server keeps an id in a rule. */
const kept = (id: string) => id.replaceAll("-", "");

test("a playlist's rule can name the libraries its profile sees that hold what it lists", async () => {
  const counted: unknown[] = [];
  signedIn({
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: {
        items: [
          { id: libraryId, name: "Movies", kind: "movies" },
          { id: "l3", name: "Shows", kind: "shows" },
        ],
      },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": (body) => {
      counted.push(body);
      return { status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } };
    },
  });
  const user = userEvent.setup();
  start("/playlists/new");
  await user.click(await screen.findByRole("radio", { name: "Whatever a rule finds" }));
  await user.click(screen.getByRole("button", { name: "Add a condition" }));
  await user.selectOptions(screen.getByLabelText("Field"), "Library");
  const choose = screen.getByRole("combobox", { name: /^Library/ });
  expect(within(choose).getByRole("option", { name: "Movies" })).toBeTruthy();
  expect(within(choose).queryByRole("option", { name: "Shows" })).toBeNull();
  await user.selectOptions(choose, "Movies");
  expect((await screen.findAllByText("library is “Movies”")).length).toBeGreaterThan(0);
  await waitFor(() =>
    expect(counted.at(-1)).toMatchObject({
      rule: { match: { all: [{ field: "library", op: "is", values: [libraryId] }] } },
    }),
  );
});

test("a collection's rule has no Library field", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections/new");
  await user.click(await screen.findByRole("radio", { name: "Whatever a rule finds" }));
  await user.click(screen.getByRole("button", { name: "Add a condition" }));
  const field = within(screen.getByLabelText("Field"));
  expect(field.getByRole("option", { name: "Genre" })).toBeTruthy();
  expect(field.queryByRole("option", { name: "Library" })).toBeNull();
});

test("a playlist's rule names its library, and one that isn't here without its id", async () => {
  const rule = {
    version: 1,
    kind: "movie",
    match: { all: [{ field: "library", op: "is", values: [kept(libraryId), kept(vaultId)] }] },
    sort: { by: "title", descending: false },
  };
  const playlist = { id: "p1", title: "Vault", count: 0, covers: [], smart: true, rule, created: 1, updated: 1 };
  signedIn({
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: libraryId, name: "Movies", kind: "movies" }] },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [playlist] } }),
    "GET /api/v1/playlists/p1": () => ({ status: 200, body: playlist }),
    "GET /api/v1/playlists/p1/entries": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
  });
  start("/playlists/p1");
  expect(await screen.findByText("library is “Movies” or one that isn’t here")).toBeTruthy();
  cleanup();
  start("/playlists/p1/edit");
  expect(await screen.findByRole("button", { name: "Remove A library that isn’t here" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Remove Movies" })).toBeTruthy();
  expect(document.body.textContent).not.toContain(kept(vaultId).slice(0, 12));
});

test("a label keeps its name while the libraries are still being read", () => {
  const rule = newRule("movie");
  rule.match.items = [condition("label", "is", ["Date night"]), condition("library", "is", [libraryId])];
  expect(ruleWords(rule, libraryNames(undefined)).named).toEqual(["Date night", "…"]);
  expect(ruleWords(rule, libraryNames([])).named).toEqual(["Date night"]);
});

test("a show's latest episode reads in words", () => {
  const rule = newRule("show");
  rule.sort = "latest_episode";
  const quiet = { ...condition("latest_episode", "not_in_last", [2]), unit: "years" };
  rule.match.items = [quiet];
  expect(ruleWords(rule)).toMatchObject({
    lead: "All shows, newest episode first, where:",
    lines: ["the latest episode’s release date isn’t in the last 2 years"],
  });
});

test("Playlists lists the profile's own and how long each runs, and says what a playlist is with none", async () => {
  const row = (id: string, title: string, count: number, rest: object) => {
    return { id, title, count, covers: [], smart: false, created: 1, updated: 1, ...rest };
  };
  signedIn({
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: {
        items: [
          row("p1", "Family Night", 5, { runtime_minutes: 428 }),
          row("p2", "Later", 0, {}),
          row("p3", "One Show", 1, {}),
          row("p4", "Short ones", 3, { smart: true, runtime_minutes: 45 }),
        ],
      },
    }),
  });
  start("/playlists");
  expect(await screen.findByRole("link", { name: "Family Night 5 titles · 7 hr 8 min" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Later 0 titles" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "One Show 1 title" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Short ones Updates itself · 3 titles · 45 min" })).toBeTruthy();
  cleanup();
  signedIn({ "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }) });
  start("/playlists");
  expect(await screen.findByText("No playlists yet")).toBeTruthy();
  expect(screen.getByRole("link", { name: "New playlist" }).getAttribute("href")).toBe("/playlists/new");
});

test("a playlist's row not moved, with no connection, isn't said to be, and can be pressed again; nor does Play say there's nothing", async () => {
  const show = { ...card("w1", "Slow Horses"), kind: "show", seasons: 5 };
  signedIn({
    "GET /api/v1/playlists/p1": () => ({
      status: 200,
      body: { id: "p1", title: "Family Night", count: 2, covers: [], smart: false, created: 1, updated: 1 },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/playlists/p1/entries": () => ({
      status: 200,
      body: {
        items: [
          { id: "e1", work: show },
          { id: "e2", work: { ...card("w2", "Dune"), kind: "show", seasons: 1 } },
        ],
      },
    }),
  });
  const user = userEvent.setup();
  const { client } = start("/playlists/p1");
  const down = await screen.findByRole("button", { name: "Move Slow Horses down" });
  await settled(client);
  const { back } = noConnection(client);
  for (let pressed = 0; pressed < 2; pressed++) {
    await user.click(down);
    expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
    // It goes as something else is pressed, so the next is said afresh.
    await user.click(screen.getByRole("button", { name: "Play" }));
    expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  }
  expect(screen.queryByText(/^Moved to/)).toBeNull();
  expect(screen.queryByText("Nothing here can be played right now.")).toBeNull();
  await back();
});

test("a playlist's rows move and come out with Undo, and say where they went", async () => {
  let order = [
    { id: "e1", work: card("w1", "Tenet") },
    { id: "e2", work: card("w2", "Dune") },
    { id: "e3", work: { ...card("w3", "Slow Horses"), kind: "show", seasons: 5 } },
  ];
  const sent = signedIn({
    "GET /api/v1/playlists/p1": () => ({
      status: 200,
      body: { id: "p1", title: "Family Night", count: order.length, covers: [], smart: false, created: 1, updated: 1 },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/playlists/p1/entries": () => ({ status: 200, body: { items: order } }),
    "PUT /api/v1/playlists/p1/entries/e1/position": (body) => {
      order = place(order, "e1", body);
      return { status: 200, body: { items: order } };
    },
    "DELETE /api/v1/playlists/p1/entries/e2": () => {
      order = order.filter((e) => e.id !== "e2");
      return { status: 200, body: { items: order } };
    },
    "POST /api/v1/playlists/p1/entries": () => {
      const added = { id: "e4", work: card("w2", "Dune") };
      order = [added, ...order];
      return { status: 200, body: { items: [added] } };
    },
  });
  const user = userEvent.setup();
  start("/playlists/p1");
  expect(await screen.findByText("Your playlist · 3 titles")).toBeTruthy();
  const list = await screen.findByRole("list", { name: "Titles in Family Night" });
  expect(within(list).getByText("2020 · 5 seasons")).toBeTruthy();
  expect(within(list).getByRole("button", { name: "Move Tenet up" }).getAttribute("aria-disabled")).toBe("true");
  await user.click(within(list).getByRole("button", { name: "Move Tenet down" }));
  await waitFor(() => expect(screen.getByText("Moved to 2 of 3.")).toBeTruthy());
  expect(sent.find((s) => s.route === "PUT /api/v1/playlists/p1/entries/e1/position")?.body).toEqual({ after: "e2" });
  await user.click(screen.getByRole("button", { name: "Remove Dune" }));
  expect(await screen.findByText("Took Dune out of Family Night.")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/playlists/p1/entries")).toBe(true));
  // Dune was first, so it goes back first, whatever isn't loaded.
  expect(sent.find((s) => s.route === "POST /api/v1/playlists/p1/entries")?.body).toEqual({ works: ["w2"], at: 0 });
  expect(await screen.findByText("Put Dune back.")).toBeTruthy();
  expect(sent.some((s) => s.route === "PUT /api/v1/playlists/p1/entries/e4/position")).toBe(false);
});

test("a playlist's row for a file with two episodes names both", async () => {
  const episode = { show: "s1", show_title: "Harbor Lights", season: 1, number: 1 };
  signedIn({
    "GET /api/v1/playlists/p1": () => ({
      status: 200,
      body: { id: "p1", title: "Tonight", count: 2, covers: [], smart: false, created: 1, updated: 1 },
    }),
    "GET /api/v1/playlists/p1/entries": () => ({
      status: 200,
      body: {
        items: [
          { id: "e1", work: { ...card("w1", "Pilot"), kind: "episode", episode: { ...episode, also_numbers: [2] } } },
          { id: "e2", work: { ...card("w2", "The Tide"), kind: "episode", episode: { ...episode, number: 3 } } },
        ],
      },
    }),
  });
  start("/playlists/p1");
  expect(await screen.findByText("Harbor Lights · S1 E1–2")).toBeTruthy();
  expect(screen.getByText("Harbor Lights · S1 E3")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Remove Pilot, Harbor Lights · S1 E1–2" })).toBeTruthy();
});

test("deleting a playlist asks first: Cancel goes back to More, a refusal is said, and Delete goes", async () => {
  let refuse = true;
  const sent = signedIn({
    "GET /api/v1/playlists/p1": () => ({
      status: 200,
      body: { id: "p1", title: "Family Night", count: 0, covers: [], smart: false, created: 1, updated: 1 },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/playlists/p1/entries": () => ({ status: 200, body: { items: [] } }),
    "DELETE /api/v1/playlists/p1": () =>
      refuse ? { status: 500, body: { code: "internal", message: "The playlist wasn't deleted." } } : { status: 204 },
  });
  const user = userEvent.setup();
  start("/playlists/p1");
  const more = await screen.findByRole("button", { name: "More" });
  await user.click(more);
  await user.click(screen.getByRole("button", { name: "Delete the playlist" }));
  const ask = await screen.findByRole("dialog", { name: "Delete Family Night?" });
  expect(ask.getAttribute("aria-describedby")).toBeTruthy();
  expect(document.getElementById(ask.getAttribute("aria-describedby")!)?.textContent).toBe(
    "The titles stay where they are; only the playlist goes.",
  );
  expect(document.activeElement).toBe(within(ask).getByRole("button", { name: "Cancel" }));
  await user.click(within(ask).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Delete Family Night?" })).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(more));

  await user.click(more);
  await user.click(screen.getByRole("button", { name: "Delete the playlist" }));
  const again = await screen.findByRole("dialog", { name: "Delete Family Night?" });
  await user.click(within(again).getByRole("button", { name: "Delete the playlist" }));
  expect(await within(again).findByText("The playlist wasn't deleted.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(within(again).getByRole("button", { name: "Cancel" })));

  refuse = false;
  await user.click(within(again).getByRole("button", { name: "Delete the playlist" }));
  await waitFor(() => expect(at.current).toBe("/playlists"));
  expect(sent.filter((s) => s.route === "DELETE /api/v1/playlists/p1")).toHaveLength(2);
});

test("a smart playlist's rows are numbered, without Move or Remove, its rule above them", async () => {
  signedIn({
    "GET /api/v1/playlists/p2": () => ({
      status: 200,
      body: {
        id: "p2",
        title: "Short ones",
        count: 1,
        covers: [],
        smart: true,
        created: 1,
        updated: 1,
        rule: {
          version: 1,
          kind: "movie",
          match: { all: [{ field: "duration", op: "at_most", values: [90] }] },
          sort: { by: "title", descending: false },
        },
      },
    }),
    "GET /api/v1/playlists/p2/entries": () => ({
      status: 200,
      body: { items: [{ id: "w1", work: card("w1", "Tenet") }] },
    }),
  });
  start("/playlists/p2");
  expect(await screen.findByText("run time is at most 90 minutes")).toBeTruthy();
  await screen.findByRole("list", { name: "Titles in Short ones" });
  expect(screen.queryByRole("button", { name: /Move Tenet/ })).toBeNull();
  expect(screen.queryByRole("button", { name: /Remove Tenet/ })).toBeNull();
});

test("a poster's ⋯ opens its menu by keyboard, and adds to a playlist from there", async () => {
  let held: string[] = [];
  const sent = signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [{ kind: "recently_added", title: "Recently Added", library: "l1", items: [card("w1", "Tenet")] }],
      },
    }),
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: {
        items: [{ id: "p1", title: "Family Night", count: 5, covers: [], smart: false, created: 1, updated: 1 }],
      },
    }),
    "GET /api/v1/works/w1/playlists": () => ({ status: 200, body: { playlists: held } }),
    "POST /api/v1/playlists/p1/entries": () => {
      held = ["p1"];
      return { status: 200, body: { items: [{ id: "e6", work: card("w1", "Tenet") }] } };
    },
  });
  const user = userEvent.setup();
  start("/");
  const poster = await screen.findByRole("link", { name: /Tenet/ });
  expect(screen.getByRole("button", { name: "More for Tenet" }).tabIndex).toBe(-1);
  fireEvent.keyDown(poster, { key: "F10", shiftKey: true });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  expect(within(menu).getByRole("button", { name: "Add to My List" })).toBeTruthy();
  expect(within(menu).getByRole("button", { name: /Mark as watched/ })).toBeTruthy();
  await user.click(within(menu).getByRole("button", { name: /^Add to a playlist/ }));
  const picker = await screen.findByRole("dialog", { name: "Add Tenet to a playlist" });
  await user.click(await within(picker).findByRole("checkbox", { name: /Family Night/ }));
  expect(await within(picker).findByText("Added to Family Night, as number 6.")).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/playlists/p1/entries")?.body).toEqual({ works: ["w1"] });
});

test("a limited profile's card menu has no Mark as watched", async () => {
  signedIn(
    {
      "GET /api/v1/home": () => ({
        status: 200,
        body: {
          rows: [{ kind: "recently_added", title: "Recently Added", library: "l1", items: [card("w1", "Tenet")] }],
        },
      }),
    },
    member,
  );
  start("/");
  const poster = await screen.findByRole("link", { name: /Tenet/ });
  fireEvent.keyDown(poster, { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  expect(within(menu).queryByRole("button", { name: /Mark as watched/ })).toBeNull();
});

test("Home's rows are arranged in place: moved, taken off and added, each saved", async () => {
  let rows = [lateNight, topUnwatched];
  const sent = signedIn({
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: rows } }),
    "PUT /api/v1/rows/home": (body) => {
      const ids = (body as { collections: string[] }).collections;
      const all = [lateNight, topUnwatched, { ...lateNight, id: "c4", title: "Comfort" }];
      rows = ids.map((id) => all.find((c) => c.id === id)!);
      return { status: 200, body: { items: rows } };
    },
    "GET /api/v1/libraries/l1/collections": () => ({
      status: 200,
      body: { items: [lateNight, topUnwatched, { ...lateNight, id: "c4", title: "Comfort" }] },
    }),
  });
  const user = userEvent.setup();
  start("/rows/home");
  expect(await screen.findByRole("heading", { name: "Home’s rows" })).toBeTruthy();
  expect(await screen.findByText("Continue Watching")).toBeTruthy();
  // Each person's own rows, locked: Because you watched and Coming soon among them.
  const locked = [...document.querySelectorAll(".rows-row.is-locked strong")].map((row) => row.textContent);
  expect(locked).toEqual(["Continue Watching", "Because you watched", "Coming soon", "My List", "Live TV now"]);
  await user.click(await screen.findByRole("button", { name: "Move Top Unwatched up" }));
  await waitFor(() => expect(screen.getByText("Saved")).toBeTruthy());
  await user.click(screen.getByRole("button", { name: "Take Late Night off" }));
  await user.selectOptions(await screen.findByLabelText("Add a row"), "c4");
  await waitFor(() => expect(sent.filter((s) => s.route === "PUT /api/v1/rows/home")).toHaveLength(3));
  expect(sent.filter((s) => s.route === "PUT /api/v1/rows/home").map((s) => s.body)).toEqual([
    { collections: ["c2", "c1"] },
    { collections: ["c2"] },
    { collections: ["c2", "c4"] },
  ]);
});

test("a member can't reach the rows or the collection editor", async () => {
  signedIn({}, member);
  start("/rows/home");
  expect(await screen.findByText(/Nothing here/)).toBeTruthy();
});

test("a work's page adds it to a playlist from More, and lists the collections it's in", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...card("w1", "Tenet"),
        genres: [],
        library: movies,
        credits: [],
        ...noFacts,
        copies: [],
        rating: null,
      },
    }),
    "GET /api/v1/works/w1/collections": () => ({ status: 200, body: [lateNight] }),
    "GET /api/v1/works/w1/playlists": () => ({ status: 200, body: { playlists: ["p1", "p2"] } }),
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: {
        items: [
          { id: "p1", title: "Family Night", count: 5, covers: [], smart: false, created: 1, updated: 1 },
          { id: "p2", title: "Sundays", count: 2, covers: [], smart: false, created: 1, updated: 1 },
        ],
      },
    }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  expect(await screen.findByRole("heading", { name: "In a collection" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Late Night 2 movies" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "More" }));
  const menu = await screen.findByRole("dialog", { name: "More for Tenet" });
  expect(await within(menu).findByText("In Family Night and 1 more")).toBeTruthy();
  expect(within(menu).getByText("Everyone sees it")).toBeTruthy();
});

test("the Collections tab loads a page at a time, and a new order or search starts from the first", async () => {
  const many = Array.from({ length: 30 }, (_, i) => ({
    ...lateNight,
    id: `m${i}`,
    title: `Shelf ${String(i + 1).padStart(2, "0")}`,
  }));
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/libraries/l1/collections": (_, url) => {
      asked.push(url.search);
      const q = url.searchParams.get("q") ?? "";
      return { status: 200, body: paged(q ? many.filter((c) => c.title.includes("2")) : many, url, 20) };
    },
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections");
  await screen.findByRole("link", { name: "Shelf 20 2 movies" });
  expect(screen.queryByRole("link", { name: "Shelf 21 2 movies" })).toBeNull();
  // The server doesn't count them: no count until the whole list is in.
  expect(screen.queryByText(/collections$/)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByRole("link", { name: "Shelf 30 2 movies" })).toBeTruthy();
  expect(screen.getByText("30 collections")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  expect(asked).toEqual(["", "?after=20"]);
  await user.selectOptions(screen.getByLabelText("Sort"), "added");
  await waitFor(() => expect(asked).toContain("?sort=added"));
  await screen.findByRole("button", { name: "Show more" });
  await user.type(screen.getByRole("searchbox", { name: "Find a collection in Movies" }), "2");
  await waitFor(() => expect(asked).toContain("?sort=added&q=2"));
  expect(asked.filter((a) => a.includes("after"))).toEqual(["?after=20"]);
});

test("a collection's works load a page at a time, and Shuffle plays from every page", async () => {
  const all = Array.from({ length: 5 }, (_, i) => card(`w${i + 1}`, `Film ${i + 1}`));
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: { ...lateNight, count: 5 } }),
    "GET /api/v1/collections/c1/works": (_, url) => {
      asked.push(url.search);
      return { status: 200, body: { ...paged(all, url, 2), total: 5 } };
    },
  });
  const user = userEvent.setup();
  start("/collections/c1");
  await screen.findByRole("link", { name: /Film 2/ });
  expect(screen.queryByRole("link", { name: /Film 3/ })).toBeNull();
  expect(screen.getByText("5 movies", { selector: "[role=status]" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByRole("link", { name: /Film 4/ })).toBeTruthy();
  expect(asked).toEqual(["?limit=120", "?limit=120&after=2"]);
  asked.length = 0;
  await user.click(screen.getByRole("button", { name: "Shuffle" }));
  await waitFor(() => expect(at.current).toMatch(/^\/play\/w\d$/));
  // Every page, read anew in the collection's own order.
  expect(asked).toEqual(["?limit=200", "?limit=200&after=2", "?limit=200&after=4"]);
});

/** Late Night's page, with Sort and the works each order lists held until `answer` is called. */
async function sorting() {
  const alphabetical = [card("w1", "Alien"), card("w2", "Heat")];
  const held: ((answer: Awaited<ReturnType<Route>>) => void)[] = [];
  signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: lateNight }),
    "GET /api/v1/collections/c1/works": async (_, url) =>
      url.searchParams.get("sort")
        ? new Promise<Awaited<ReturnType<Route>>>((answer) => held.push(answer))
        : { status: 200, body: { items: [...alphabetical].reverse(), total: 2 } },
  });
  const user = userEvent.setup();
  start("/collections/c1");
  await screen.findByRole("link", { name: /Heat/ });
  const sort = screen.getByRole<HTMLSelectElement>("combobox", { name: "Sort" });
  sort.focus();
  await user.selectOptions(sort, "title");
  await waitFor(() => expect(held).toHaveLength(1));
  const titles = () => [...document.querySelectorAll(".poster-grid li")].map((item) => item.textContent);
  const answer = (with_: Awaited<ReturnType<Route>>) => held.shift()!(with_);
  return { user, sort, titles, answer, alphabetical };
}

test("a collection's Sort keeps the keyboard while the new order loads", async () => {
  const { sort, titles, answer, alphabetical } = await sorting();
  // The order before stays, dimmed, and can't be played as the new one.
  expect(document.activeElement).toBe(sort);
  expect(sort.isConnected).toBe(true);
  expect(document.querySelector(".poster-grid")?.getAttribute("aria-busy")).toBe("true");
  expect(titles()[0]).toContain("Heat");
  expect(screen.getByRole("button", { name: "Play" }).getAttribute("aria-disabled")).toBe("true");
  answer({ status: 200, body: { items: alphabetical, total: 2 } });
  await waitFor(() => expect(titles()[0]).toContain("Alien"));
  expect(document.querySelector(".poster-grid")?.getAttribute("aria-busy")).toBeNull();
  expect(document.activeElement).toBe(sort);
  expect(sort.isConnected && sort.value).toBe("title");
});

test("Shuffle takes the whole collection while another order loads", async () => {
  const all = Array.from({ length: 5 }, (_, i) => card(`w${i + 1}`, `Film ${i + 1}`, 1990 + i));
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: { ...lateNight, count: 5 } }),
    "GET /api/v1/collections/c1/works": async (_, url) => {
      if (url.searchParams.get("sort")) return new Promise<never>(() => {});
      asked.push(url.search);
      return { status: 200, body: { ...paged(all, url, 2), total: 5 } };
    },
  });
  const user = userEvent.setup();
  start("/collections/c1");
  await screen.findByRole("link", { name: /Film 2/ });
  await user.selectOptions(screen.getByRole("combobox", { name: "Sort" }), "title");
  await waitFor(() => expect(document.querySelector(".poster-grid")?.getAttribute("aria-busy")).toBe("true"));
  expect(screen.queryByText(/1990/, { selector: ".cl-facts" })).toBeNull();
  asked.length = 0;
  await user.click(screen.getByRole("button", { name: "Shuffle" }));
  await waitFor(() => expect(at.current).toMatch(/^\/play\/w\d$/));
  expect(asked).toEqual(["?limit=200", "?limit=200&after=2", "?limit=200&after=4"]);
});

test("a collection's order that fails to load keeps Sort, so the one before can be chosen again", async () => {
  const { user, sort, answer } = await sorting();
  answer({ status: 503, body: { code: "unavailable", message: "The catalog is busy." } });
  expect(await screen.findByText("The catalog is busy.")).toBeTruthy();
  expect(document.activeElement).toBe(sort);
  await user.selectOptions(sort, "custom");
  expect(await screen.findByRole("link", { name: /Heat/ })).toBeTruthy();
  expect(screen.queryByText("The catalog is busy.")).toBeNull();
});

test("Change the order while another order loads lists the collection's own", async () => {
  const { user } = await sorting();
  await user.click(screen.getByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("button", { name: /Change the order/ }));
  const rows = await screen.findAllByRole("listitem");
  expect(rows[0]?.textContent).toContain("Heat");
});

test("a collection's and a playlist's facts say how long they run", async () => {
  signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: { ...lateNight, runtime_minutes: 287 } }),
    "GET /api/v1/collections/c1/works": () => ({
      status: 200,
      body: { items: [card("w1", "Alien", 1979), card("w2", "Heat", 1995)], total: 2 },
    }),
    "GET /api/v1/playlists/p1": () => ({
      status: 200,
      body: { id: "p1", title: "Mine", smart: false, count: 1, covers: [], runtime_minutes: 60 },
    }),
    "GET /api/v1/playlists/p1/entries": () => ({
      status: 200,
      body: { items: [{ id: "n1", work: card("w1", "Alien") }], total: 1 },
    }),
  });
  start("/collections/c1");
  await waitFor(() =>
    expect(document.querySelector(".cl-facts")?.textContent).toBe("2 movies · 1979–1995 · 4 hr 47 min"),
  );
  act(() => at.navigate("/playlists/p1"));
  await waitFor(() => expect(document.querySelector(".cl-facts")?.textContent).toBe("Your playlist · 1 title · 1 hr"));
});

test("a collection played in another order puts its shows in Up next, for their next episodes", async () => {
  const show = (id: string, title: string) => ({ ...card(id, title), kind: "show" });
  const order = [card("w1", "Alien"), show("s1", "Bluey"), card("w2", "Heat"), show("s2", "Severance")];
  signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: { ...lateNight, count: 4 } }),
    "GET /api/v1/collections/c1/works": (_, url) => ({ status: 200, body: { ...paged(order, url), total: 4 } }),
  });
  const user = userEvent.setup();
  start("/collections/c1");
  await screen.findByRole("link", { name: /Severance/ });
  await user.selectOptions(screen.getByRole("combobox", { name: "Sort" }), "title");
  await user.click(screen.getByRole("button", { name: "Play" }));
  await waitFor(() => expect(at.current).toBe("/play/w1"));
  // Each show is its next episode in turn, as the server puts it in.
  expect((at.state as { then?: string[] }).then).toEqual(["s1", "w2", "s2"]);
});

test("a collection's order is changed after the work before it, and Undo puts a removed one back there", async () => {
  let order = [card("w1", "Tenet"), card("w2", "Dune"), card("w3", "Heat")];
  const sent = signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: { ...lateNight, count: order.length } }),
    "GET /api/v1/collections/c1/works": (_, url) => ({ status: 200, body: { ...paged(order, url, 2), total: 3 } }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "PUT /api/v1/collections/c1/works/w3/position": (body) => {
      order = place(order, "w3", body);
      return { status: 204 };
    },
    "DELETE /api/v1/collections/c1/works/w2": () => {
      order = order.filter((w) => w.id !== "w2");
      return { status: 204 };
    },
    "POST /api/v1/collections/c1/works": () => {
      order = [...order, card("w2", "Dune")];
      return { status: 204 };
    },
    "PUT /api/v1/collections/c1/works/w2/position": (body) => {
      order = place(order, "w2", body);
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start("/collections/c1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("button", { name: /Change the order/ }));
  // Ordering shows every work.
  const list = await screen.findByRole("list", { name: /Late Night/ });
  await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(3));
  await user.click(within(list).getByRole("button", { name: "Move Heat up" }));
  await waitFor(() => expect(sent.some((s) => s.route === "PUT /api/v1/collections/c1/works/w3/position")).toBe(true));
  expect(sent.find((s) => s.route === "PUT /api/v1/collections/c1/works/w3/position")?.body).toEqual({ after: "w1" });
  await user.click(await within(list).findByRole("button", { name: "Move Heat up" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PUT /api/v1/collections/c1/works/w3/position")[1]?.body).toEqual({
      index: 0,
    }),
  );
  await waitFor(() =>
    expect(
      within(list)
        .getAllByRole("listitem")
        .map((li) => li.querySelector("strong")?.textContent),
    ).toEqual(["Heat", "Tenet", "Dune"]),
  );
  await user.click(within(list).getByRole("button", { name: "Remove Dune" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await waitFor(() => expect(sent.some((s) => s.route === "PUT /api/v1/collections/c1/works/w2/position")).toBe(true));
  expect(sent.find((s) => s.route === "PUT /api/v1/collections/c1/works/w2/position")?.body).toEqual({ after: "w1" });
});

test("Change the order leaves a sorted collection's order alone until something moves", async () => {
  let sort = "title";
  const order = [card("w1", "Dune"), card("w2", "Heat"), card("w3", "Tenet")];
  let asked = 0;
  const sent = signedIn({
    "GET /api/v1/collections/c1": () => {
      asked += 1;
      return { status: 200, body: { ...lateNight, sort, count: 3 } };
    },
    "GET /api/v1/collections/c1/works": (_, url) => ({ status: 200, body: { ...paged(order, url), total: 3 } }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "PUT /api/v1/collections/c1/works/w3/position": () => {
      sort = "custom";
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start("/collections/c1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("button", { name: /Change the order/ }));
  const list = await screen.findByRole("list", { name: /Late Night/ });
  await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(3));
  // Nothing is saved by starting: the collection keeps its sort.
  expect(sent.some((s) => s.route === "PATCH /api/v1/collections/c1")).toBe(false);
  const before = asked;
  await user.click(within(list).getByRole("button", { name: "Move Tenet up" }));
  await waitFor(() => expect(sent.some((s) => s.route === "PUT /api/v1/collections/c1/works/w3/position")).toBe(true));
  expect(sent.find((s) => s.route === "PUT /api/v1/collections/c1/works/w3/position")?.body).toEqual({ after: "w1" });
  // The move put it in its own order: the collection is read again.
  await waitFor(() => expect(asked).toBeGreaterThan(before));
});

/** A playlist of five, its entries three to a page. */
function fivePlaylist() {
  const state = {
    order: ["Tenet", "Dune", "Heat", "Alien", "Arrival"].map((title, i) => ({
      id: `e${i + 1}`,
      work: card(`w${i + 1}`, title),
    })),
    asked: [] as string[],
  };
  const routes: Record<string, Handler> = {
    "GET /api/v1/playlists/p1": () => ({
      status: 200,
      body: { id: "p1", title: "Family Night", count: 5, covers: [], smart: false, created: 1, updated: 1 },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/playlists/p1/entries": (_, url) => {
      state.asked.push(url.search);
      return { status: 200, body: { ...paged(state.order, url, 3), total: 5 } };
    },
  };
  for (const entry of state.order)
    routes[`PUT /api/v1/playlists/p1/entries/${entry.id}/position`] = (body) => {
      state.order = place(state.order, entry.id, body);
      return { status: 200, body: { items: state.order } };
    };
  return { state, routes };
}

const titlesIn = (list: HTMLElement) =>
  within(list)
    .getAllByRole("listitem")
    .map((li) => li.querySelector("strong")?.textContent);

test("a playlist shown in part moves a row after the one now before it, the rest staying put", async () => {
  const { state, routes } = fivePlaylist();
  const sent = signedIn(routes);
  const user = userEvent.setup();
  start("/playlists/p1");
  const list = await screen.findByRole("list", { name: "Titles in Family Night" });
  expect(titlesIn(list)).toEqual(["Tenet", "Dune", "Heat"]);
  const moves = () => sent.filter((s) => s.route.startsWith("PUT ")).map((s) => [s.route.split("/")[6], s.body]);
  // Between two rows: after the one above.
  await user.click(within(list).getByRole("button", { name: "Move Tenet down" }));
  await waitFor(() => expect(titlesIn(list)).toEqual(["Dune", "Tenet", "Heat"]));
  // To the end of what's loaded: right after the last loaded row, not the playlist's end.
  await user.click(within(list).getByRole("button", { name: "Move Tenet down" }));
  await waitFor(() => expect(titlesIn(list)).toEqual(["Dune", "Heat", "Tenet"]));
  // To the top.
  await user.click(within(list).getByRole("button", { name: "Move Heat up" }));
  await waitFor(() => expect(titlesIn(list)).toEqual(["Heat", "Dune", "Tenet"]));
  expect(moves()).toEqual([
    ["e1", { after: "e2" }],
    ["e1", { after: "e3" }],
    ["e3", { index: 0 }],
  ]);
  expect(state.order.map((e) => e.work.title)).toEqual(["Heat", "Dune", "Tenet", "Alien", "Arrival"]);
  // Each move read the list again; nothing past the first page was asked for.
  expect(state.asked.length).toBe(4);
  expect(state.asked.every((a) => a === "")).toBe(true);
  // Dragged to the end of what's loaded: right after the last loaded row.
  const row = (title: string) => within(list).getByText(title).closest("li")!;
  fireEvent.dragStart(row("Heat"), { dataTransfer: { setData: () => {}, effectAllowed: "" } });
  fireEvent.dragOver(row("Tenet"), { clientY: 10 });
  fireEvent.drop(list);
  await waitFor(() => expect(titlesIn(list)).toEqual(["Dune", "Tenet", "Heat"]));
  expect(moves().at(-1)).toEqual(["e3", { after: "e1" }]);
  expect(state.order.map((e) => e.work.title)).toEqual(["Dune", "Tenet", "Heat", "Alien", "Arrival"]);
  // The rest load a page at a time, numbered on from the first page.
  await user.click(screen.getByRole("button", { name: "Show more" }));
  await waitFor(() => expect(titlesIn(list)).toEqual(["Dune", "Tenet", "Heat", "Alien", "Arrival"]));
  expect(state.asked.at(-1)).toBe("?after=3");
  expect(row("Arrival").querySelector(".ord-n")?.textContent).toBe("5");
});

test("a playlist's Shuffle plays from every page, not only those loaded", async () => {
  const { state, routes } = fivePlaylist();
  signedIn(routes);
  const user = userEvent.setup();
  start("/playlists/p1");
  await screen.findByRole("list", { name: "Titles in Family Night" });
  await user.click(screen.getByRole("button", { name: "Shuffle" }));
  await waitFor(() => expect(at.current).toMatch(/^\/play\/w\d$/));
  expect(state.asked).toEqual(["", "?limit=200", "?limit=200&after=3"]);
});

test("a playlist's Play while casting goes to the player chosen, with the playlist, and says a refusal", async () => {
  const sockets = remoteSockets();
  const { routes } = fivePlaylist();
  signedIn(routes);
  const user = userEvent.setup();
  start("/playlists/p1");
  const tv = {
    id: "t-tv",
    name: "Kitchen TV",
    kind: "google_cast",
    can: ["play", "pause", "seek", "stop", "volume"],
    reachable: true,
    state: { playing: "idle" },
  };
  await waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  socket.accept();
  socket.say({ type: "targets", targets: [tv] });
  act(() => chooseTarget(tv as Parameters<typeof chooseTarget>[0]));
  await screen.findByRole("list", { name: "Titles in Family Night" });
  await user.click(screen.getByRole("button", { name: "Play" }));
  const commands = () => socket.sent.filter((m) => m.type === "command");
  await waitFor(() => expect(commands().length).toBe(1));
  expect(commands()[0]).toMatchObject({
    target: "t-tv",
    command: { type: "play", work: "w1", title: "Tenet", from: { kind: "playlist", id: "p1", at: 0 } },
  });
  // It plays there, not here.
  expect(at.current).toBe("/playlists/p1");
  socket.say({ type: "error", id: commands()[0]!.id as number, code: "unavailable", message: "It's busy." });
  expect(await screen.findByText("Can't play on Kitchen TV: It's busy.")).toBeTruthy();
  // Stopped before it played: no word that it failed.
  await user.click(screen.getByRole("button", { name: "Play" }));
  await waitFor(() => expect(commands().length).toBe(2));
  const { id } = commands()[1]!;
  socket.say({ type: "error", id: id as number, code: "cast_failed", reason: "stopped", message: "It stopped." });
  await waitFor(() => expect(screen.getByRole("button", { name: "Play" })).toHaveProperty("disabled", false));
  expect(screen.queryByText(/Can't play on/)).toBeNull();

  // Closed meanwhile: Play waits for it, saying why, rather than playing here.
  socket.say({ type: "targets", targets: [] });
  await user.click(screen.getByRole("button", { name: "Play" }));
  expect(await screen.findByText(/Kitchen TV isn't open right now/)).toBeTruthy();
  expect(screen.queryByText(/It's busy/)).toBeNull();
  expect(at.current).toBe("/playlists/p1");
  expect(commands().length).toBe(2);
});

test("Shuffle while casting plays on the player chosen, with the rest to follow, and says a refusal", async () => {
  const sockets = remoteSockets();
  const { routes } = fivePlaylist();
  signedIn(routes);
  const user = userEvent.setup();
  start("/playlists/p1");
  const tv = { id: "t-tv", name: "Kitchen TV", kind: "google_cast", can: ["play"], reachable: true, state: {} };
  await waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  socket.accept();
  socket.say({ type: "targets", targets: [tv] });
  act(() => chooseTarget(tv as unknown as Parameters<typeof chooseTarget>[0]));
  await screen.findByRole("list", { name: "Titles in Family Night" });
  await user.click(screen.getByRole("button", { name: "Shuffle" }));
  const commands = () => socket.sent.filter((m) => m.type === "command");
  await waitFor(() => expect(commands().length).toBe(1));
  const command = commands()[0]!.command as { work: string; start_ms: number; then: string[]; from?: unknown };
  expect(command.start_ms).toBe(0);
  expect(command.from).toBeUndefined();
  expect([command.work, ...command.then].sort()).toEqual(["w1", "w2", "w3", "w4", "w5"]);
  expect(at.current).toBe("/playlists/p1");
  socket.say({ type: "error", id: commands()[0]!.id as number, code: "unavailable", message: "It's busy." });
  expect(await screen.findByText("Can't play on Kitchen TV: It's busy.")).toBeTruthy();
});

/** What the player and its queue ask of the server, for a title of `fivePlaylist` played here. */
function playsHere(): Record<string, Handler> {
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.resolve());
  const quality = { chosen: "auto", playing: "original", offered: [], server_choice: "original" };
  const decision = {
    session: "s1",
    copy: "c1",
    method: "direct",
    url: "/api/v1/streams/k3y/file.mp4",
    seekable: true,
    start_ms: 0,
    duration_ms: 6_000_000,
    quality,
    reasons: [],
    subtitle_tracks: [],
    parts: [],
  };
  const queue = { session: "s1", version: 1, kind: "video", now: null, next: [], held_by: "server", autoplay: true };
  return {
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...card("w1", "Tenet"),
        library: movies,
        genres: [],
        credits: [],
        ...noFacts,
        copies: [],
      },
    }),
    "POST /api/v1/play": () => ({ status: 200, body: decision }),
    "GET /api/v1/playback/s1/queue": () => ({ status: 200, body: queue }),
    "POST /api/v1/playback/s1/queue": () => ({ status: 200, body: queue }),
  };
}

/** Leaves a shuffled list in the order it was in. */
const shufflesToItself = () => vi.spyOn(Math, "random").mockReturnValue(0.999);

test("Shuffle that starts with the title playing here plays it on, the shuffled titles in its old list's place", async () => {
  const sent = signedIn({ ...fivePlaylist().routes, ...playsHere() });
  const user = userEvent.setup();
  start("/playlists/p1", { strict: true });
  await screen.findByRole("list", { name: "Titles in Family Night" });
  await user.click(screen.getByRole("button", { name: "Play" }));
  const video = await screen.findByLabelText("Video");
  const plays = () => sent.filter((s) => s.route === "POST /api/v1/play");
  expect(plays()).toHaveLength(1);
  expect(plays()[0]!.body).toMatchObject({ work: "w1", from: { kind: "playlist", id: "p1", at: 0 } });
  await user.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  await screen.findByRole("list", { name: "Titles in Family Night" });

  const reports = () => sent.filter((s) => s.route === "POST /api/v1/playback/s1/report").length;
  const before = reports();
  shufflesToItself();
  await user.click(screen.getByRole("button", { name: "Shuffle" }));
  const added = () => sent.filter((s) => s.route === "POST /api/v1/playback/s1/queue").map((s) => s.body);
  await waitFor(() => expect(added()).toEqual([{ works: ["w2", "w3", "w4", "w5"], at: "then" }]));
  // The same video, never asked for again nor stopped.
  expect(at.current).toBe("/play/w1");
  expect(screen.getByLabelText("Video")).toBe(video);
  expect(plays()).toHaveLength(1);
  expect(reports()).toBe(before);
  // Its address no longer says so: a reload, or Back here, doesn't shuffle again.
  await waitFor(() => expect(at.state).toEqual({ title: "Tenet" }));
  expect(added()).toHaveLength(1);
});

test("Shuffle here sends the rest to follow the title it starts with, in its order", async () => {
  const sent = signedIn({ ...fivePlaylist().routes, ...playsHere() });
  const user = userEvent.setup();
  start("/playlists/p1");
  await screen.findByRole("list", { name: "Titles in Family Night" });
  shufflesToItself();
  await user.click(screen.getByRole("button", { name: "Shuffle" }));
  await screen.findByLabelText("Video");
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/playback/s1/queue").map((s) => s.body)).toEqual([
      { works: ["w2", "w3", "w4", "w5"], at: "then" },
    ]),
  );
  expect(sent.find((s) => s.route === "POST /api/v1/play")!.body).toMatchObject({ work: "w1", start_ms: 0 });
});

test("a smart playlist's rows are numbered on across pages", async () => {
  const items = Array.from({ length: 4 }, (_, i) => ({ id: `w${i + 1}`, work: card(`w${i + 1}`, `Film ${i + 1}`) }));
  signedIn({
    "GET /api/v1/playlists/p2": () => ({
      status: 200,
      body: { id: "p2", title: "Short ones", count: 4, covers: [], smart: true, created: 1, updated: 1 },
    }),
    "GET /api/v1/playlists/p2/entries": (_, url) => ({ status: 200, body: { ...paged(items, url, 2), total: 4 } }),
  });
  const user = userEvent.setup();
  start("/playlists/p2");
  const list = await screen.findByRole("list", { name: "Titles in Short ones" });
  await user.click(screen.getByRole("button", { name: "Show more" }));
  await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(4));
  expect([...list.querySelectorAll(".ord-n")].map((n) => n.textContent)).toEqual(["1", "2", "3", "4"]);
});

test("a tick in the collection picker gives way to the server's answer", async () => {
  let held: { id: string; title: string }[] = [];
  const others = { ...lateNight, id: "c3", title: "Rainy Days" };
  const add = (to: { id: string; title: string }) => () => {
    held = [...held, { id: to.id, title: to.title }];
    return { status: 204 };
  };
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...card("w1", "Tenet"),
        genres: [],
        library: movies,
        credits: [],
        ...noFacts,
        copies: [],
        rating: null,
      },
    }),
    "GET /api/v1/works/w1/collections": () => ({ status: 200, body: held }),
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [lateNight, others] } }),
    "POST /api/v1/collections/c1/works": add(lateNight),
    "POST /api/v1/collections/c3/works": add(others),
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("button", { name: /Add to a collection/ }));
  const box = async (name: RegExp) => (await screen.findByRole("checkbox", { name })) as HTMLInputElement;
  await user.click(await box(/Late Night/));
  expect(await screen.findByText("Added to Late Night.")).toBeTruthy();
  await settled(client);
  expect((await box(/Late Night/)).checked).toBe(true);
  // Taken out elsewhere meanwhile: seen once the server is next asked.
  held = [];
  await user.click(await box(/Rainy Days/));
  expect(await screen.findByText("Added to Rainy Days.")).toBeTruthy();
  await settled(client);
  await waitFor(async () => expect((await box(/Late Night/)).checked).toBe(false));
  expect((await box(/Rainy Days/)).checked).toBe(true);
});

test("a tick whose answer can't be read afterwards stays, until one can be", async () => {
  let held: { id: string; title: string }[] = [];
  let reads = true;
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...card("w1", "Tenet"),
        genres: [],
        library: movies,
        credits: [],
        ...noFacts,
        copies: [],
        rating: null,
      },
    }),
    "GET /api/v1/works/w1/collections": () =>
      reads ? { status: 200, body: held } : { status: 503, body: { code: "busy", message: "Try again." } },
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [lateNight] } }),
    "POST /api/v1/collections/c1/works": () => {
      reads = false;
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("button", { name: /Add to a collection/ }));
  const box = async () => (await screen.findByRole("checkbox", { name: /Late Night/ })) as HTMLInputElement;
  await user.click(await box());
  expect(await screen.findByText("Added to Late Night.")).toBeTruthy();
  await settled(client);
  expect(client.getQueryState(["collections", "work", "w1"])?.status).toBe("error");
  expect((await box()).checked).toBe(true);
  // The server's answer has the last word once it comes: taken out elsewhere meanwhile.
  reads = true;
  held = [];
  await act(() => client.refetchQueries({ queryKey: ["collections", "work", "w1"] }));
  await waitFor(async () => expect((await box()).checked).toBe(false));
});

test("unticking a playlist in the picker finds the title's entry on any page", async () => {
  let held = ["p1"];
  const entries = [
    { id: "e1", work: card("w1", "Tenet") },
    { id: "e2", work: card("w2", "Dune") },
    { id: "e3", work: card("w1", "Tenet") },
  ];
  const asked: string[] = [];
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...card("w1", "Tenet"),
        genres: [],
        library: movies,
        credits: [],
        ...noFacts,
        copies: [],
        rating: null,
      },
    }),
    "GET /api/v1/works/w1/collections": () => ({ status: 200, body: [] }),
    "GET /api/v1/works/w1/playlists": () => ({ status: 200, body: { playlists: held } }),
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: {
        items: [{ id: "p1", title: "Family Night", count: 3, covers: [], smart: false, created: 1, updated: 1 }],
      },
    }),
    "GET /api/v1/playlists/p1/entries": (_, url) => {
      asked.push(url.search);
      return { status: 200, body: { ...paged(entries, url, 2), total: 3 } };
    },
    "DELETE /api/v1/playlists/p1/entries/e3": () => {
      held = [];
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  const menu = await screen.findByRole("dialog", { name: "More for Tenet" });
  await user.click(await within(menu).findByRole("button", { name: /Add to a playlist|In Family Night/ }));
  const picker = await screen.findByRole("dialog", { name: "Add Tenet to a playlist" });
  const box = await within(picker).findByRole("checkbox", { name: /Family Night/ });
  await waitFor(() => expect((box as HTMLInputElement).checked).toBe(true));
  await user.click(box);
  expect(await within(picker).findByText(/Family Night/, { selector: "[role=status]" })).toBeTruthy();
  // Its last entry, on the second page.
  expect(asked).toEqual(["?limit=200", "?limit=200&after=2"]);
  expect(sent.filter((s) => s.route.startsWith("DELETE")).map((s) => s.route)).toEqual([
    "DELETE /api/v1/playlists/p1/entries/e3",
  ]);
});

// A rule a newer version of the server wrote, which this one can't read.
const cantRead = "This version of the server can’t read this rule.";
const whatToDo = "Update the server, or give it a new rule.";
const unreadable = {
  ...topUnwatched,
  for_whoever_is_looking: false,
  made: { ...topUnwatched.made, kept_by: null, home_row: null, rule: null, rule_unreadable: true },
};
const unreadablePlaylist = {
  id: "p3",
  title: "Quiet nights",
  count: 0,
  covers: [],
  smart: true,
  rule_unreadable: true,
  created: 1,
  updated: 1,
};
/** The server's answer to making it a list. */
const notAList = {
  status: 422,
  body: { code: "rule_unreadable", message: "The server's own words.", details: {} },
};

function withUnreadable(
  patch: Route = () => ({ status: 200, body: unreadable }),
  who: unknown = me,
  collection: () => unknown = () => unreadable,
) {
  return signedIn(
    {
      "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [unreadable] } }),
      "GET /api/v1/collections/c2": () => ({ status: 200, body: collection() }),
      "GET /api/v1/collections/c2/works": () => ({ status: 200, body: { items: [], total: 0 } }),
      "PATCH /api/v1/collections/c2": patch,
      "GET /api/v1/playlists": () => ({ status: 200, body: { items: [unreadablePlaylist] } }),
      "GET /api/v1/playlists/p3": () => ({ status: 200, body: unreadablePlaylist }),
      "GET /api/v1/playlists/p3/entries": () => ({ status: 200, body: { items: [] } }),
      "PATCH /api/v1/playlists/p3": patch,
      "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
      "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
      "POST /api/v1/rules/count": () => ({ status: 200, body: { total: 0, items: [], for_whoever_is_looking: false } }),
    },
    who,
  );
}

test.each([
  ["collection", "/collections/c2", "Smart · 0 movies", me],
  ["playlist", "/playlists/p3", "Your playlist · Updates itself · 0 titles", member],
])("a smart %s whose rule can't be read says so, and leads to a new one", async (_, page, facts, who) => {
  withUnreadable(undefined, who);
  const user = userEvent.setup();
  start(page);
  const title = await screen.findByText(cantRead);
  // Heard as it comes, from a region already there.
  const region = title.closest<HTMLElement>("[role=status]")!;
  expect(within(region).getByText(whatToDo)).toBeTruthy();
  expect(document.querySelector(".cl-facts")?.textContent).toBe(facts);
  // Neither an empty list picked by hand, nor a rule that finds nothing.
  expect(screen.queryByText(/Nothing (here|matches)/)).toBeNull();
  await user.click(within(region).getByRole("link", { name: "Give it a new rule" }));
  expect(at.current).toBe(`${page}/edit?rule=1`);
  // The builder is open on a rule of its own.
  expect(await screen.findByRole("button", { name: "Add a condition" })).toBeTruthy();
  expect(screen.queryByText(cantRead)).toBeNull();
});

test("on a TV, which edits none, a rule that can't be read is only said", async () => {
  document.documentElement.classList.add("tv");
  withUnreadable();
  start("/collections/c2");
  await screen.findByText(cantRead);
  expect(screen.queryByRole("link", { name: "Give it a new rule" })).toBeNull();
});

test.each([
  ["collection", "/collections/c2", { title: "Later", summary: null }],
  ["playlist", "/playlists/p3", { title: "Later" }],
])("a %s is renamed in the editor without touching a rule that can't be read", async (kind, page, sentBody) => {
  const sent = withUnreadable();
  const user = userEvent.setup();
  start(`${page}/edit`);
  // Still by rule, with the notice where the builder would be.
  await screen.findByText(cantRead);
  expect(screen.getByRole<HTMLInputElement>("radio", { name: "Whatever a rule finds" }).checked).toBe(true);
  expect(screen.queryByRole("button", { name: "Add a condition" })).toBeNull();
  const name = screen.getByLabelText("Name");
  await user.clear(name);
  await user.type(name, "Later");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(at.current).toBe(page));
  expect(sent.find((s) => s.route.startsWith(`PATCH /api/v1/${kind}s/`))?.body).toEqual(sentBody);
  expect(sent.some((s) => s.route === "POST /api/v1/rules/count")).toBe(false);
});

test.each([
  ["collection", "/collections/c2"],
  ["playlist", "/playlists/p3"],
])("making a %s a list is refused in the server's words, with a new rule to give it", async (kind, page) => {
  const sent = withUnreadable((body) =>
    (body as { rule?: unknown }).rule === null ? notAList : { status: 200, body: unreadable },
  );
  const user = userEvent.setup();
  start(`${page}/edit`);
  await screen.findByText(cantRead);
  await user.click(screen.getByRole("radio", { name: "Titles you choose" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  const said = await screen.findByRole("alert");
  expect(within(said).getByText("The server's own words.")).toBeTruthy();
  // Nothing beside it says titles can be added.
  expect(screen.queryByText(/^You add titles/)).toBeNull();
  const fix = within(said).getByRole("button", { name: "Give it a new rule" });
  await waitFor(() => expect(document.activeElement).toBe(fix));
  await user.click(fix);
  expect(screen.queryByRole("alert")).toBeNull();
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "The rule" })));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(at.current).toBe(page));
  const saves = sent.filter((s) => s.route.startsWith(`PATCH /api/v1/${kind}s/`)).map((s) => s.body);
  expect(saves).toEqual([
    expect.objectContaining({ rule: null }),
    expect.objectContaining({ rule: expect.objectContaining({ kind: "movie" }) }),
  ]);
});

/** The unreadable collection, till `update` is called: the server can read its rule then, or it's as given. */
function readAgain(
  patch: Handler,
  then: unknown = { ...unreadable, made: { ...topUnwatched.made, rule_unreadable: false } },
) {
  let now: unknown = unreadable;
  const stream = events();
  const sent = withUnreadable(patch, me, () => now);
  return {
    sent,
    update() {
      now = then;
      sent.length = 0;
      stream.send("works_changed", { libraries: ["l1"], library: "l1" });
      return waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/collections/c2")).toBe(true));
    },
  };
}

test("a rule that can be read again takes the notice's place in the editor, and Save keeps it", async () => {
  const { sent, update } = readAgain(() => ({ status: 200, body: unreadable }));
  const user = userEvent.setup();
  const { client } = start("/collections/c2/edit");
  await screen.findByText(cantRead);
  const name = screen.getByLabelText("Name");
  await user.type(name, "!");
  screen.getByRole("button", { name: "Give it a new rule" }).focus();
  await update();
  await settled(client);
  expect(screen.getAllByText("the person looking hasn’t watched it").length).toBeGreaterThan(0);
  expect(screen.queryByText(cantRead)).toBeNull();
  // Focus moves on from the button that went.
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "The rule" })));
  // The blank rule isn't counted on the way.
  expect(sent.find((s) => s.route === "POST /api/v1/rules/count")?.body).toMatchObject({ rule: { limit: 20 } });
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(at.current).toBe("/collections/c2"));
  const saved = sent.find((s) => s.route === "PATCH /api/v1/collections/c2")?.body;
  expect(saved).toMatchObject({ title: "Top Unwatched!", rule: topUnwatched.made.rule });
});

test("a new rule begun in the editor stays when the old one can be read again", async () => {
  const { update } = readAgain(() => ({ status: 200, body: unreadable }));
  const user = userEvent.setup();
  const { client } = start("/collections/c2/edit");
  await user.click(await screen.findByRole("button", { name: "Give it a new rule" }));
  await user.click(screen.getByRole("button", { name: "Add a condition" }));
  await user.selectOptions(screen.getByLabelText("Field"), "year");
  await update();
  await settled(client);
  expect(screen.getByLabelText<HTMLSelectElement>("Field").value).toBe("year");
  expect(screen.queryAllByText("the person looking hasn’t watched it")).toEqual([]);
});

test("a refusal to make it a list goes once the rule can be read, and focus with it", async () => {
  const { update } = readAgain(() => notAList);
  const user = userEvent.setup();
  start("/collections/c2/edit");
  await screen.findByText(cantRead);
  const list = screen.getByRole<HTMLInputElement>("radio", { name: "Titles you choose" });
  await user.click(list);
  await user.click(screen.getByRole("button", { name: "Save" }));
  const said = await screen.findByRole("alert");
  await waitFor(() => expect(said.contains(document.activeElement)).toBe(true));
  await update();
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(list.checked).toBe(true);
  await waitFor(() => expect(document.activeElement).toBe(list));
});

test("one made a list elsewhere shows so in the editor, with focus on the choice", async () => {
  const { update } = readAgain(() => ({ status: 200, body: lateNight }), { ...lateNight, id: "c2" });
  start("/collections/c2/edit");
  (await screen.findByRole("button", { name: "Give it a new rule" })).focus();
  await update();
  const list = screen.getByRole<HTMLInputElement>("radio", { name: "Titles you choose" });
  await waitFor(() => expect(list.checked).toBe(true));
  await waitFor(() => expect(document.activeElement).toBe(list));
});

test("a refusal to make it a list is said though the choice was changed as it was saved", async () => {
  let answer: (value: ReturnType<Handler>) => void = () => {};
  withUnreadable(() => new Promise((resolve) => (answer = resolve)));
  const user = userEvent.setup();
  start("/collections/c2/edit");
  await screen.findByText(cantRead);
  await user.click(screen.getByRole("radio", { name: "Titles you choose" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await user.click(screen.getByRole("radio", { name: "Whatever a rule finds" }));
  answer(notAList);
  expect(within(await screen.findByRole("alert")).getByText("The server's own words.")).toBeTruthy();
  expect(screen.getAllByRole("button", { name: "Give it a new rule" }).length).toBe(1);
});

test("a playlist unticked as another tab switches profile, its entry found but not removed yet, says it wasn't", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...card("w1", "Tenet"),
        genres: [],
        library: movies,
        credits: [],
        ...noFacts,
        copies: [],
        rating: null,
      },
    }),
    "GET /api/v1/works/w1/collections": () => ({ status: 200, body: [] }),
    "GET /api/v1/works/w1/playlists": () => ({ status: 200, body: { playlists: ["p1"] } }),
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: {
        items: [{ id: "p1", title: "Family Night", count: 1, covers: [], smart: false, created: 1, updated: 1 }],
      },
    }),
    "GET /api/v1/playlists/p1/entries": () => ({
      status: 200,
      body: { items: [{ id: "e1", work: card("w1", "Tenet") }], total: 1 },
    }),
    "DELETE /api/v1/playlists/p1/entries/e1": () => ({ status: 204 }),
  });
  const { done, switchAfter } = twoTabs();
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  const menu = await screen.findByRole("dialog", { name: "More for Tenet" });
  await user.click(await within(menu).findByRole("button", { name: /Add to a playlist|In Family Night/ }));
  const picker = await screen.findByRole("dialog", { name: "Add Tenet to a playlist" });
  const box = await within(picker).findByRole("checkbox", { name: /Family Night/ });
  await waitFor(() => expect((box as HTMLInputElement).checked).toBe(true));
  switchAfter("GET /api/v1/playlists/p1/entries", client);
  await user.click(box);
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done).toEqual([]);
});
