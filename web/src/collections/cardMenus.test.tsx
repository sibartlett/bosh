// Every card's ⋯ (DESIGN.md#adding-to-a-playlist › From a card): what its
// page's More holds, the administrators' items behind Manage, Rate as a
// second level, and the same for collections, box sets and playlists.
import { act, cleanup, createEvent, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { onlineManager } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { chooseTarget } from "../remote/socket";
import { showQuery } from "../shows/progress";
import {
  ARABIC,
  at,
  HEBREW,
  itemNames,
  leftToRight,
  me,
  noConnection,
  remoteSockets,
  serve,
  start,
  type Route,
  UNREACHABLE,
  noFacts,
} from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => localStorage.clear());
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const movies = { id: "l1", name: "Movies", kind: "movies" };
const member = { account: { id: "b", name: "Alex" }, profile: { id: "q", name: "Alex", role: "member", main: true } };

const card = (id: string, title: string, extra: Record<string, unknown> = {}) => ({
  id,
  kind: "movie",
  title,
  year: 2020,
  copies: 1,
  available: true,
  origin: "provider",
  ids: [],
  watched: false,
  in_my_list: false,
  listable: true,
  ...extra,
});
const detail = (id: string, title: string, extra: Record<string, unknown> = {}) => ({
  ...card(id, title),
  ids: [{ provider: "tmdb", value: "577922" }],
  genres: [],
  library: movies,
  credits: [],
  ...noFacts,
  copies: [],
  rating: null,
  ...extra,
});
const collection = (id: string, title: string, count = 2) => ({
  id,
  title,
  library: "l1",
  count,
  for_whoever_is_looking: false,
  sort: "custom",
  made: { kind: "manual", builtin: null, home_row: null, library_row: null, kept_by: null, renamed: false, rule: null },
});

function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: movies }),
    "GET /api/v1/libraries/needs-match": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/works/w1/playlists": () => ({ status: 200, body: { playlists: [] } }),
    ...routes,
  });
}

const home = (items: unknown[]) => ({
  "GET /api/v1/home": () => ({
    status: 200,
    body: { rows: [{ kind: "recently_added", title: "Recently Added", library: "l1", items }] },
  }),
});

test("an administrator's film card has seven items, Manage last, which opens a level with a back step", async () => {
  signedIn({
    ...home([card("w1", "Tenet")]),
    "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", "Tenet") }),
  });
  const user = userEvent.setup();
  start("/");
  const poster = await screen.findByRole("link", { name: /Tenet/ });
  fireEvent.keyDown(poster, { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  await waitFor(() => expect(within(menu).getByRole("button", { name: /Add to a collection/ })).toBeTruthy());
  expect(itemNames(menu)).toEqual([
    "Play",
    "Add to My List",
    "Rate",
    "Add to a playlist",
    "Add to a collection",
    "Mark as watched",
    "Manage",
  ]);
  const manage = within(menu).getByRole("button", { name: "Manage" });
  await user.click(manage);
  const level = await screen.findByRole("dialog", { name: "Manage Tenet" });
  expect(itemNames(level)).toEqual(["Tenet", "Fix the match", "Edit details", "Choose artwork", "Scan its folder"]);
  await waitFor(() => expect(document.activeElement?.textContent).toMatch(/^Fix the match/));
  // Escape steps back to the menu, onto Manage; again, it closes, focus on the ⋯.
  await user.keyboard("{Escape}");
  const back = await screen.findByRole("dialog", { name: "Tenet" });
  await waitFor(() => expect(document.activeElement).toBe(within(back).getByRole("button", { name: "Manage" })));
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Tenet" })).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "More for Tenet" }));
});

test("Manage's Edit details opens over the grid, and closing it returns focus to the ⋯", async () => {
  signedIn({
    ...home([card("w1", "Tenet")]),
    "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", "Tenet") }),
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: { fields: [] } }),
  });
  const user = userEvent.setup();
  start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Tenet/ }), { key: "F10", shiftKey: true });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  await user.click(within(menu).getByRole("button", { name: "Manage" }));
  const level = await screen.findByRole("dialog", { name: "Manage Tenet" });
  await waitFor(() =>
    expect(within(level).getByRole("button", { name: /Edit details/ })).toHaveProperty("disabled", false),
  );
  await user.click(within(level).getByRole("button", { name: /Edit details/ }));
  const edit = await screen.findByRole("dialog", { name: "Edit details" });
  await user.click(within(edit).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Edit details" })).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "More for Tenet" })));
});

test("a member's film card has five items and no Manage", async () => {
  signedIn(
    { ...home([card("w1", "Tenet")]), "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", "Tenet") }) },
    member,
  );
  start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Tenet/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  await waitFor(() => expect(within(menu).getByRole("button", { name: "Rate" })).toHaveProperty("disabled", false));
  expect(itemNames(menu)).toEqual(["Play", "Add to My List", "Rate", "Add to a playlist", "Mark as watched"]);
});

test("Rate opens the page's stars; choosing one goes back to the menu, which says the rating", async () => {
  let rating: number | null = null;
  const sent = signedIn({
    ...home([card("w1", "Tenet")]),
    "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", "Tenet", { rating }) }),
    "PUT /api/v1/works/w1/rating": (body) => {
      const was = rating;
      rating = (body as { rating: number | null }).rating;
      return { status: 200, body: { rating, was_rating: was } };
    },
  });
  const user = userEvent.setup();
  start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Tenet/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  const rate = within(menu).getByRole("button", { name: "Rate" });
  await waitFor(() => expect(rate).toHaveProperty("disabled", false));
  await user.click(rate);
  const level = await screen.findByRole("dialog", { name: "Your rating for Tenet" });
  const stars = within(level).getByRole("slider", { name: "Your rating" });
  await waitFor(() => expect(document.activeElement).toBe(stars));
  await user.keyboard("4");
  await user.keyboard("{Enter}");
  const again = await screen.findByRole("dialog", { name: "Tenet" });
  const rated = await within(again).findByRole("button", { name: /Rated 4/ });
  await waitFor(() => expect(document.activeElement).toBe(rated));
  expect(sent.find((s) => s.route === "PUT /api/v1/works/w1/rating")?.body).toEqual({ rating: 8 });
});

test("a work waiting for a match has Play and My List, and Manage holds Choose the match and Scan its folder", async () => {
  const waiting = card("w1", "tenet.2020.mkv", { origin: "unidentified" });
  signedIn({
    ...home([waiting]),
    "GET /api/v1/libraries/needs-match": () => ({
      status: 200,
      body: { items: [{ id: "w1", title: "tenet.2020.mkv", path: "/m/tenet.2020.mkv", library: "l1" }] },
    }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...detail("w1", "tenet.2020.mkv"), ids: [] } }),
  });
  const user = userEvent.setup();
  start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /tenet/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "tenet.2020.mkv" });
  expect(itemNames(menu)).toEqual(["Play", "Add to My List", "Manage"]);
  await user.click(within(menu).getByRole("button", { name: "Manage" }));
  const level = await screen.findByRole("dialog", { name: "Manage tenet.2020.mkv" });
  await waitFor(() => expect(itemNames(level)).toEqual(["tenet.2020.mkv", "Choose the match", "Scan its folder"]));
});

test("letting go of a long-press presses neither the card nor what its menu put under the finger", async () => {
  const film = card("w1", "Tenet");
  signedIn({ ...home([film]), "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", "Tenet") }) });
  start("/");
  const hold = async () => {
    const poster = await screen.findByRole("link", { name: /Tenet/ });
    fireEvent.pointerDown(poster, { pointerType: "touch" });
    const menu = await screen.findByRole("dialog", { name: "Tenet" });
    fireEvent.pointerUp(poster, { pointerType: "touch" });
    return { poster, menu };
  };
  // The click lands on the menu, a sheet on phones, or on the card.
  const { menu } = await hold();
  fireEvent.click(within(menu).getByRole("button", { name: "Manage" }));
  expect(screen.getByRole("dialog", { name: "Tenet" })).toBe(menu);
  // The next press is the menu's own.
  fireEvent.click(within(menu).getByRole("button", { name: "Manage" }));
  await screen.findByRole("dialog", { name: "Manage Tenet" });
  cleanup();
  start("/");
  const { poster } = await hold();
  fireEvent.click(poster);
  expect(at.current).toBe("/");
  // The next opens the page.
  fireEvent.click(poster);
  await waitFor(() => expect(at.current).toBe("/works/w1"));
});

test("a touch's menu that comes only once it's let go takes the first press in it", async () => {
  signedIn(home([card("w1", "Tenet")]));
  start("/");
  const poster = await screen.findByRole("link", { name: /Tenet/ });
  fireEvent.pointerDown(poster, { pointerType: "touch" });
  fireEvent.pointerUp(poster, { pointerType: "touch" });
  const asked = createEvent.contextMenu(poster);
  Object.defineProperty(asked, "pointerType", { value: "touch" });
  fireEvent(poster, asked);
  fireEvent.click(within(await screen.findByRole("dialog", { name: "Tenet" })).getByRole("button", { name: "Manage" }));
  await screen.findByRole("dialog", { name: "Manage Tenet" });
});

test("a long-press that opened the card's menu keeps the browser's own away, even once it's let go", async () => {
  signedIn(home([card("w1", "Tenet")]));
  start("/");
  const poster = await screen.findByRole("link", { name: /Tenet/ });
  // The browser's own menu, asked for with no word of a touch: prevented or not.
  const browsers = () => !fireEvent.contextMenu(poster);
  expect(browsers()).toBe(false);
  fireEvent.pointerDown(poster, { pointerType: "touch" });
  await screen.findByRole("dialog", { name: "Tenet" });
  fireEvent.pointerUp(poster, { pointerType: "touch" });
  expect(browsers()).toBe(true);
  // The click of letting go, which goes nowhere.
  fireEvent.click(poster);
  expect(at.current).toBe("/");
});

test("a person's page has a ⋯ on each film credit", async () => {
  signedIn({
    "GET /api/v1/people/p1": () => ({
      status: 200,
      body: {
        id: "p1",
        name: "John David Washington",
        works: [{ work: card("w1", "Tenet"), roles: [{ role: "cast" }] }],
      },
    }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", "Tenet") }),
  });
  start("/people/p1");
  const poster = await screen.findByRole("link", { name: /Tenet/ });
  fireEvent.keyDown(poster, { key: "ContextMenu" });
  expect(await screen.findByRole("dialog", { name: "Tenet" })).toBeTruthy();
});

test("a collection card's Manage pins it to Home with a note and Undo, and deletes it, focus moving on", async () => {
  let items = [collection("c1", "Late Night"), collection("c2", "Comfort")];
  let homeRow: number | null = null;
  const sent = signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({
      status: 200,
      body: {
        items: items.map((c) => (c.id === "c1" ? { ...c, made: { ...c.made, home_row: homeRow } } : c)),
      },
    }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "PATCH /api/v1/collections/c1": (body) => {
      homeRow = (body as { on_home?: boolean }).on_home ? 3 : null;
      const c = collection("c1", "Late Night");
      return { status: 200, body: { ...c, made: { ...c.made, home_row: homeRow } } };
    },
    "DELETE /api/v1/collections/c1": () => {
      items = items.filter((c) => c.id !== "c1");
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections");
  fireEvent.keyDown(await screen.findByRole("link", { name: "Late Night 2 movies" }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Late Night" });
  expect(itemNames(menu)).toEqual(["Play", "Shuffle", "Manage"]);
  await user.click(within(menu).getByRole("button", { name: "Manage" }));
  const level = await screen.findByRole("dialog", { name: "Manage Late Night" });
  expect(itemNames(level)).toEqual([
    "Late Night",
    "Edit",
    "Home",
    "Movies home",
    "Choose artwork",
    "Delete the collection",
  ]);
  // A row added from a card: said under the menu, with Undo, and its check shows it.
  await user.click(within(level).getByRole("button", { name: /^Home/ }));
  expect(await within(level).findByText("Now row 3 on Home.")).toBeTruthy();
  await waitFor(() =>
    expect(within(level).getByRole("button", { name: /^Home/ }).getAttribute("aria-pressed")).toBe("true"),
  );
  await user.click(within(level).getByRole("button", { name: "Undo" }));
  expect(await within(level).findByText("Put back as it was.")).toBeTruthy();
  expect(sent.filter((s) => s.route === "PATCH /api/v1/collections/c1").map((s) => s.body)).toEqual([
    { on_home: true },
    { on_home: false },
  ]);
  // Delete asks the page's question over the grid; the card leaves and focus goes to the next.
  await user.click(within(level).getByRole("button", { name: /Delete the collection/ }));
  const ask = await screen.findByRole("dialog", { name: "Delete Late Night?" });
  await user.click(within(ask).getByRole("button", { name: "Delete the collection" }));
  await waitFor(() => expect(screen.queryByRole("link", { name: "Late Night 2 movies" })).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("link", { name: "Comfort 2 movies" })));
});

test("the question before deleting a collection says what uses it, another person's playlist only counted", async () => {
  const none = { collections: [] as string[], playlists: [] as string[], others: 0 };
  let uses: { status: number; body?: unknown } = { status: 200, body: none };
  signedIn({
    "GET /api/v1/libraries/l1/collections": () => ({
      status: 200,
      body: { items: [collection("c1", "Late Night")] },
    }),
    "GET /api/v1/rows/home": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/rows": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/collections/c1/uses": () => uses,
  });
  const user = userEvent.setup();
  start("/libraries/l1/collections");
  const card = await screen.findByRole("link", { name: "Late Night 2 movies" });
  for (const [answer, said] of [
    [null, "Bosh couldn’t check whether a smart collection or playlist uses it."],
    [none, ""],
    [
      { ...none, collections: ["Best"] },
      "The rule of “Best” uses it, and may find other titles, or none, once it’s gone.",
    ],
    [
      { collections: ["Best"], playlists: ["Tonight"], others: 1 },
      "The rules of “Best”, your playlist “Tonight” and someone else’s playlist use it, and may find other titles, or none, once it’s gone.",
    ],
    [
      { collections: ["A", "B", "C"], playlists: ["D"], others: 2 },
      "The rules of “A”, “B”, 2 more and 2 of other people’s playlists use it, and may find other titles, or none, once it’s gone.",
    ],
    // Not the answer before.
    [null, "Bosh couldn’t check whether a smart collection or playlist uses it."],
  ] as const) {
    uses = answer
      ? { status: 200, body: answer }
      : { status: 422, body: { code: "invalid", message: "Something went wrong." } };
    fireEvent.keyDown(card, { key: "ContextMenu" });
    const menu = await screen.findByRole("dialog", { name: "Late Night" });
    await user.click(within(menu).getByRole("button", { name: "Manage" }));
    const level = await screen.findByRole("dialog", { name: "Manage Late Night" });
    await user.click(within(level).getByRole("button", { name: /Delete the collection/ }));
    const ask = await screen.findByRole("dialog", { name: "Delete Late Night?" });
    await waitFor(() => expect(within(ask).getByRole("status").textContent).toBe(said));
    // Never refused: it can be deleted all the same.
    expect(within(ask).getByRole<HTMLButtonElement>("button", { name: "Delete the collection" }).disabled).toBe(false);
    // It stays while it's read, whatever has the client ask for things again.
    uses = { status: 200, body: { ...none, collections: ["Later"] } };
    window.dispatchEvent(new Event("focus"));
    document.dispatchEvent(new Event("visibilitychange"));
    await new Promise((done) => setTimeout(done, 20));
    expect(within(ask).getByRole("status").textContent).toBe(said);
    await user.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Delete Late Night?" })).toBeNull());
  }
});

test("a watcher's collection card has Play and Shuffle and no Manage; an empty one has no ⋯", async () => {
  signedIn(
    {
      "GET /api/v1/libraries/l1/collections": () => ({
        status: 200,
        body: { items: [collection("c1", "Late Night"), collection("c3", "Shelved", 0)] },
      }),
    },
    member,
  );
  start("/libraries/l1/collections");
  fireEvent.keyDown(await screen.findByRole("link", { name: "Late Night 2 movies" }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Late Night" });
  expect(itemNames(menu)).toEqual(["Play", "Shuffle"]);
  expect(screen.queryByRole("button", { name: "More for Shelved" })).toBeNull();
});

test("a box set card plays from the first film not watched, named as on its page; Manage holds Edit", async () => {
  const film = (id: string, title: string, watched: boolean) => ({ ...card(id, title), watched });
  signedIn({
    "GET /api/v1/libraries/l1/box-sets": () => ({
      status: 200,
      body: { items: [{ id: "b1", name: "The Hunger Games Collection", have: 2, of: 4 }] },
    }),
    "GET /api/v1/box-sets/b1": () => ({
      status: 200,
      body: {
        id: "b1",
        name: "The Hunger Games Collection",
        have: 2,
        of: 4,
        library: movies,
        parts: [
          { work: film("w1", "The Hunger Games", true) },
          { work: film("w2", "The Hunger Games: Catching Fire", false) },
        ],
      },
    }),
  });
  const user = userEvent.setup();
  start("/libraries/l1/box-sets");
  fireEvent.keyDown(await screen.findByRole("link", { name: /The Hunger Games Collection/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "The Hunger Games Collection" });
  expect(await within(menu).findByRole("button", { name: "Play Catching Fire" })).toBeTruthy();
  await user.click(within(menu).getByRole("button", { name: "Manage" }));
  const level = await screen.findByRole("dialog", { name: "Manage The Hunger Games Collection" });
  expect(within(level).getByRole("link", { name: "Edit" }).getAttribute("href")).toBe("/box-sets/b1/edit");
});

test("a playlist's row has a ⋯ at its end: Play, Shuffle with two or more, and Rename or Edit the rule", async () => {
  signedIn({
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: {
        items: [
          { id: "p1", title: "Family Night", count: 5, covers: [], smart: false, created: 1, updated: 1 },
          { id: "p2", title: "Short ones", count: 1, covers: [], smart: true, created: 1, updated: 1 },
        ],
      },
    }),
  });
  start("/playlists");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Family Night/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Family Night" });
  expect(itemNames(menu)).toEqual(["Play", "Shuffle", "Rename"]);
  expect(within(menu).getByRole("link", { name: "Rename" }).getAttribute("href")).toBe("/playlists/p1/edit");
  fireEvent.keyDown(screen.getByRole("link", { name: /Short ones/ }), { key: "ContextMenu" });
  const smart = await screen.findByRole("dialog", { name: "Short ones" });
  expect(itemNames(smart)).toEqual(["Play", "Edit the rule"]);
});

test("a card's menu is placed by what it measures: the ⋯, its card, itself and the page beside the sidebar", async () => {
  const { render } = await import("@testing-library/react");
  const { Floating } = await import("./CardMenu");
  vi.spyOn(window, "innerWidth", "get").mockReturnValue(1440);
  vi.spyOn(window, "innerHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(400);
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(300);
  const page = document.createElement("div");
  const content = document.createElement("main");
  content.id = "content";
  page.append(content);
  document.body.append(page);
  vi.spyOn(page, "getBoundingClientRect").mockReturnValue({ left: 245, right: 1440 } as DOMRect);
  try {
    const spot = (from: Partial<DOMRect>, box: Partial<DOMRect>) => {
      const card = document.createElement("div");
      const more = document.createElement("button");
      card.append(more);
      content.append(card);
      vi.spyOn(card, "getBoundingClientRect").mockReturnValue(from as DOMRect);
      vi.spyOn(more, "getBoundingClientRect").mockReturnValue(box as DOMRect);
      const { unmount } = render(
        <Floating anchor={{ current: more }}>
          <div>menu</div>
        </Floating>,
      );
      const style = (document.querySelector(".card-float") as HTMLElement).style;
      const at = { left: style.left, top: style.top, bottom: style.bottom };
      unmount();
      card.remove();
      return at;
    };
    // Room for all of it under the ⋯, kept off the sidebar.
    expect(
      spot({ left: 257, right: 437, top: 0, bottom: 332 }, { left: 405, right: 441, top: 300, bottom: 336 }),
    ).toEqual({
      left: "257px",
      top: "340px",
      bottom: "",
    });
    // Too little: beside the card, slid up to fit.
    expect(
      spot({ left: 257, right: 437, top: 0, bottom: 852 }, { left: 405, right: 441, top: 820, bottom: 856 }),
    ).toEqual({
      left: "449px",
      top: "488px",
      bottom: "",
    });
  } finally {
    page.remove();
  }
});

test("a card's Mark as watched marks the work its page has, at once", async () => {
  let marked = false;
  signedIn({
    ...home([card("w1", "Tenet")]),
    // Asked again once marked, it doesn't answer: what's kept is the mark's own.
    "GET /api/v1/works/w1": () => (marked ? { status: 500 } : { status: 200, body: detail("w1", "Tenet") }),
    "PUT /api/v1/works/w1/watched": () => {
      marked = true;
      return { status: 200, body: { watched: true, was_watched: false, undo: "u" } };
    },
  });
  const user = userEvent.setup();
  const { client } = start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Tenet/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  await user.click(await within(menu).findByRole("button", { name: /Mark as watched/ }));
  await waitFor(() => expect(client.getQueryData<{ watched: boolean }>(["work", "w1"])?.watched).toBe(true));
});

test("a card's My List pressed twice while the first is on its way sends one change", async () => {
  let answer = () => {};
  const asked = new Promise<void>((done) => (answer = done));
  let listed = false;
  const sent = signedIn({
    ...home([card("w1", "Tenet")]),
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...detail("w1", "Tenet"), in_my_list: listed } }),
    "PUT /api/v1/works/w1/my-list": async () => {
      await asked;
      listed = true;
      return { status: 200, body: { listed, was_listed: false } };
    },
  });
  start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Tenet/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  const list = within(menu).getByRole("button", { name: "Add to My List" });
  fireEvent.click(list);
  fireEvent.click(list);
  answer();
  expect(await within(menu).findByText("Added Tenet to My List.")).toBeTruthy();
  expect(await within(menu).findByRole("button", { name: "In My List" })).toBeTruthy();
  expect(sent.filter((s) => s.route === "PUT /api/v1/works/w1/my-list")).toHaveLength(1);
});

test("with no connection, a show's card says it couldn't be added to My List, and isn't sent later", async () => {
  const sent = signedIn({
    ...home([card("s1", "Slow Horses", { kind: "show" })]),
    // Its details aren't in yet as it's pressed.
    "GET /api/v1/works/s1": () => new Promise<never>(() => {}),
    "PUT /api/v1/works/s1/my-list": () => ({ status: 200, body: { listed: true, was_listed: false } }),
  });
  const { client } = start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Slow Horses/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Slow Horses" });
  noConnection(client);
  fireEvent.click(within(menu).getByRole("button", { name: "Add to My List" }));
  expect(await within(menu).findByText(UNREACHABLE)).toBeTruthy();
  act(() => onlineManager.setOnline(true));
  await new Promise((done) => setTimeout(done, 0));
  expect(sent.filter((s) => s.route.startsWith("PUT"))).toEqual([]);
});

/** A show whose Play plays `next`, as `GET /shows/{id}` says it. */
const showPlaying = (next: Record<string, unknown>) => ({
  ...home([card("s1", "Slow Horses", { kind: "show", watched: true })]),
  "GET /api/v1/works/s1": () => ({ status: 200, body: detail("s1", "Slow Horses", { kind: "show" }) }),
  "GET /api/v1/shows/s1": () => ({
    status: 200,
    body: { ...detail("s1", "Slow Horses"), seasons: [], next: { id: "e1", season: 1, number: 1, ...next } },
  }),
});
const place = { position_ms: 600_000, duration_ms: 2_400_000 };

/** Presses Play in the show's card's menu. */
async function playFromCard() {
  fireEvent.keyDown(await screen.findByRole("link", { name: /Slow Horses/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Slow Horses" });
  await userEvent.click(within(menu).getByRole("button", { name: "Play" }));
}

test.each([
  ["caught_up", null, { title: "Slow Horses", start_ms: 0 }],
  ["next", null, { title: "Slow Horses", start_ms: 0 }],
  ["resume", place, { title: "Slow Horses", resume: true }],
])("a show card's Play starts where its page's does: %s", async (why, resume, state) => {
  signedIn(showPlaying({ why, resume }));
  start("/");
  await playFromCard();
  await waitFor(() => expect(at.current).toBe("/play/e1"));
  // From the show, so its next episode follows.
  expect(at.state).toEqual({ ...state, from: { kind: "show", id: "s1" } });
});

test("a show card's Play with no connection says so at once, though its page is still being read, and plays pressed again", async () => {
  const sent = signedIn(showPlaying({ why: "next", resume: null }));
  const { client } = start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Slow Horses/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Slow Horses" });
  const { back } = noConnection(client);
  // The show's own page, left as it waits for a connection.
  void client.prefetchQuery(showQuery("s1"));
  const play = within(menu).getByRole("button", { name: "Play" });
  await userEvent.click(play);
  expect(await within(menu).findByText(UNREACHABLE)).toBeTruthy();
  expect(at.current).toBe("/");
  await back();
  expect(at.current).toBe("/");
  await userEvent.click(play);
  await waitFor(() => expect(at.current).toBe("/play/e1"));
  expect(sent.filter((s) => s.route === "GET /api/v1/shows/s1").length).toBeGreaterThan(0);
});

test.each([
  ["with no connection", noConnection],
  ["with the server stopped", () => vi.stubGlobal("fetch", () => Promise.reject(new TypeError("Failed to fetch")))],
])("Play on a film's card that can't play says why %s, not that its folder is away", async (_, cut) => {
  signedIn({
    ...home([card("w1", "Tenet", { available: false })]),
    "GET /api/v1/works/w1": () => new Promise<never>(() => {}),
  });
  const { client } = start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name: /Tenet/ }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: "Tenet" });
  cut(client);
  await userEvent.click(within(menu).getByRole("button", { name: "Play" }));
  expect(await within(menu).findByText(UNREACHABLE)).toBeTruthy();
  // The server bar says so too.
  expect(await screen.findByText(/What's on screen stays/)).toBeTruthy();
});

test("a show card's Play goes to the player chosen in the cast menu, as its page's does", async () => {
  const sockets = remoteSockets();
  signedIn(showPlaying({ why: "caught_up", resume: null }));
  start("/");
  const tv = { id: "t-tv", name: "Kitchen TV", kind: "google_cast", can: ["play"], reachable: true, state: {} };
  await waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  socket.accept();
  socket.say({ type: "targets", targets: [tv] });
  act(() => chooseTarget(tv as unknown as Parameters<typeof chooseTarget>[0]));
  await playFromCard();
  await waitFor(() => expect(socket.sent.filter((m) => m.type === "command")).toHaveLength(1));
  expect(socket.sent.find((m) => m.type === "command")!.command).toMatchObject({
    type: "play",
    work: "e1",
    start_ms: 0,
    from: { kind: "show", id: "s1" },
  });
  expect(screen.getByText("Starting Slow Horses on Kitchen TV…")).toBeTruthy();
  expect(at.current).toBe("/");
  // One that wants a PIN first asks for it there.
  const { id } = socket.sent.find((m) => m.type === "command")!;
  socket.say({ type: "error", id: id as number, code: "pairing_needed", message: "That device wants a PIN first." });
  expect(await screen.findByRole("button", { name: "Show a PIN on the TV" })).toBeTruthy();
});

test.each([
  ["an episode's", /Work Drinks/, "e7"],
  ["a film's", /Tenet/, "w1"],
])("%s card's Play names no source, so a playlist it's resumed in goes on", async (_, name, work) => {
  const part = card("e7", "Work Drinks", {
    kind: "episode",
    episode: { show: "s1", show_title: "Slow Horses", season: 1, number: 2, next: true },
  });
  signedIn({
    ...home([part, card("w1", "Tenet")]),
    "GET /api/v1/works/e7": () => ({ status: 200, body: detail("e7", "Work Drinks", { kind: "episode" }) }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", "Tenet") }),
  });
  start("/");
  fireEvent.keyDown(await screen.findByRole("link", { name }), { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog");
  await userEvent.click(within(menu).getByRole("button", { name: "Play" }));
  await waitFor(() => expect(at.current).toBe(`/play/${work}`));
  expect(at.state).not.toHaveProperty("from");
});

test("a list whose first title is a show starts it where its page's Play does", async () => {
  const works = [card("s1", "Slow Horses", { kind: "show" }), card("w1", "Tenet")];
  signedIn({
    ...showPlaying({ why: "caught_up", resume: null }),
    "GET /api/v1/collections/c1": () => ({ status: 200, body: { ...collection("c1", "Late Night"), kind: "manual" } }),
    "GET /api/v1/collections/c1/works": () => ({ status: 200, body: { items: works, total: 2 } }),
  });
  start("/collections/c1");
  await screen.findByRole("link", { name: /Slow Horses/ });
  await userEvent.click(screen.getByRole("button", { name: "Play" }));
  await waitFor(() => expect(at.current).toBe("/play/e1"));
  expect(at.state).toMatchObject({ start_ms: 0, from: { kind: "collection", id: "c1", at: 0 } });
});

test("a card's menu and its choice of playlists give a name written right to left its own direction", async () => {
  signedIn({
    ...home([card("w1", HEBREW)]),
    "GET /api/v1/works/w1": () => ({ status: 200, body: detail("w1", HEBREW) }),
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: { items: [{ id: "p1", title: ARABIC, count: 5, covers: [], smart: false, created: 1, updated: 1 }] },
    }),
  });
  start("/");
  const link = await screen.findByRole("link", { name: new RegExp(HEBREW) });
  // What cuts a name has its direction, or the "…" would take its beginning.
  expect(within(link).getByText(HEBREW).dir).toBe("auto");
  fireEvent.keyDown(link, { key: "ContextMenu" });
  const menu = await screen.findByRole("dialog", { name: HEBREW });
  await userEvent.click(within(menu).getByRole("button", { name: /Add to a playlist/ }));
  expect((await screen.findByText(ARABIC)).dir).toBe("auto");
  expect(leftToRight(screen.getByText(ARABIC).closest("[role=dialog]")!)).toEqual([]);
});
