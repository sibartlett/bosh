import { cleanup, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { me, serve, start, type Handler } from "../testing";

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

const work = (id: string, title: string) => ({
  work: {
    id,
    kind: "movie",
    title,
    year: 1995,
    origin: "provider",
    available: true,
    copies: 1,
    ids: [],
    listable: true,
    library: movies,
  },
});

const notHere = (tmdb: string, title: string) => ({
  not_here: { kind: "movie", tmdb, title, year: 2024, poster: { address: `/api/v1/not-here/movie/${tmdb}/poster` } },
});

const options = { may: true, not_here: true, libraries: [{ library: "l1", name: "Movies", kind: "movies" }] };

function signedIn(routes: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/requests/options": () => ({ status: 200, body: options }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    ...routes,
  });
}

test("Discover's rows mix what's here with what isn't, and it's in the navigation", async () => {
  signedIn({
    "GET /api/v1/discover/shown": () => ({ status: 200, body: { shown: true } }),
    "GET /api/v1/discover": () => ({
      status: 200,
      body: {
        rows: [
          {
            kind: "trending",
            title: "Trending this week",
            items: [notHere("500", "Heat Wave"), work("w1", "Heat"), notHere("501", "Ronin")],
          },
          { kind: "something_new", title: "Not drawn yet", items: [work("w2", "Tron")] },
          { kind: "genre", title: "Thriller", items: [work("w1", "Heat")] },
        ],
      },
    }),
  });
  start("/discover");
  expect(await screen.findByRole("heading", { level: 1, name: "Discover" })).toBeTruthy();
  const trending = (await screen.findByRole("heading", { name: "Trending this week" })).closest("section")!;
  expect(
    within(trending)
      .getByRole("link", { name: /Heat Wave/ })
      .getAttribute("href"),
  ).toBe("/not-here/movie/500");
  expect(within(trending).getAllByText("2024 · Not here").length).toBe(2);
  expect(within(trending).getAllByRole("button", { name: /^Request / }).length).toBe(2);
  expect(
    within(trending)
      .getByRole("link", { name: /^Heat,? 1995/ })
      .getAttribute("href"),
  ).toBe("/works/w1");
  expect(screen.getByRole("heading", { name: "Thriller" })).toBeTruthy();
  expect(screen.queryByText("Not drawn yet")).toBeNull();
  const nav = screen.getByRole("navigation", { name: "Main navigation" });
  expect(within(nav).getByRole("link", { name: "Discover" }).getAttribute("aria-current")).toBe("page");
});

test("with too little to discover, it says so and isn't in the navigation", async () => {
  signedIn({
    "GET /api/v1/discover/shown": () => ({ status: 200, body: { shown: false } }),
    "GET /api/v1/discover": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/discover");
  expect(await screen.findByRole("heading", { name: "Not enough to discover yet" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Home" })).toBeTruthy();
  const nav = screen.getByRole("navigation", { name: "Main navigation" });
  expect(within(nav).queryByRole("link", { name: "Discover" })).toBeNull();
});
