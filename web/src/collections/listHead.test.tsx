// The one top a collection's, a playlist's and a box set's page share
// (ListHead.tsx), tried on each of the three.
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { at, me, serve, settled, start, type Answer, type Route } from "../testing";

vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
});

afterEach(async () => {
  (await import("../shell/tv")).stopTv();
  cleanup();
  sessionStorage.clear();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const movies = { id: "l1", name: "Movies", kind: "movies" };
const film = (id: string, title: string, year?: number) => ({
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
type Film = ReturnType<typeof film>;
const films = [film("w1", "Lantern Bay", 2021), film("w2", "Small Hours", 2021)];
const backdrop = { address: "/api/v1/backdrop.jpg", width: 1280, height: 720 };
const rule = {
  version: 1,
  kind: "movie",
  match: { all: [{ field: "genre", op: "is", values: ["Drama"] }] },
  sort: { by: "added", descending: true },
  limit: 20,
};

type Kind = "collection" | "playlist" | "box set";
const kinds: Kind[] = ["collection", "playlist", "box set"];
const page = { collection: "/collections/c1", playlist: "/playlists/p1", "box set": "/box-sets/b1" };
const name = "Evenings by the Water";

/** The three of them, each holding `works`; `over` answers in place of one. */
function serving(works = films, over: Record<string, Route> = {}, more: object = {}) {
  const ok = (body: unknown) => (): Answer => ({ status: 200, body });
  return serve({
    "GET /api/v1/auth/setup": ok({ needed: false }),
    "GET /api/v1/me": ok(me),
    "GET /api/v1/libraries": ok({ items: [movies] }),
    "GET /api/v1/libraries/l1": ok(movies),
    "GET /api/v1/collections/c1": ok({
      id: "c1",
      title: name,
      library: "l1",
      count: works.length,
      for_whoever_is_looking: false,
      sort: "custom",
      made: { kind: "manual" },
      backdrop,
      ...more,
    }),
    "GET /api/v1/collections/c1/works": ok({ items: works, total: works.length }),
    "GET /api/v1/playlists/p1": ok({ id: "p1", title: name, count: works.length, covers: [], smart: false, ...more }),
    "GET /api/v1/playlists/p1/entries": ok({ items: works.map((work) => ({ id: `e-${work.id}`, work })) }),
    "GET /api/v1/box-sets/b1": ok({
      id: "b1",
      name,
      have: works.length,
      of: 3,
      library: movies,
      backdrop,
      parts: works.length ? works.map((work) => ({ work })) : [{ missing: { title: "Undertow", year: 2015 } }],
      ...more,
    }),
    ...over,
  });
}

const heading = () => screen.findByRole("heading", { level: 1, name });
const play = () => screen.getByRole("button", { name: "Play" });

async function onTv() {
  window.history.replaceState(null, "", "/?tv");
  (await import("../shell/tv")).startTv();
  // Everything laid out with a size, as a screen draws it.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 100, 100, 40));
}

test.each(kinds)("on a TV, a %s starts on Play", async (kind) => {
  await onTv();
  serving();
  start(page[kind]);
  await heading();
  await waitFor(() => expect(document.activeElement).toBe(play()));
});

test.each(kinds)("on a TV, a %s with nothing to play starts on the way back, not on Play", async (kind) => {
  await onTv();
  serving([]);
  start(page[kind]);
  await heading();
  const back = document.querySelector<HTMLElement>("main a.back, main a.cl-back")!;
  await waitFor(() => expect(document.activeElement).toBe(back));
  expect(play().getAttribute("aria-disabled")).toBe("true");
});

test.each([
  ["collection", "GET /api/v1/collections/c1/works", { items: films, total: 2 }],
  ["playlist", "GET /api/v1/playlists/p1/entries", { items: films.map((work) => ({ id: `e-${work.id}`, work })) }],
] as const)("on a TV, a %s waits for what it holds, and lets someone who moved be", async (kind, route, body) => {
  await onTv();
  let answer: (now: Answer) => void = () => {};
  serving(films, { [route]: () => new Promise<Answer>((done) => (answer = done)) });
  start(page[kind]);
  await heading();
  // Not on the way back meanwhile, only for Play to take focus from it.
  const back = document.querySelector<HTMLElement>("main a.back, main a.cl-back")!;
  await act(async () => {});
  expect(document.activeElement).not.toBe(back);
  back.focus();
  answer({ status: 200, body });
  await waitFor(() => expect(play().getAttribute("aria-disabled")).toBeNull());
  await act(async () => {});
  expect(document.activeElement).toBe(back);
});

test.each(kinds)("a %s that couldn't be brought up to date says so above it all", async (kind) => {
  serving();
  const { client } = start(page[kind]);
  await heading();
  await settled(client);
  serving(films, {
    [`GET /api/v1${page[kind]}`]: () => ({ status: 503, body: { code: "busy", message: "Busy." } }),
  });
  void client.refetchQueries();
  const said = (await screen.findByText("Busy.")).closest("[role=status]")!;
  const first = document.querySelector("main .cl-banner, main .cl-back")!;
  expect(said.compareDocumentPosition(first) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

test.each(["collection", "box set"] as const)("a %s whose backdrop fails gets the plain way back", async (kind) => {
  serving();
  start(page[kind]);
  await heading();
  const banner = document.querySelector(".cl-banner")!;
  expect(banner.querySelector("a.on-art")).toBeTruthy();
  const back = banner.querySelector<HTMLElement>("a.on-art")!;
  back.focus();
  fireEvent.error(banner.querySelector("img")!);
  expect(document.querySelector(".cl-banner")).toBeNull();
  // Someone on it stays on it.
  expect(document.activeElement).toBe(back);
  expect(document.querySelector("main a.cl-back")?.textContent).toMatch(/in Movies$/);
});

test.each([
  ["collection", { made: { kind: "smart", rule } }, "2 movies · 2021"],
  ["playlist", { smart: true, rule }, "Your playlist · 2 titles"],
] as const)("a smart %s says it updates itself in the box with its rule", async (kind, more, facts) => {
  serving(films, {}, more);
  start(page[kind]);
  await heading();
  const box = document.querySelector(".cl-source")!;
  expect(box.querySelector(".cl-source-name")?.textContent).toBe("Updates itself");
  expect(box.textContent).toContain("genre is “Drama”");
  await waitFor(() => expect(document.querySelector(".cl-facts")?.textContent).toBe(facts));
});

test.each(kinds)("Play on a %s with nothing to play says so", async (kind) => {
  serving([]);
  start(page[kind]);
  await heading();
  await waitFor(() => expect(document.querySelector("[data-start-wait]")).toBeNull());
  fireEvent.click(play());
  expect(await screen.findByText(/can be played right now\.$/)).toBeTruthy();
});

test.each(kinds)("Play on a %s whose titles are all away is dimmed", async (kind) => {
  serving(films.map((work) => ({ ...work, available: false })));
  const { client } = start(page[kind]);
  await heading();
  await settled(client);
  expect(play().getAttribute("aria-disabled")).toBe("true");
});

test.each([
  ["collection", "GET /api/v1/collections/c1/works"],
  ["playlist", "GET /api/v1/playlists/p1/entries"],
] as const)("Play on a %s that couldn't be read doesn't say it holds nothing", async (kind, route) => {
  serving(films, { [route]: () => ({ status: 503, body: { code: "busy", message: "Busy." } }) });
  start(page[kind]);
  await heading();
  await screen.findByText("Busy.");
  fireEvent.click(play());
  await act(async () => {});
  expect(screen.queryByText(/can be played right now/)).toBeNull();
});

test("a collection says one year only when all of it is from that year", async () => {
  serving([film("w1", "Lantern Bay", 2021), film("w2", "Small Hours")]);
  const { client } = start(page.collection);
  await heading();
  await settled(client);
  expect(document.querySelector(".cl-facts")?.textContent).toBe("2 movies");
});

test.each([
  ["collection", "GET /api/v1/collections/c1/works", (work: Film) => work],
  ["playlist", "GET /api/v1/playlists/p1/entries", (work: Film) => ({ id: `e-${work.id}`, work })],
] as const)("Play on a %s whose first page is all away plays from the rest", async (kind, route, entry) => {
  const first = entry({ ...films[0]!, available: false });
  serving(films, {
    [route]: async (_body: unknown, url: URL) => {
      // The whole list is read in larger pages than the one on screen.
      const whole = url.searchParams.get("limit") === "200";
      const body = whole ? { items: [first, entry(films[1]!)], total: 2 } : { items: [first], total: 2, next: "2" };
      return { status: 200, body };
    },
  });
  start(page[kind]);
  await heading();
  await waitFor(() => expect(play().getAttribute("aria-disabled")).toBeNull());
  fireEvent.click(play());
  await waitFor(() => expect(at.current).toBe("/play/w2"));
});

test("a Play still reading the rest starts nothing once its page is left, and only once if pressed twice", async () => {
  const away = { ...films[0]!, available: false };
  const answers: (() => void)[] = [];
  serving(films, {
    "GET /api/v1/collections/c1/works": (_body: unknown, url: URL) =>
      url.searchParams.get("limit") === "200"
        ? new Promise<Answer>((done) =>
            answers.push(() => done({ status: 200, body: { items: [away, films[1]], total: 2 } })),
          )
        : Promise.resolve({ status: 200, body: { items: [away], total: 2, next: "2" } }),
  });
  start(page.collection);
  await heading();
  await waitFor(() => expect(play().getAttribute("aria-disabled")).toBeNull());
  fireEvent.click(play());
  fireEvent.click(play());
  await waitFor(() => expect(answers).toHaveLength(1));
  act(() => at.navigate("/playlists"));
  await waitFor(() => expect(at.current).toBe("/playlists"));
  answers[0]!();
  await act(async () => {});
  expect(at.current).toBe("/playlists");
});
