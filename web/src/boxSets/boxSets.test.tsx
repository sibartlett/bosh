import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { held } from "../forms/testing";
import { at, events, me, serve, settled, start, type Route, noFacts } from "../testing";
import { forgetAnnounced } from "../ui/backOut";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const movies = { id: "l1", name: "Movies", kind: "movies" };
const shows = { id: "l2", name: "TV Shows", kind: "shows" };
const member = {
  account: { id: "b", name: "Alex" },
  profile: { id: "q", name: "Alex", role: "member", main: false },
};
const poster = (name: string) => ({
  address: `/api/v1/${name}.jpg`,
  width: 500,
  height: 750,
});

const film = (id: string, title: string, year: number, watched = false) => ({
  id,
  kind: "movie",
  title,
  year,
  copies: 1,
  available: true,
  origin: "provider",
  ids: [],
  watched,
  in_my_list: false,
  listable: true,
  poster: poster(id),
});

const hungerGames = {
  id: "b1",
  name: "The Hunger Games Collection",
  have: 2,
  of: 4,
  poster: poster("b1"),
  summary: "Panem’s yearly games.",
  backdrop: { address: "/api/v1/b1-backdrop.jpg", width: 1280, height: 720 },
  years: { from: 2012, to: 2023 },
  runtime_minutes: 300,
  library: movies,
  parts: [
    { work: film("w1", "The Hunger Games", 2012, true) },
    { missing: { title: "The Hunger Games: Catching Fire", year: 2013 } },
    { missing: { title: "The Hunger Games: Mockingjay", year: 2014 } },
    {
      work: film("w2", "The Hunger Games: The Ballad of Songbirds & Snakes", 2023),
    },
  ],
};

function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [movies, shows] },
    }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: movies }),
    ...routes,
  });
}

test("a movie library has a Box sets tab, with hidden ones apart for administrators", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/box-sets": () => ({
      status: 200,
      body: {
        items: [
          {
            id: "b1",
            name: "The Hunger Games Collection",
            have: 2,
            of: 6,
            poster: poster("b1"),
          },
          {
            id: "b2",
            name: "Home Alone Collection",
            have: 2,
            of: 5,
            hidden: true,
          },
        ],
      },
    }),
  });
  start("/libraries/l1/box-sets");
  const card = await screen.findByRole("link", {
    name: "The Hunger Games Collection 2 of 6 films",
  });
  expect(card.getAttribute("href")).toBe("/box-sets/b1");
  const hidden = screen.getByRole("region", { name: "Hidden" });
  expect(
    within(hidden).getByRole("link", {
      name: "Home Alone Collection 2 of 5 films Hidden",
    }),
  ).toBeTruthy();
  expect(screen.getByRole("link", { name: "Box sets" }).getAttribute("aria-current")).toBe("page");
});

test("a library's box sets page in: Show more asks for the next, and the end has none", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/l1/box-sets": (_, url) =>
      url.searchParams.get("after") === "n1"
        ? { status: 200, body: { total: 2, items: [{ id: "b3", name: "Toy Story Collection", have: 2, of: 4 }] } }
        : {
            status: 200,
            body: { total: 2, next: "n1", items: [{ id: "b1", name: "The Hunger Games Collection", have: 2, of: 6 }] },
          },
  });
  start("/libraries/l1/box-sets");
  expect(await screen.findByRole("link", { name: "The Hunger Games Collection 2 of 6 films" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByRole("link", { name: "Toy Story Collection 2 of 4 films" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "The Hunger Games Collection 2 of 6 films" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  expect(sent.filter((s) => s.route === "GET /api/v1/libraries/l1/box-sets").length).toBe(2);
});

test("a TV library has no Box sets tab, and its address leads nowhere", async () => {
  signedIn({
    "GET /api/v1/libraries/l2": () => ({ status: 200, body: shows }),
  });
  start("/libraries/l2/collections");
  await screen.findByRole("link", { name: "Collections" });
  expect(screen.queryByRole("link", { name: "Box sets" })).toBeNull();
  cleanup();
  signedIn();
  start("/libraries/l2/box-sets");
  expect(await screen.findByRole("heading", { name: "Nothing here" })).toBeTruthy();
});

test("a library with no box sets says when they come", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/box-sets": () => ({
      status: 200,
      body: { items: [] },
    }),
  });
  start("/libraries/l1/box-sets");
  expect(await screen.findByText("No box sets in Movies yet")).toBeTruthy();
  expect(screen.getByText("When Movies has two films of a series, they’re gathered here.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Browse Movies" }).getAttribute("href")).toBe("/libraries/l1");
});

test("a box set's page lists its films in order, the missing ones as frames, and plays on from the next", async () => {
  signedIn({
    "GET /api/v1/box-sets/b1": () => ({ status: 200, body: hungerGames }),
  });
  start("/box-sets/b1");
  expect(
    await screen.findByRole("heading", {
      level: 1,
      name: "The Hunger Games Collection",
    }),
  ).toBeTruthy();
  expect(screen.getByText("2 of 4 films · 2012–2023 · 5 hr")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Box sets in Movies" }).getAttribute("href")).toBe("/libraries/l1/box-sets");
  const films = within(
    screen.getByRole("list", {
      name: "The Hunger Games Collection, in release order",
    }),
  ).getAllByRole("listitem");
  expect(films.map((f) => f.getAttribute("aria-label") ?? within(f).getByRole("link").textContent)).toEqual([
    "The Hunger Games 2012 · Watched",
    "The Hunger Games: Catching Fire, 2013, not on this server",
    "The Hunger Games: Mockingjay, 2014, not on this server",
    "The Hunger Games: The Ballad of Songbirds & Snakes 2023",
  ]);
  expect(within(films[1]!).queryByRole("link")).toBeNull();
  // A film before the next one is watched: Play names it, by its own title.
  await userEvent.click(
    screen.getByRole("button", {
      name: "Play The Ballad of Songbirds & Snakes",
    }),
  );
  await waitFor(() => expect(at.current).toBe("/play/w2"));
  expect(at.state).toMatchObject({
    from: { kind: "box_set", id: "b1", at: 1 },
  });
  expect(screen.queryByRole("link", { name: "Edit" })).toBeNull();
});

test("a limited profile's box set says how many it has, and nothing of the rest", async () => {
  const limited = {
    ...hungerGames,
    have: 1,
    of: undefined,
    years: { from: 2012, to: 2012 },
    parts: [{ work: film("w1", "The Hunger Games", 2012) }],
  };
  signedIn({ "GET /api/v1/box-sets/b1": () => ({ status: 200, body: limited }) }, member);
  start("/box-sets/b1");
  expect(await screen.findByText("1 film · 2012 · 5 hr")).toBeTruthy();
  expect(screen.queryByText(/not on this server|Not here/)).toBeNull();
  expect(screen.getByRole("button", { name: "Play" })).toBeTruthy();
});

test("a box set the profile can't see is nothing here", async () => {
  signedIn({});
  start("/box-sets/b9");
  expect(await screen.findByRole("heading", { name: "Nothing here" })).toBeTruthy();
});

test("a hidden box set tells its administrator, who can show it again", async () => {
  signedIn({
    "GET /api/v1/box-sets/b1": () => ({
      status: 200,
      body: { ...hungerGames, hidden: true },
    }),
  });
  start("/box-sets/b1");
  expect(await screen.findByText("Nobody else sees it.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Show it again" }).getAttribute("href")).toBe("/box-sets/b1/edit");
  expect(screen.getByRole("link", { name: "Edit" }).getAttribute("href")).toBe("/box-sets/b1/edit");
});

const tenet = {
  id: "w2",
  kind: "movie",
  title: "The Hunger Games: The Ballad of Songbirds & Snakes",
  year: 2023,
  genres: [],
  origin: "provider",
  available: true,
  watched: false,
  library: movies,
  ids: [],
  credits: [],
  copies: [],
  ...noFacts,
};

test("a film's page shows the box set it's part of, itself marked", async () => {
  signedIn({
    "GET /api/v1/works/w2": () => ({ status: 200, body: tenet }),
    "GET /api/v1/works/w2/box-set": () => ({
      status: 200,
      body: {
        ...hungerGames,
        parts: [
          { work: film("w1", "The Hunger Games", 2012) },
          {
            work: film("w2", "The Hunger Games: The Ballad of Songbirds & Snakes", 2023),
            current: true,
          },
        ],
      },
    }),
  });
  start("/works/w2");
  const strip = await screen.findByRole("region", {
    name: "Part of The Hunger Games Collection",
  });
  expect(within(strip).getByRole("link", { name: "The Hunger Games Collection" }).getAttribute("href")).toBe(
    "/box-sets/b1",
  );
  expect(within(strip).getByText("2 of 4 films")).toBeTruthy();
  const current = within(strip)
    .getAllByRole("listitem")
    .find((li) => li.getAttribute("aria-current") === "page");
  expect(current && within(current).getByText("2023 · This film")).toBeTruthy();
  expect(within(strip).getByRole("link", { name: "The Hunger Games 2012" }).getAttribute("href")).toBe("/works/w1");
});

test("a film alone of its box set here has the heading only, and none without a set", async () => {
  signedIn({
    "GET /api/v1/works/w2": () => ({ status: 200, body: tenet }),
    "GET /api/v1/works/w2/box-set": () => ({
      status: 200,
      body: {
        ...hungerGames,
        have: 1,
        parts: [{ work: film("w2", tenet.title, 2023), current: true }],
      },
    }),
  });
  start("/works/w2");
  const strip = await screen.findByRole("region", {
    name: "Part of The Hunger Games Collection",
  });
  expect(within(strip).queryByRole("list")).toBeNull();
  cleanup();
  const sent = signedIn({
    "GET /api/v1/works/w2": () => ({ status: 200, body: tenet }),
    "GET /api/v1/works/w2/box-set": () => ({ status: 204 }),
  });
  const { client } = start("/works/w2");
  await screen.findByRole("heading", { level: 1, name: tenet.title });
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/works/w2/box-set")).toBe(true));
  await settled(client);
  expect(screen.queryByRole("region", { name: /Part of/ })).toBeNull();
});

test("the editor chooses a poster and a backdrop and hides the box set, saying each is saved", async () => {
  let current: typeof hungerGames & { hidden?: boolean } = { ...hungerGames };
  const picture = (address: string) => ({ address, hash: address, width: 600, height: 900 });
  const side = (kind: "poster" | "backdrop") => ({
    chosen: "tmdb",
    own: kind === "poster" ? picture("/sample-cover.webp") : null,
    tmdb: picture(`/api/v1/box-sets/b1/posters/${kind}`),
    automatic: picture(`/api/v1/box-sets/b1/artwork/${kind}?v=auto`),
    works:
      kind === "poster"
        ? [
            { work: "w1", title: "The Hunger Games", picture: picture("/api/v1/w1.jpg") },
            { work: "w2", title: "Catching Fire", picture: picture("/api/v1/w2.jpg") },
          ]
        : [],
  });
  const sent = signedIn({
    "GET /api/v1/box-sets/b1": () => ({ status: 200, body: current }),
    "PATCH /api/v1/box-sets/b1": (body) => {
      const hidden = (body as { hidden?: boolean }).hidden;
      if (hidden !== undefined) current = { ...current, hidden };
      return { status: 200, body: current };
    },
    "GET /api/v1/box-sets/b1/artwork": () => ({
      status: 200,
      body: { poster: side("poster"), backdrop: side("backdrop") },
    }),
  });
  start("/box-sets/b1/edit");
  expect(
    await screen.findByRole("heading", {
      level: 1,
      name: "Edit The Hunger Games Collection",
    }),
  ).toBeTruthy();
  expect(screen.getByText("Its films and their order follow TMDB.")).toBeTruthy();
  const poster = screen.getByRole("region", { name: "Poster" });
  const fromTmdb = await within(poster).findByRole("radio", { name: "From TMDB, Its own poster" });
  expect((fromTmdb as HTMLInputElement).checked).toBe(true);
  expect(within(poster).getByRole("radio", { name: "Your choice, 600 × 900" })).toBeTruthy();
  await userEvent.click(within(poster).getByRole("radio", { name: "The Hunger Games, Its film’s poster" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/box-sets/b1")?.body).toEqual({
      poster: { kind: "work", work: "w1" },
    }),
  );
  const backdrop = screen.getByRole("region", { name: "Backdrop" });
  await userEvent.click(within(backdrop).getByRole("radio", { name: "None, The plain head" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/box-sets/b1").at(-1)?.body).toEqual({
      backdrop: { kind: "none" },
    }),
  );
  await userEvent.click(screen.getByRole("switch", { name: "Show this box set" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/box-sets/b1").at(-1)?.body).toEqual({ hidden: true }),
  );
  await waitFor(() =>
    expect(screen.getByRole("switch", { name: "Show this box set" }).getAttribute("aria-checked")).toBe("false"),
  );
});

test("Add a picture keeps focus while it uploads, when it's refused and once it's chosen", async () => {
  const picture = (address: string) => ({ address, hash: address, width: 600, height: 900 });
  const side = { chosen: "tmdb", tmdb: picture("/tmdb.jpg"), automatic: picture("/auto.jpg"), works: [] };
  const upload = held();
  signedIn({
    "GET /api/v1/box-sets/b1": () => ({ status: 200, body: hungerGames }),
    "GET /api/v1/box-sets/b1/artwork": () => ({ status: 200, body: { poster: side, backdrop: side } }),
    "POST /api/v1/artwork/pictures": upload.route,
    "PATCH /api/v1/box-sets/b1": () => ({ status: 200, body: hungerGames }),
  });
  start("/box-sets/b1/edit");
  const poster = await screen.findByRole("region", { name: "Poster" });
  const add = await within(poster).findByRole("button", { name: /^Add a picture/ });
  const link = within(poster).getByRole("button", { name: /^From a link/ });
  const file = poster.querySelector<HTMLInputElement>("input[type=file]")!;
  add.focus();
  // As the browser's own picker hands it over: focus never leaves the button.
  const pick = () =>
    fireEvent.change(file, { target: { files: [new File(["x"], "poster.png", { type: "image/png" })] } });
  pick();
  await upload.sent();
  // Off, but a browser takes focus only from what's really disabled.
  await waitFor(() => expect(add.getAttribute("aria-busy")).toBe("true"));
  expect(add.matches(":disabled")).toBe(false);
  expect(link.matches(":disabled")).toBe(true);
  for (const radio of within(poster).getAllByRole("radio")) expect(radio.matches(":disabled")).toBe(true);
  const picker = vi.spyOn(file, "click");
  await userEvent.keyboard("{Enter}");
  expect(picker).not.toHaveBeenCalled();
  await upload.answer({ status: 400, body: { error: "bad_request", message: "That isn't a picture." } });
  expect(await within(poster).findByText("That isn't a picture.")).toBeTruthy();
  expect(add.getAttribute("aria-busy")).toBeNull();
  expect(document.activeElement).toBe(add);
  pick();
  await upload.answer({ status: 201, body: picture("/added.png") });
  expect(await within(poster).findByRole("radio", { name: "Added from this computer, 600 × 900" })).toBeTruthy();
  await waitFor(() => expect(link.matches(":disabled")).toBe(false));
  expect(document.activeElement).toBe(add);
});

test("the editor is for administrators only", async () => {
  signedIn({ "GET /api/v1/box-sets/b1": () => ({ status: 200, body: hungerGames }) }, member);
  start("/box-sets/b1/edit");
  expect(await screen.findByRole("heading", { name: "Nothing here" })).toBeTruthy();
});

test("search finds box sets apart, under their own heading", async () => {
  signedIn({
    "GET /api/v1/search": () => ({
      status: 200,
      body: {
        titles: [film("w1", "The Hunger Games", 2012)],
        people: [],
        box_sets: [{ id: "b1", name: "The Hunger Games Collection", have: 2, of: 6 }],
      },
    }),
  });
  start("/search?q=hunger");
  const group = await screen.findByRole("region", { name: "Box sets" });
  expect(
    within(group).getByRole("link", { name: "The Hunger Games Collection 2 of 6 films" }).getAttribute("href"),
  ).toBe("/box-sets/b1");
  expect(screen.getByRole("link", { name: /^Box sets/ }).getAttribute("href")).toBe("/search?q=hunger&kind=box-sets");
});

test("a box set's change on the server refreshes its page", async () => {
  const stream = events();
  let set = hungerGames;
  signedIn({
    "GET /api/v1/box-sets/b1": () => ({ status: 200, body: set }),
  });
  start("/box-sets/b1");
  expect(await screen.findByRole("heading", { level: 1, name: "The Hunger Games Collection" })).toBeTruthy();
  set = { ...hungerGames, name: "Hunger Games" };
  stream.send("box_set_changed", { box_set: "b1" });
  expect(await screen.findByRole("heading", { level: 1, name: "Hunger Games" })).toBeTruthy();
});

test("a box set's film its asker had is requested again once it has gone, not while its file is only missing", async () => {
  const parts = [2012, 2013].map((year) => ({ missing: { title: `Film of ${year}`, year, tmdb: String(year) } }));
  const had = (tmdb: string, gone: unknown[]) => ({
    id: `r-${tmdb}`,
    work: `w-${tmdb}`,
    kind: "movie",
    title: `Film of ${tmdb}`,
    tmdb,
    library: "l1",
    episodes: "all",
    seasons: [],
    profile: me.profile.id,
    by: [me.profile.id],
    names: [me.profile.name],
    state: "available",
    made: 1,
    gone,
  });
  signedIn({
    "GET /api/v1/box-sets/b1": () => ({ status: 200, body: { ...hungerGames, parts } }),
    "GET /api/v1/requests/options": () => ({
      status: 200,
      body: {
        may: true,
        not_here: "on",
        libraries: [{ library: "l1", name: "Movies", kind: "movies" }],
        requests: true,
      },
    }),
    "GET /api/v1/requests": () => ({
      status: 200,
      body: { requests: [had("2012", [{ season: null, waiting: false }]), had("2013", [])] },
    }),
  });
  const { client } = start("/box-sets/b1");
  expect(await screen.findByRole("button", { name: "Request Film of 2012" })).toBeTruthy();
  await settled(client);
  expect(screen.queryByRole("button", { name: "Request Film of 2013" })).toBeNull();
});

test("a box set's film that isn't here, once requested, keeps the focus on its state", async () => {
  const withIds = {
    ...hungerGames,
    parts: hungerGames.parts.map((part) =>
      part.missing ? { missing: { ...part.missing, tmdb: String(part.missing.year) } } : part,
    ),
  };
  let requests: unknown[] = [];
  signedIn({
    "GET /api/v1/box-sets/b1": () => ({ status: 200, body: withIds }),
    "GET /api/v1/requests/options": () => ({
      status: 200,
      body: {
        may: true,
        not_here: "on",
        libraries: [{ library: "l1", name: "Movies", kind: "movies" }],
        requests: false,
      },
    }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "POST /api/v1/requests": () => {
      const made = {
        id: "r1",
        work: "w9",
        kind: "movie",
        title: "The Hunger Games: Catching Fire",
        year: 2013,
        library: "l1",
        episodes: "all",
        seasons: [],
        profile: me.profile.id,
        by: [me.profile.id],
        names: [me.profile.name],
        state: "requested",
        made: "2026-12-19T10:00:00Z",
        since: "2026-12-19T10:00:00Z",
        tmdb: "2013",
        wants: [],
        gone: [] as unknown[],
        watched: false,
      };
      requests = [made];
      return { status: 201, body: made };
    },
  });
  const { client } = start("/box-sets/b1");
  const request = await screen.findByRole("button", { name: "Request The Hunger Games: Catching Fire" });
  forgetAnnounced();
  await userEvent.click(request);
  // Request gives way to its state, which takes the focus rather than the page.
  await waitFor(() => expect(document.activeElement?.classList.contains("rq-line")).toBe(true));
  expect(document.activeElement?.textContent).toMatch(/Requested/);
  await settled(client);
  // The region would be there again as soon as anything was announced, its words a moment after.
  expect(document.getElementById("announce"), "said by the line it's on").toBeNull();
});
