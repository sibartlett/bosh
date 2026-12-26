// A page open while a title leaves the server drops it at once, wherever it
// lists it, as `works_changed` says so: after a scan, or files forgotten on
// another screen. A scan's end alone asks for none of them.
import { cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { events, me, serve, settled, start, type Handler, noFacts } from "../testing";
import { forgetShellShown } from "./Shell";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  forgetShellShown();
});

const movies = { id: "l1", name: "Movies", kind: "movies", language: "en" };
const film = (id: string, title: string) => ({
  id,
  kind: "movie",
  title,
  year: 2020,
  available: true,
  watched: false,
  copies: 1,
  origin: "provider",
  ids: [],
  in_my_list: false,
  listable: true,
});
const heat = film("w1", "Heat");
const tenet = film("w2", "Tenet");
/** Ronin's own page, which lists related titles. */
const ronin = {
  ...film("w3", "Ronin"),
  genres: [],
  library: movies,
  credits: [],
  ...noFacts,
  copies: [],
};

type Lists = [path: string, routes: (left: (typeof heat)[]) => Record<string, unknown>];

/** Each page, and what the server answers it with while `left` are the titles there. */
const pages: Record<string, Lists> = {
  Search: ["/search?q=e", (left) => ({ "/search": { titles: left, people: [] } })],
  "My List": ["/my-list", (left) => ({ "/my-list": { items: left, total: left.length } })],
  "a collection": [
    "/collections/c1",
    (left) => ({
      "/collections/c1": { id: "c1", title: "Late Night", library: "l1", count: left.length, sort: "custom" },
      "/collections/c1/works": { items: left, total: left.length },
    }),
  ],
  "a playlist": [
    "/playlists/p1",
    (left) => ({
      "/playlists/p1": { id: "p1", title: "Friday", count: left.length, covers: [], smart: false },
      "/playlists/p1/entries": { items: left.map((work) => ({ id: `e-${work.id}`, work })) },
    }),
  ],
  "a box set": [
    "/box-sets/b1",
    (left) => ({
      "/box-sets/b1": {
        id: "b1",
        name: "Crime",
        library: movies,
        have: left.length,
        of: 2,
        runtime_minutes: 200,
        parts: left.map((work) => ({ work })),
      },
    }),
  ],
  "a person's page": [
    "/people/p1",
    (left) => ({
      "/people/p1": { id: "p1", name: "Sam", works: left.map((work) => ({ work, roles: [{ role: "cast" }] })) },
    }),
  ],
  "a title's related titles": ["/works/w3", (left) => ({ "/works/w3": ronin, "/works/w3/related": { items: left } })],
};

test.each(Object.keys(pages))(
  "%s drops a title that's gone once its library's works changed, and asks for nothing at a scan's end alone",
  async (page) => {
    const stream = events();
    const [path, answers] = pages[page]!;
    let left = [heat, tenet];
    const routes = Object.fromEntries(
      Object.keys(answers(left)).map((route): [string, Handler] => [
        `GET /api/v1${route}`,
        () => ({ status: 200, body: answers(left)[route] }),
      ]),
    );
    const sent = serve({
      "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
      "GET /api/v1/me": () => ({ status: 200, body: me }),
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
      "GET /api/v1/libraries/l1": () => ({ status: 200, body: movies }),
      ...routes,
    });
    const { client } = start(path);
    // A poster's title or a row's: whichever the page draws.
    const lists = (title: string) => screen.getByRole("main").textContent.includes(title);
    await waitFor(() => expect(lists("Heat")).toBe(true));
    await settled(client);
    if (page === "a collection") expect(lists("2 movies")).toBe(true);

    left = [tenet];
    sent.length = 0;
    // The scan's end first, as the server sends them: titles are read once, for what changed.
    stream.send("scan_finished", { library: "l1", location: "f1", scan: 1 });
    await settled(client);
    // Only the library's folders in Settings, which an administrator's pages read.
    const folders = ["GET /api/v1/libraries/l1", "GET /api/v1/libraries/problems"];
    expect(sent.map((s) => s.route).filter((route) => !folders.includes(route))).toEqual([]);
    expect(lists("Heat")).toBe(true);
    stream.send("works_changed", { libraries: ["l1"], library: "l1" });
    await waitFor(() => expect(lists("Heat")).toBe(false));
    expect(lists("Tenet")).toBe(true);
    if (page === "a collection") await waitFor(() => expect(lists("2 movies")).toBe(false));
    // Each answer once: one event is one read.
    await settled(client);
    const asked = sent.map((s) => s.route);
    expect(asked).toEqual([...new Set(asked)]);
  },
);
