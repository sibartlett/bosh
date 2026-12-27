import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { fillEvery, Shelf, useResumeLayout } from "./browse";
import { held } from "./forms/testing";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "./ahead";
import { FRESH_FOR } from "./queries";
import { reopenAfter, reopenAtMost } from "./shell";
import { at, events, me, serve, settled, start, type Route, noFacts } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

// The player's own work isn't tested here: it's asked to play, and fails.
vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
  delete document.documentElement.dataset.theme;
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const movies = { id: "l1", name: "Movies", kind: "movies" };
const poster = (id: string) => ({
  address: `/api/v1/works/${id}/artwork/poster?v=ab`,
  width: 780,
  height: 1170,
  hash: "ab",
});

function work(id: string, title: string, year: number | null, more: Record<string, unknown> = {}) {
  return {
    id,
    kind: "movie",
    title,
    year,
    copies: 1,
    available: true,
    origin: "provider",
    ids: [],
    genres: [],
    credits: [],
    watched: false,
    ...more,
  };
}

const member = { ...me, profile: { ...me.profile, role: "member" } };

/**
 * The server's side of asking `l1` for a scan: queued once it's asked,
 * until the test says its scan is done (`done()`), before that scan's end.
 */
function scanAsks() {
  let queued = false;
  return {
    routes: {
      "POST /api/v1/libraries/l1/scan": () => {
        queued = true;
        return { status: 202, body: {} };
      },
      "GET /api/v1/libraries/l1/scan": () => scanStatus({ queued }),
    },
    done: () => {
      queued = false;
    },
  };
}

/** A library's scan status: none queued or running, but as `was` says. */
function scanStatus(was: { queued?: boolean; scanning?: boolean; first?: boolean } = {}) {
  return {
    status: 200,
    body: {
      scanning: false,
      queued: false,
      first: false,
      listed: true,
      found: 0,
      to_read: 0,
      read: 0,
      grouped: 0,
      files: 0,
      identified: 0,
      fetched: 0,
      ...was,
    },
  };
}

/** A signed-in server with the Movies library, as `who` (its owner unless said), and `routes`. */
function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/letters": () => ({ status: 200, body: [] }),
    "GET /api/v1/libraries/l1/scan": () => scanStatus(),
    ...routes,
  });
}

const heat = work("w1", "Heat", 1995, {
  summary: "A thief and a detective.",
  resume: { position_ms: 120_000, duration_ms: 600_000 },
  backdrop: { address: "/api/v1/works/w1/artwork/backdrop?v=cd", width: 1920, height: 1080, hash: "cd" },
  poster: poster("w1"),
});

test("loading layouts follow actual rows, then hints, then the last visit for just this profile and library", () => {
  const saved = renderHook(() => useResumeLayout("sam", [{ kind: "continue_watching", items: [heat] }], false));
  expect(saved.result.current).toBe(true);
  saved.unmount();
  const layout = renderHook(({ key, hint }: { key: string; hint?: boolean }) => useResumeLayout(key, undefined, hint), {
    initialProps: { key: "sam" } as { key: string; hint?: boolean },
  });
  expect(layout.result.current).toBe(true);
  layout.rerender({ key: "sam", hint: false });
  expect(layout.result.current).toBe(false);
  layout.rerender({ key: "alex" });
  expect(layout.result.current).toBeUndefined();
  layout.rerender({ key: "sam:l1" });
  expect(layout.result.current).toBeUndefined();
  layout.rerender({ key: "sam:l1", hint: true });
  expect(layout.result.current).toBe(true);
  renderHook(() => useResumeLayout("sam", []));
  layout.rerender({ key: "sam" });
  expect(layout.result.current).toBe(false);
});

test("Home keeps the full feature when there is nothing to resume", async () => {
  signedIn({
    "GET /api/v1/home": () => ({ status: 200, body: { featured: [{ work: heat, library: "l1" }], rows: [] } }),
  });
  start();
  const hero = await screen.findByRole("region", { name: "Recently added" });
  expect(within(hero).getByText("A thief and a detective.")).toBeTruthy();
  expect(hero.classList.contains("compact")).toBe(false);
});

test("Home's carousel draws a light logo for the title, keeps the title for screen readers, and shows a dark one's title as text", async () => {
  const logo = (id: string) => ({
    address: `/api/v1/works/${id}/artwork/logo?v=ab`,
    width: 612,
    height: 236,
    hash: "ab",
  });
  const ronin = work("w2", "Ronin", 1998, { logo: logo("w2"), logo_tone: "dark" });
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        featured: [
          { work: { ...heat, logo: logo("w1"), logo_tone: "light" }, library: "l1" },
          { work: ronin, library: "l1" },
        ],
        rows: [],
      },
    }),
  });
  start();
  const hero = await screen.findByRole("region", { name: "Recently added" });
  const heading = within(hero).getAllByRole("heading", { level: 2, hidden: true })[0]!;
  expect(heading.textContent).toBe("Heat");
  const drawn = heading.querySelector("img.title-logo")!;
  expect(drawn.getAttribute("alt")).toBe("");
  expect(drawn.getAttribute("srcset")).toContain("/api/v1/works/w1/artwork/logo?v=ab&width=480 480w");
  // Held at its own size while it comes: the box is laid out from its width and height.
  expect((drawn as HTMLElement).style.getPropertyValue("--ratio")).toBe("612 / 236");
  expect(heading.closest(".title-box")?.getAttribute("data-logo")).toBe("coming");
  fireEvent.error(drawn);
  expect(heading.getAttribute("data-logo")).toBe("failed");
  // A dark logo is never drawn over art: the title as text.
  const dark = within(hero).getAllByRole("heading", { level: 2, hidden: true })[1]!;
  expect(dark.textContent).toBe("Ronin");
  expect(dark.querySelector("img")).toBeNull();
});

test("Back restores the tapped poster and its shelf even when the tap did not move focus", async () => {
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [{ kind: "recently_added", title: "Recent", library: "l1", items: [heat, work("w3", "Tenet", 2020)] }],
      },
    }),
  });
  start();
  const card = await screen.findByRole("link", { name: /^Tenet / });
  card.closest(".poster-row")!.scrollLeft = 180;
  fireEvent.click(card.querySelector("strong") ?? card);
  expect(at.current).toBe("/works/w3");
  act(() => at.go(-1));
  const back = await screen.findByRole("link", { name: /^Tenet / });
  await waitFor(() => expect(document.activeElement === back).toBe(true));
  expect(back.closest(".poster-row")?.scrollLeft).toBe(180);
});

test("Back restores the same show when Continue Watching advances to another episode", async () => {
  const episode = (number: number) =>
    work("ep" + number, "Episode " + number, 2020, {
      kind: "episode",
      episode: { show: "s1", show_title: "Slow Horses", season: 1, number, next: true },
    });
  let number = 2;
  const home = () => ({
    rows: [{ kind: "continue_watching", title: "Continue Watching", items: [heat, episode(number)] }],
  });
  signedIn({
    "GET /api/v1/home": () => ({ status: 200, body: home() }),
    "POST /api/v1/play": () => ({ status: 500, body: { code: "internal", message: "Not today." } }),
  });
  const { client } = start("/");
  const card = await screen.findByRole("button", { name: /^Play Slow Horses S1 E2/ });
  card.closest(".poster-row")!.scrollLeft = 180;
  fireEvent.click(card);
  expect(at.current).toBe("/play/ep2");
  number = 3;
  act(() => {
    client.setQueryData(["home"], home());
    at.go(-1);
  });
  const next = await screen.findByRole("button", { name: /^Play Slow Horses S1 E3/ });
  await waitFor(() => expect(document.activeElement === next).toBe(true));
  expect(next.closest(".poster-row")?.scrollLeft).toBe(180);
});

test.each([
  ["movie", "Heat 1995 Resume", "Resume", { position_ms: 90_000 }, null],
  ["episode", "Slow Horses S1 E2 · Heat Resume", "Resume", { position_ms: 90_000 }, null],
  ["movie", "Heat 1995 Play", "Play", undefined, 0],
  ["episode", "Play Slow Horses S1 E2 · Heat Next episode", "Next episode", undefined, 0],
] as const)(
  "Continue Watching plays %s with label %s without a duration",
  async (kind, label, caption, resume, startMs) => {
    const item = work("w1", "Heat", 1995, {
      kind,
      resume,
      episode:
        kind === "episode" ? { show: "s1", show_title: "Slow Horses", season: 1, number: 2, next: !resume } : undefined,
    });
    const sent = signedIn({
      "GET /api/v1/home": () => ({
        status: 200,
        body: { rows: [{ kind: "continue_watching", title: "Continue Watching", items: [item] }] },
      }),
      "POST /api/v1/play": () => ({ status: 500, body: { code: "internal", message: "Not today." } }),
    });
    start("/");
    const card = await screen.findByRole("button", { name: label });
    expect(within(card).getByText(caption)).toBeTruthy();
    expect(card.querySelector("progress")).toBeNull();
    await userEvent.click(card);
    await waitFor(() =>
      expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).toMatchObject({ work: "w1", start_ms: startMs }),
    );
    // Resumed, it goes on from what it was played from: a new source would take a playlist's place.
    expect(sent.find((s) => s.route === "POST /api/v1/play")!.body).not.toHaveProperty("from");
  },
);

test("Home's Because you watched is the library's posters, and Coming soon its episodes saying when each airs", async () => {
  const silo = work("s1", "Silo", 2023, {
    kind: "show",
    backdrop: { address: "/art/silo-backdrop", width: 1920, height: 1080, hash: "cd" },
  });
  const tomorrow = new Date(Date.now() + 86_400_000);
  const airs = `${tomorrow.getFullYear()}-${String(tomorrow.getMonth() + 1).padStart(2, "0")}-${String(tomorrow.getDate()).padStart(2, "0")}`;
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [
          {
            kind: "because_you_watched",
            title: "Because you watched Heat",
            from: "w1",
            items: [work("w2", "Ronin", 1998)],
          },
          {
            kind: "coming_soon",
            title: "Coming soon",
            items: [],
            episodes: [
              { id: "e7", show: silo, title: "Old Ghosts", season: 2, number: 7, airs },
              {
                id: "e8",
                show: { ...silo, id: "s2", title: "Severance" },
                still: { address: "/art/cold-harbor", width: 1920, height: 1080, hash: "ef" },
                title: "Cold Harbor",
                season: 2,
                number: 10,
                airs,
              },
            ],
          },
        ],
      },
    }),
  });
  start("/");
  const because = (await screen.findByRole("heading", { level: 2, name: "Because you watched Heat" })).closest(
    "section",
  )!;
  expect(
    within(because)
      .getByRole("link", { name: /^Ronin/ })
      .getAttribute("href"),
  ).toBe("/works/w2");
  // A choice made for the person, not a list to open.
  expect(within(because).queryByRole("link", { name: /All|See all/ })).toBeNull();
  const coming = (await screen.findByRole("heading", { level: 2, name: "Coming soon" })).closest("section")!;
  const card = within(coming).getByRole("link", { name: "Silo S2 E7 · Old Ghosts Airs tomorrow" });
  expect(card.getAttribute("href")).toBe("/works/s1/season-2/episode-7");
  expect(within(card).getByText("Airs tomorrow")).toBeTruthy();
  // 16:9: the show's backdrop, not its poster, where the episode has no still; its still where it has.
  expect(card.querySelector("img")!.getAttribute("src")).toContain("/art/silo-backdrop");
  const still = within(coming).getByRole("link", { name: /^Severance S2 E10/ });
  expect(still.querySelector("img")!.getAttribute("src")).toContain("/art/cold-harbor");
});

test("each library row's link on Home says which library, after the words it shows", async () => {
  const library = (id: string, name: string, kind: string) => ({ id, name, kind, works: 1 });
  const items = [
    library("l1", "Movies", "movies"),
    library("l2", "Kids’ films", "movies"),
    library("l3", "Series", "shows"),
    library("l4", "Home videos", "videos"),
  ];
  const rows = items.map(({ id, name }) => ({
    kind: "recently_added",
    title: `Recently Added in ${name}`,
    library: id,
    items: [{ ...heat, id: `w-${id}` }],
  }));
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items } }),
    "GET /api/v1/home": () => ({ status: 200, body: { featured: [], rows } }),
  });
  start("/");
  for (const [id, words, name] of [
    ["l1", "All movies", "All movies in Movies"],
    ["l2", "All movies", "All movies in Kids’ films"],
    ["l3", "All shows", "All shows in Series"],
    ["l4", "See all", "See all in Home videos"],
  ]) {
    const link = await screen.findByRole("link", { name });
    expect(link.textContent).toBe(words);
    expect(link.getAttribute("href")).toBe(`/libraries/${id}`);
  }
});

test("Home features recent arrivals and keeps every Continue Watching item", async () => {
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        featured: [
          { work: heat, library: "l1" },
          { work: work("s1", "Slow Horses", 2022, { kind: "show" }), library: "l2", season: 5 },
        ],
        rows: [
          {
            kind: "continue_watching",
            title: "Continue Watching",
            items: [
              heat,
              work("w2", "Ronin", 1998, {
                resume: { position_ms: 90_000, duration_ms: 900_000 },
                poster: poster("w2"),
                backdrop: { address: "/art/ronin-backdrop", width: 1920, height: 1080, hash: "cd" },
              }),
              work("w4", "Sneakers", 1992, {
                poster: poster("w4"),
                resume: { position_ms: 120_000, duration_ms: 600_000 },
              }),
            ],
          },
          { kind: "live_tv_now", title: "Live TV now", items: [work("w9", "News", null)] },
          {
            kind: "recently_added",
            title: "Recently Added in Movies",
            library: "l1",
            items: [work("w3", "Tenet", 2020, { watched: true })],
          },
        ],
      },
    }),
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [movies, { id: "l2", name: "TV Shows", kind: "shows" }] },
    }),
  });
  const user = userEvent.setup();
  start();

  const hero = await screen.findByRole("region", { name: "Recently added" });
  expect(hero.previousElementSibling?.classList.contains("home-continue")).toBe(true);
  expect(within(hero).queryByText("A thief and a detective.")).toBeNull();
  expect(hero.querySelectorAll(".hero-copy[inert]")).toHaveLength(1);
  expect(within(hero).getByText("New in Movies")).toBeTruthy();
  expect(within(hero).getByRole("link", { name: "Details for Heat" }).getAttribute("href")).toBe("/works/w1");
  expect(within(hero).getByRole("heading", { level: 2, name: "Heat" })).toBeTruthy();
  expect(within(hero).getAllByRole("link")).toHaveLength(1);
  // All of Continue Watching, then Recently Added; a row kind the client doesn't know is skipped.
  const shelves = screen.getAllByRole("region").filter((r) => r !== hero);
  expect(shelves.map((r) => within(r).getByRole("heading").textContent)).toEqual([
    "Continue Watching",
    "Recently Added in Movies",
  ]);
  expect(within(shelves[0]!).getByRole("button", { name: /^Resume Heat / })).toBeTruthy();
  const ronin = within(shelves[0]!).getByRole("button", { name: /^Resume Ronin / });
  expect(ronin.querySelector(".resume-still img")?.getAttribute("src")).toBe("/art/ronin-backdrop");
  expect(ronin.querySelector("progress")?.value).toBe(0.1);
  const sneakers = within(shelves[0]!).getByRole("button", { name: /^Resume Sneakers / });
  expect(sneakers.querySelector(".resume-still")).toBeTruthy();
  expect(sneakers.querySelector("img")).toBeNull();
  expect(within(shelves[1]!).getByRole("link", { name: "Tenet 2020 Watched" }).getAttribute("href")).toBe("/works/w3");
  expect(within(shelves[1]!).getByRole("link", { name: "All movies in Movies" }).getAttribute("href")).toBe(
    "/libraries/l1",
  );
  expect(screen.queryByText("News")).toBeNull();
  const footer = screen.getByRole("link", { name: /Arrange Home.s rows/ });
  expect(footer.getAttribute("href")).toBe("/rows/home");
  expect(footer.closest("footer")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Add a library" })).toBeNull();
  // Only a move is announced, not the first title or a refetch.
  const live = hero.querySelector("[aria-live]")!;
  expect(live.textContent).toBe("");

  await user.click(within(hero).getByRole("button", { name: "Next title" }));
  expect(live.textContent).toMatch(/, 2 of /);
  expect(within(hero).getByText("New in TV Shows")).toBeTruthy();
  expect(within(hero).getByText("Season 5 added")).toBeTruthy();
  expect(within(hero).getByRole("link", { name: "Details for Slow Horses" }).getAttribute("href")).toBe("/works/s1");
  await user.click(within(hero).getByRole("button", { name: "Previous title" }));
  expect(within(hero).getByRole("heading", { name: "Heat" })).toBeTruthy();
});

test("Home's carousel fetches every slide's backdrop, one at a time once the one shown has come, and each new arrival's once", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  const fetched: HTMLImageElement[] = [];
  vi.stubGlobal(
    "Image",
    class extends window.Image {
      done = false;
      constructor() {
        super();
        this.addEventListener("load", () => (this.done = true));
        fetched.push(this);
      }
      override get complete() {
        return this.done;
      }
    },
  );
  const addresses = () => fetched.map((image) => image.getAttribute("src"));
  const backdrop = (id: string) => ({
    address: `/api/v1/works/${id}/artwork/backdrop?v=cd`,
    width: 1920,
    height: 1080,
    hash: "cd",
  });
  const heatBackdrop = "/api/v1/works/w1/artwork/backdrop?v=cd";
  const ronin = work("w2", "Ronin", 1998, { backdrop: backdrop("w2") });
  const tenet = work("w3", "Tenet", 2020, { backdrop: backdrop("w3") });
  const sneakers = work("w4", "Sneakers", 1992, { backdrop: backdrop("w4") });
  let asked = 0;
  signedIn({
    "GET /api/v1/home": () => {
      asked += 1;
      const featured = [heat, ronin, work("w5", "Pi", 1998), tenet];
      if (asked > 1) featured.push(sneakers);
      return { status: 200, body: { rows: [], featured: featured.map((w) => ({ work: w, library: "l1" })) } };
    },
  });
  start("/");
  const hero = await screen.findByRole("region", { name: "Recently added" });
  const shown = hero.querySelector<HTMLImageElement>("img.backdrop")!;
  expect(shown.getAttribute("src")).toBe(heatBackdrop);
  expect(shown.getAttribute("fetchpriority")).toBe("high");
  // Nothing more while the shown one comes.
  expect(fetched).toEqual([]);

  fireEvent.load(shown);
  await waitFor(() => expect(addresses()).toEqual([backdrop("w2").address]));

  // The next once that one has come.
  fireEvent.load(fetched[0]!);
  await waitFor(() => expect(addresses()).toEqual([backdrop("w2").address, backdrop("w3").address]));
  fireEvent.load(fetched[1]!);

  // A scan brings Sneakers: only its backdrop is fetched.
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(within(hero).getByText("1 / 5")).toBeTruthy());
  await vi.advanceTimersByTimeAsync(fillEvery + 1000);
  expect(addresses()).toEqual([backdrop("w2").address, backdrop("w3").address, backdrop("w4").address]);
  // As the slide will ask for it, so it's the one cached.
  expect(shown.getAttribute("sizes")).toBe("100vw");
  for (const image of fetched) {
    const address = image.getAttribute("src")!;
    expect(image.getAttribute("srcset")).toBe(shown.getAttribute("srcset")!.replaceAll(heatBackdrop, address));
    expect(image.getAttribute("sizes")).toBe("100vw");
  }

  // Left, the one still coming is let go; those come stay.
  cleanup();
  expect(fetched.map((image) => image.hasAttribute("src"))).toEqual([true, true, false]);
});

test("Home's carousel moves on past a backdrop that fails, and lets go of one whose slide has gone", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  const fetched: HTMLImageElement[] = [];
  vi.stubGlobal(
    "Image",
    class extends window.Image {
      constructor() {
        super();
        fetched.push(this);
      }
    },
  );
  const backdrop = (id: string) => ({
    address: `/api/v1/works/${id}/artwork/backdrop?v=cd`,
    width: 1920,
    height: 1080,
    hash: "cd",
  });
  const ronin = work("w2", "Ronin", 1998, { backdrop: backdrop("w2") });
  const tenet = work("w3", "Tenet", 2020, { backdrop: backdrop("w3") });
  let asked = 0;
  signedIn({
    "GET /api/v1/home": () => {
      asked += 1;
      const featured = asked > 1 ? [heat, ronin] : [heat, ronin, tenet];
      return { status: 200, body: { rows: [], featured: featured.map((w) => ({ work: w, library: "l1" })) } };
    },
  });
  start("/");
  const hero = await screen.findByRole("region", { name: "Recently added" });
  fireEvent.load(hero.querySelector("img.backdrop")!);
  await waitFor(() => expect(fetched.map((image) => image.getAttribute("src"))).toEqual([backdrop("w2").address]));

  // Ronin's fails: Tenet's is next.
  fireEvent.error(fetched[0]!);
  await waitFor(() => expect(fetched[1]?.getAttribute("src")).toBe(backdrop("w3").address));

  // A scan takes Tenet off the carousel while its backdrop comes.
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(within(hero).getByText("1 / 2")).toBeTruthy());
  expect(fetched[1]!.hasAttribute("src")).toBe(false);
  expect(fetched).toHaveLength(2);
});

test("Home's carousel stays where it is, and keeps focus on Details, as the title shown leaves it", async () => {
  const stream = events();
  const titles = [heat, work("w2", "Ronin", 1998), work("w3", "Tenet", 2020), work("w4", "Sneakers", 1992)];
  let featured = titles;
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [], featured: featured.map((w) => ({ work: w, library: "l1" })) },
    }),
  });
  start("/");
  const hero = await screen.findByRole("region", { name: "Recently added" });
  const details = (title: string) => within(hero).findByRole("link", { name: `Details for ${title}` });
  const next = within(hero).getByRole("button", { name: "Next title" });
  fireEvent.click(next);
  (await details("Ronin")).focus();

  // Ronin is watched on another screen: Tenet takes its place.
  featured = titles.filter(({ id }) => id !== "w2");
  stream.send("work_changed", { work: "w2", fields: ["watched"] });
  let tenet = await details("Tenet");
  expect(document.activeElement).toBe(tenet);
  expect(within(hero).getByText("2 / 3")).toBeTruthy();

  // Put back, it's back beside the one shown, which stays.
  featured = titles;
  stream.send("work_changed", { work: "w2", fields: ["watched"] });
  await within(hero).findByText("3 / 4");
  tenet = await details("Tenet");
  expect(document.activeElement).toBe(tenet);

  // The last to go gives way to the one before it, and takes no focus that's elsewhere.
  fireEvent.click(next);
  await details("Sneakers");
  next.focus();
  featured = titles.slice(0, 3);
  stream.send("work_changed", { work: "w4", fields: ["watched"] });
  await details("Tenet");
  expect(document.activeElement).toBe(next);

  // Two go at once, and an older one fills in: still the same place.
  featured = [titles[1]!, titles[3]!, work("w5", "Gattaca", 1997)];
  stream.send("work_changed", { work: "w3", fields: ["watched"] });
  await details("Gattaca");
  expect(within(hero).getByText("3 / 3")).toBeTruthy();
});

test.each([
  ["the first card of the row below", ["Heat", "Ronin"], me, "Ronin 1995"],
  ["the row above, with none below", ["Heat"], me, "Resume Heat"],
  ["what the page can still do, with no rows", [], me, "Add a library"],
  ["the heading, with nothing left", [], { ...me, profile: { ...me.profile, role: "member" } }, "Home"],
])("as the carousel's last title leaves with focus on Details, focus goes to %s", async (_, left, who, expected) => {
  const stream = events();
  const resume = { position_ms: 120_000, duration_ms: 600_000 };
  const [above, below] = left.map((title, i) => work(`w${i + 1}`, title, 1995, i === 0 ? { resume } : {}));
  const rows = [
    ...(above ? [{ kind: "continue_watching", title: "Continue Watching", items: [above] }] : []),
    ...(below ? [{ kind: "recently_added", title: "Recently added movies", library: "l1", items: [below] }] : []),
  ];
  let featured = [work("w9", "Tenet", 2020)];
  signedIn({
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows, featured: featured.map((w) => ({ work: w, library: "l1" })) },
    }),
  });
  start("/");
  const details = await screen.findByRole("link", { name: "Details for Tenet" });
  details.focus();
  featured = [];
  stream.send("work_changed", { work: "w9", fields: ["watched"] });
  await vi.waitFor(() => expect(details.isConnected).toBe(false));
  const at = document.activeElement;
  expect(at).not.toBe(document.body);
  expect(at?.getAttribute("aria-label") ?? at?.textContent).toContain(expected);
});

test("as a Continue Watching title leaves by itself with focus on it, focus goes to the next, else the one before", async () => {
  const stream = events();
  const going = (id: string, title: string) =>
    work(id, title, 2001, { resume: { position_ms: 60_000, duration_ms: 600_000 } });
  let items = [going("w1", "Heat"), going("w2", "Alien"), going("w3", "Tenet")];
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [{ kind: "continue_watching", title: "Continue Watching", items }] },
    }),
  });
  start("/");
  const card = (id: string) => document.querySelector<HTMLElement>(`[data-work="${id}"] :is(a, .resume-card)`);
  await waitFor(() => expect(card("w2")).not.toBeNull());
  card("w2")!.focus();
  const leaves = async (id: string) => {
    items = items.filter((item) => item.id !== id);
    stream.send("work_changed", { work: id, fields: ["watched"] });
    await waitFor(() => expect(card(id)).toBeNull());
  };
  await leaves("w2");
  expect(document.activeElement).toBe(card("w3"));
  await leaves("w3");
  expect(document.activeElement).toBe(card("w1"));
  // Focus elsewhere isn't taken.
  items = [...items, going("w4", "Dune")];
  stream.send("work_changed", { work: "w4", fields: ["watched"] });
  await waitFor(() => expect(card("w4")).not.toBeNull());
  await leaves("w4");
  expect(document.activeElement).toBe(card("w1"));
});

test("as Continue Watching's last title leaves with focus on it, focus goes to the carousel's Details, not its arrows", async () => {
  const stream = events();
  let items = [work("w1", "Heat", 1995, { resume: { position_ms: 120_000, duration_ms: 600_000 } })];
  const featured = [work("w2", "Tenet", 2020), work("w3", "Ronin", 1998)].map((w) => ({ work: w, library: "l1" }));
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [{ kind: "continue_watching", title: "Continue Watching", items }], featured },
    }),
  });
  start("/");
  const card = await screen.findByRole("button", { name: /^Resume Heat/ });
  card.focus();
  items = [];
  stream.send("work_changed", { work: "w1", fields: ["watched"] });
  await vi.waitFor(() => expect(card.isConnected).toBe(false));
  expect(document.activeElement).toBe(screen.getByRole("link", { name: "Details for Tenet" }));
});

test("Home's carousel, left alone, goes back to the newest title once newer ones push the one shown off its end", async () => {
  const stream = events();
  const [first, ...rest] = [
    work("w1", "Heat", 1995),
    work("w2", "Ronin", 1998),
    work("w3", "Tenet", 2020),
    work("w4", "Sneakers", 1992),
  ];
  let featured = [first!];
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [], featured: featured.map((w) => ({ work: w, library: "l1" })) },
    }),
  });
  start("/");
  const hero = await screen.findByRole("region", { name: "Recently added" });
  const arrive = (count: number) => {
    featured = [...rest.slice(0, count).reverse(), first!].slice(0, 3);
    stream.send("work_changed", { work: "w1", fields: ["arrived"] });
  };

  // It stays shown while it's still on the carousel.
  arrive(2);
  await within(hero).findByText("3 / 3");
  expect(within(hero).getByRole("link", { name: "Details for Heat" })).toBeTruthy();

  arrive(3);
  await within(hero).findByText("1 / 3");
  expect(within(hero).getByRole("link", { name: "Details for Sneakers" })).toBeTruthy();
});

test("An administrator who has watched all there is, and taken Home's rows off, can still put them back", async () => {
  signedIn({
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: "l1", name: "Movies", kind: "movies", works: 3 }], scan_kinds: ["movies", "shows"] },
    }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/");
  expect(await screen.findByRole("link", { name: /Arrange Home.s rows/ })).toBeTruthy();
});

test("Home's carousel lets go of a backdrop that's too slow, and waits while a slide moved to brings its own", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const fetched: HTMLImageElement[] = [];
  vi.stubGlobal(
    "Image",
    class extends window.Image {
      constructor() {
        super();
        fetched.push(this);
      }
    },
  );
  const backdrop = (id: string) => ({
    address: `/api/v1/works/${id}/artwork/backdrop?v=cd`,
    width: 1920,
    height: 1080,
    hash: "cd",
  });
  const featured = [
    heat,
    work("w2", "Ronin", 1998, { backdrop: backdrop("w2") }),
    work("w3", "Tenet", 2020, { backdrop: backdrop("w3") }),
    work("w4", "Sneakers", 1992, { backdrop: backdrop("w4") }),
  ];
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [], featured: featured.map((w) => ({ work: w, library: "l1" })) },
    }),
  });
  start("/");
  const hero = await screen.findByRole("region", { name: "Recently added" });
  fireEvent.load(hero.querySelector("img.backdrop")!);
  await waitFor(() => expect(fetched).toHaveLength(1));

  // Ronin's takes too long: it's let go, and Tenet's is next.
  await vi.advanceTimersByTimeAsync(10_000);
  expect(fetched[0]!.hasAttribute("src")).toBe(false);
  await waitFor(() =>
    expect(fetched.map((image) => image.getAttribute("src"))).toEqual([null, backdrop("w3").address]),
  );

  // Moved to Ronin, nothing more is fetched until its own has come.
  fireEvent.click(within(hero).getByRole("button", { name: "Next title" }));
  const shown = hero.querySelector<HTMLImageElement>("img.backdrop")!;
  expect(shown.getAttribute("src")).toBe(backdrop("w2").address);
  fireEvent.load(fetched[1]!);
  await vi.advanceTimersByTimeAsync(100);
  expect(fetched).toHaveLength(2);
  fireEvent.load(shown);
  await waitFor(() => expect(fetched[2]?.getAttribute("src")).toBe(backdrop("w4").address));
});

test("Play's ▾ plays from the start, just this time", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }),
    "POST /api/v1/play": () => ({ status: 500, body: { code: "internal", message: "Not today." } }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  await user.click(await screen.findByRole("button", { name: "More ways to play" }));
  await user.click(screen.getByRole("button", { name: /From the start/ }));
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(true));
  expect((sent.find((s) => s.route === "POST /api/v1/play")?.body as { start_ms: number }).start_ms).toBe(0);
});

async function withTv(run: () => Promise<void>) {
  const { startTv, stopTv } = await import("./shell/tv");
  window.history.replaceState(null, "", "/?tv");
  startTv();
  // Everything laid out with a size, as the screen draws it.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
    left: 0,
    right: 100,
    top: 100,
    bottom: 140,
    width: 100,
    height: 40,
    x: 0,
    y: 100,
    toJSON: () => ({}),
  } as DOMRect);
  try {
    await run();
  } finally {
    stopTv();
    sessionStorage.clear();
    window.history.replaceState(null, "", "/");
  }
}

test("TV entry waits for the current library section before falling back to Search", async () => {
  await withTv(async () => {
    signedIn();
    start("/libraries/l1/collections");
    const tab = await screen.findByRole("link", { name: "Collections" });
    await waitFor(() => expect(document.activeElement === tab).toBe(true));
  });
});

test("Back to an empty list restores a directional exit", async () => {
  await withTv(async () => {
    signedIn({ "GET /api/v1/my-list": () => ({ status: 200, body: { items: [], total: 0 } }) });
    start("/");
    const sidebar = await screen.findByRole("navigation", { name: "Main navigation" });
    const list = within(sidebar).getByRole("link", { name: "My List" });
    list.focus();
    await userEvent.keyboard("{Enter}");
    await screen.findByText("Your list is empty");
    const home = within(sidebar).getByRole("link", { name: "Home" });
    home.focus();
    await userEvent.keyboard("{Enter}");
    expect(at.current).toBe("/");
    act(() => at.go(-1));
    await screen.findByText("Your list is empty");
    await waitFor(() => expect(document.activeElement === list).toBe(true));
  });
});

test.each(["direct", "retry"])("empty My List returns TV focus to the sidebar after %s entry", async (entry) => {
  await withTv(async () => {
    let fail = entry === "retry";
    signedIn({
      "GET /api/v1/my-list": () =>
        fail
          ? { status: 500, body: { code: "internal", message: "List failed." } }
          : { status: 200, body: { items: [], total: 0 } },
    });
    start("/my-list");
    if (fail) {
      const retry = await screen.findByRole("button", { name: "Try again" });
      await waitFor(() => expect(document.activeElement === retry).toBe(true));
      fail = false;
      await userEvent.keyboard("{Enter}");
    }
    await screen.findByText("Your list is empty");
    await waitFor(() => expect(document.activeElement?.matches('[data-tv=rail] a[href="/my-list"]')).toBe(true));
  });
});

test("a controller with TV layout off opens the selected title on Resume", async () => {
  await withTv(async () => {
    const { setTvMode } = await import("./shell/tv");
    setTvMode(false);
    signedIn({
      "GET /api/v1/my-list": () => ({ status: 200, body: { items: [heat], total: 1 } }),
      "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }),
    });
    start("/my-list");
    const card = await screen.findByRole("link", { name: "Heat 1995" });
    document.documentElement.toggleAttribute("data-pad-focus", true);
    card.focus();
    fireEvent.click(card);
    await waitFor(() => expect(document.activeElement?.textContent).toMatch(/^Resume/));
  });
});

test("on a TV, a title's page opens with focus on Resume, not the link back", async () => {
  await withTv(async () => {
    signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }) });
    start("/works/w1");
    expect(await within(await screen.findByRole("main")).findByRole("link", { name: /Movies/ })).toBeTruthy();
    await waitFor(() => expect(document.activeElement?.textContent).toMatch(/^Resume/));
  });
});

test("TV arrows change slides on Details and stop at the ends", async () => {
  await withTv(async () => {
    signedIn({
      "GET /api/v1/home": () => ({
        status: 200,
        body: {
          featured: [
            { work: heat, library: "l1" },
            { work: work("w2", "Ronin", 1998), library: "l1" },
          ],
          rows: [],
        },
      }),
    });
    start("/");
    const first = await screen.findByRole("link", { name: "Details for Heat" });
    await waitFor(() => expect(document.activeElement === first).toBe(true));
    const pagination = vi.fn();
    document.querySelector(".feature-controls")!.addEventListener("click", pagination);
    await userEvent.keyboard("{ArrowRight}{ArrowRight}");
    expect(pagination).not.toHaveBeenCalled();
    const second = screen.getByRole("link", { name: "Details for Ronin" });
    expect(document.activeElement).toBe(second);
    expect(second.getAttribute("href")).toBe("/works/w2");
    await userEvent.keyboard("{ArrowLeft}");
    expect(document.activeElement).toBe(first);
    await userEvent.keyboard("{ArrowLeft}");
    expect(document.activeElement?.closest("[data-tv=rail]")).toBeTruthy();
    await userEvent.keyboard("{ArrowRight}");
    expect(document.activeElement).toBe(first);
  });
});

test("on a TV, retrying Home puts focus back on its first action", async () => {
  await withTv(async () => {
    let failed = true;
    signedIn({
      "GET /api/v1/home": () =>
        failed
          ? { status: 500, body: { code: "internal", message: "Home failed." } }
          : { status: 200, body: { featured: [{ work: heat, library: "l1" }], rows: [] } },
    });
    start("/");
    const retry = await screen.findByRole("button", { name: "Try again" });
    await waitFor(() => expect(document.activeElement === retry).toBe(true));
    failed = false;
    await userEvent.keyboard("{Enter}");
    const details = await screen.findByRole("link", { name: "Details for Heat" });
    await waitFor(() => expect(document.activeElement === details).toBe(true));
  });
});

test("overlapping library pages show the first copy until a refresh moves or removes it", async () => {
  let refreshed = false;
  signedIn({
    "GET /api/v1/libraries/l1/works": (_, url) => {
      const first = [work("a", "Alien", 1979), work("b", "Blade Runner", 1982)];
      const next = [work("b", "Blade Runner", 1982, { watched: true }), work("c", "Clue", 1985)];
      const items = refreshed ? [work("d", "Arrival", 2016)] : first;
      const page = url.searchParams.has("after") ? { items: next } : { next: "more", items };
      return { status: 200, body: { total: 3, ...page } };
    },
  });
  const { client } = start("/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "Show more" }));
  const titles = () => [...document.querySelectorAll(".poster-grid strong")].map((el) => el.textContent);
  await waitFor(() => expect(titles()).toEqual(["Alien", "Blade Runner", "Clue"]));
  expect(screen.getByRole("link", { name: "Blade Runner 1982" })).toBeTruthy();
  refreshed = true;
  await act(() => client.invalidateQueries({ queryKey: ["works"] }));
  await screen.findByRole("link", { name: "Blade Runner 1982 Watched" });
  expect(titles()).toEqual(["Arrival", "Blade Runner", "Clue"]);
});

test("a library is a grid of its posters, a page at a time, and an administrator scans it", async () => {
  const sent = signedIn({
    "GET /api/v1/libraries/l1/works": (_, url) => ({
      status: 200,
      body:
        url.searchParams.get("after") === "n1"
          ? { total: 3, items: [work("w3", "Tenet", 2020)] }
          : {
              total: 3,
              next: "n1",
              items: [
                work("w1", "Heat", 1995, { poster: poster("w1"), watched: true }),
                work("w2", "Home Video", null, { available: false }),
              ],
            },
    }),
    ...scanAsks().routes,
  });
  const user = userEvent.setup();
  start("/libraries/l1");

  expect(await screen.findByRole("heading", { level: 1, name: "Movies" })).toBeTruthy();
  const heatCard = await screen.findByRole("link", { name: "Heat 1995 Watched" });
  expect(heatCard.querySelector("img")?.getAttribute("src")).toBe("/api/v1/works/w1/artwork/poster?v=ab");
  // Without artwork, the missing art with its kind's icon, its title under it; unavailable, said so.
  const home = screen.getByRole("link", { name: "Home Video Unavailable" });
  expect(within(home).getAllByText("Home Video").length).toBe(1);
  expect(home.querySelector(".missing-art .missing-icon")).toBeTruthy();
  expect(screen.getByText("3 titles")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Movies" }).getAttribute("aria-current")).toBe("page");

  await user.click(screen.getByRole("button", { name: "Show more" }));
  expect(await screen.findByRole("link", { name: "Tenet 2020" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();

  await user.click(screen.getByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/libraries/l1/scan")).toBe(true);
});

const subrip = { codec: "subrip", title: null, default: false, hearing_impaired: false, picture: false };
const heatDetail = {
  id: "w1",
  kind: "movie",
  title: "Heat",
  year: 1995,
  summary: "A thief and a detective.",
  origin: "provider",
  available: true,
  watched: false,
  library: movies,
  ids: [],
  genres: [],
  credits: [],
  duration_ms: 600_000,
  resume: { position_ms: 120_000, duration_ms: 600_000 },
  copies: [
    {
      id: "c1",
      available: true,
      width: 1920,
      height: 800,
      dynamic_range: "sdr",
      audio: 1,
      subtitles: 3,
      audio_tracks: [
        { id: 1, codec: "eac3", language: "en", title: null, channels: 6, default: true, label_marks: [] },
        { id: 2, codec: "aac", language: "en", title: "Commentary", channels: 2, default: false, label_marks: [] },
      ],
      subtitle_tracks: [
        { ...subrip, id: 3, language: "en", forced: true, external: false, label_marks: ["forced"] },
        { ...subrip, id: 4, language: "fr", forced: false, external: true, label_marks: [] },
      ],
    },
    {
      id: "c2",
      available: false,
      width: 3840,
      height: 1600,
      dynamic_range: "hdr10",
      audio_tracks: [],
      subtitle_tracks: [],
      subtitles: null,
    },
  ],
  ...noFacts,
};

test("a work's page says how it will play, and plays it as chosen", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }),
    "POST /api/v1/play": () => ({ status: 500, body: { code: "internal", message: "Not today." } }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  expect(await screen.findByRole("heading", { level: 1, name: "Heat" })).toBeTruthy();
  expect(screen.getByText("A thief and a detective.")).toBeTruthy();
  expect(screen.getByText("8 min left")).toBeTruthy();
  // Its library is where it goes back to, and current in the sidebar, as the page of something in it.
  // A library opens on Recommended.
  expect((await screen.findByRole("link", { name: "Movies", current: true })).getAttribute("href")).toBe(
    "/libraries/l1/recommended",
  );
  // An administrator is told of the offline copy: only they can bring it back.
  const line = screen.getByRole("button", { name: "1080p (4K offline) · English 5.1 · English · Forced subtitles" });

  await user.click(line);
  const menu = screen.getByRole("dialog", { name: "How it plays" });
  // An offline copy is listed, and can't be chosen.
  expect((within(menu).getByRole("radio", { name: /4K/ }) as HTMLInputElement).disabled).toBe(true);
  expect(within(menu).getByText("Offline")).toBeTruthy();
  expect(within(menu).getByText("Bosh remembers the subtitles you choose for this movie.")).toBeTruthy();
  await user.click(within(menu).getByRole("radio", { name: "English Stereo · Commentary" }));
  await user.click(within(menu).getByRole("radio", { name: "French · File" }));
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "How it plays" })).toBeNull();
  expect(
    screen.getByRole("button", { name: "1080p (4K offline) · English Stereo · Commentary · French · File subtitles" }),
  ).toBeTruthy();

  await user.click(screen.getByRole("button", { name: "Resume" }));
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(true));
  const play = sent.find((s) => s.route === "POST /api/v1/play")?.body;
  // A track is its copy's: the copy is named with it.
  expect(play).toMatchObject({ work: "w1", copy: "c1", audio: 2, subtitles: 4, start_ms: null });
});

test("How it plays says nothing's remembered where there are no subtitles, as the copy and the audio aren't", async () => {
  const copies = heatDetail.copies.map((copy) => ({ ...copy, subtitle_tracks: [], subtitles: null }));
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heatDetail, copies } }) });
  start("/works/w1");
  await userEvent.click(await screen.findByRole("button", { name: "1080p (4K offline) · English 5.1" }));
  const menu = screen.getByRole("dialog", { name: "How it plays" });
  expect(within(menu).getByRole("group", { name: "Audio" })).toBeTruthy();
  expect(within(menu).queryByText(/remembers/)).toBeNull();
});

test("a work that isn't there, or that the profile doesn't see, says Nothing here, and marks nowhere in the sidebar", async () => {
  signedIn();
  start("/works/gone");
  expect(await screen.findByRole("heading", { level: 1, name: "Nothing here" })).toBeTruthy();
  expect(
    screen.getByText(
      "This address doesn't lead to anything in your libraries. Search for what you were after, or go back Home.",
    ),
  ).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Home" }).getAttribute("href")).toBe("/");
  expect(document.querySelector("nav [aria-current]")).toBeNull();
});

test("a library the profile doesn't see says Nothing here, as one that doesn't exist", async () => {
  signedIn();
  start("/libraries/hidden");
  expect(await screen.findByRole("heading", { level: 1, name: "Nothing here" })).toBeTruthy();
  expect(document.querySelector("nav [aria-current]")).toBeNull();
});

test("search finds titles as the person types, and keeps what was sent", async () => {
  const sent = signedIn({
    "GET /api/v1/search": (_, url) => ({
      status: 200,
      body: {
        titles:
          url.searchParams.get("q") === "matirx"
            ? [
                {
                  id: "w1",
                  kind: "movie",
                  title: "The Matrix",
                  year: 1999,
                  available: true,
                  watched: false,
                  poster: poster("w1"),
                },
              ]
            : [],
        people: [],
      },
    }),
  });
  // The pause that sends a search passes when it's told to: a busy computer could make one between two letters.
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  start();

  const field = await screen.findByRole("searchbox", { name: "Search" });
  await user.type(field, "matirx");
  expect(at.current).toBe("/search?q=matirx");
  // Sent once typing paused, not for each letter.
  const searches = () => sent.filter((s) => s.route === "GET /api/v1/search").length;
  expect(searches()).toBe(0);
  await act(() => vi.advanceTimersByTimeAsync(250));
  expect((await screen.findByRole("link", { name: "The Matrix 1999" })).getAttribute("href")).toBe("/works/w1");
  expect(screen.getByText("1 match")).toBeTruthy();
  expect(searches()).toBe(1);
  await user.type(field, "{Enter}");

  await user.clear(field);
  expect(at.current).toBe("/search");
  expect(await screen.findByRole("heading", { level: 1, name: "Search" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "matirx" }).getAttribute("href")).toBe("/search?q=matirx");
  const browse = screen.getByRole("region", { name: "Browse" });
  expect(within(browse).getByRole("link", { name: "Movies" }).getAttribute("href")).toBe("/libraries/l1/recommended");
  await user.click(screen.getByRole("button", { name: "Clear all" }));
  expect(screen.queryByRole("link", { name: "matirx" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Undo" }));
  expect(screen.getByRole("link", { name: "matirx" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Remove “matirx” from recent searches" }));
  expect(screen.queryByRole("link", { name: "matirx" })).toBeNull();

  await user.type(field, "zzz");
  expect(await screen.findByRole("heading", { level: 1, name: "No matches for “zzz”" })).toBeTruthy();
});

test("the shell has Settings, Account and / for search", async () => {
  signedIn();
  const user = userEvent.setup();
  start();

  expect((await screen.findByRole("link", { name: "Settings" })).getAttribute("href")).toBe("/settings");
  await user.keyboard("/");
  expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Search" }));

  await user.click(screen.getByRole("button", { name: "User menu for Sam" }));
  const menu = screen.getByRole("dialog", { name: "User menu" });
  expect(within(menu).getByText("Owner")).toBeTruthy();
  expect(within(menu).getByRole("link", { name: "Account" }).getAttribute("href")).toBe("/account");
  expect(within(menu).queryByRole("radio", { name: "Dark" })).toBeNull();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "User menu" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "User menu for Sam" }));
});

test("subtitles off leave the copy to the server", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }),
    "POST /api/v1/play": () => ({ status: 500, body: { code: "internal", message: "Not today." } }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: /^1080p/ }));
  const menu = screen.getByRole("dialog", { name: "How it plays" });
  await user.click(within(menu).getByRole("radio", { name: "Off" }));
  expect((within(menu).getByRole("radio", { name: /^Best for each device/ }) as HTMLInputElement).checked).toBe(true);
  // A track pins its copy, and the Copy choice shows it.
  await user.click(within(menu).getByRole("radio", { name: "French · File" }));
  expect((within(menu).getByRole("radio", { name: /^1080p/ }) as HTMLInputElement).checked).toBe(true);
  await user.click(within(menu).getByRole("radio", { name: "Off" }));
  await user.keyboard("{Escape}");
  await user.click(screen.getByRole("button", { name: "Resume" }));
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(true));
  expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).toMatchObject({ copy: null, subtitles: null });
});

test("other audio leaves the subtitles to the server, and says so", async () => {
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }) });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: /^1080p/ }));
  await user.click(
    within(screen.getByRole("dialog", { name: "How it plays" })).getByRole("radio", {
      name: "English Stereo · Commentary",
    }),
  );
  expect(
    screen.getByRole("button", { name: "1080p (4K offline) · English Stereo · Commentary · Subtitles as usual" }),
  ).toBeTruthy();
});

test("a watcher sees each copy in plain words, and why an offline one can't be chosen", async () => {
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }) }, member);
  const user = userEvent.setup();
  start("/works/w1");
  // The offline copy is the administrators' to fix: the line doesn't say it.
  await user.click(await screen.findByRole("button", { name: "1080p · English 5.1 · English · Forced subtitles" }));
  const menu = screen.getByRole("dialog", { name: "How it plays" });
  expect(
    within(menu)
      .getByRole("radio", { name: /^1080p/ })
      .getAttribute("aria-describedby"),
  ).toBeTruthy();
  expect(within(menu).getByText("Plays on every device")).toBeTruthy();
  expect(within(menu).getByText("Best picture, in HDR")).toBeTruthy();
  expect(within(menu).getByText("Offline: its folder can't be reached")).toBeTruthy();
  expect(within(menu).queryByText("Offline")).toBeNull();
});

test("an administrator sees each copy's HDR and audio, its size and its folder", async () => {
  const file = (path: string, size: number, available = true) => ({
    path,
    size,
    available,
    container: null,
    video_codec: null,
    width: null,
    height: null,
    bit_rate: null,
  });
  const copies = [
    { ...heatDetail.copies[0], files: [file("/media/Movies/Heat (1995)/Heat.mkv", 6_200_000_000)] },
    {
      ...heatDetail.copies[1],
      audio: 7,
      audio_tracks: [
        { id: 7, codec: "truehd", language: "en", title: null, channels: 8, default: true, label_marks: [] },
      ],
      files: [file("/media/Movies 4K/Heat (1995)/Heat.mkv", 19_600_000_000, false)],
    },
  ];
  const movies4k = { id: "l2", name: "Movies 4K", kind: "movies" };
  const settings = { country: "US", country_follows: true, language: "en", language_follows: true };
  const location = (id: string, root: string, reachable: boolean) => ({
    id,
    root,
    reachable,
    connection: "c",
    files: 1,
    last_scanned: null,
    offline_since: null,
    walk_every_hours: 24,
    missing: 0,
    holding: false,
    watched: true,
  });
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heatDetail, copies } }),
    // The 4K copy is in another library's folder.
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies, movies4k] } }),
    "GET /api/v1/libraries/l1": () => ({
      status: 200,
      body: { ...movies, ...settings, locations: [location("o1", "/media/Movies", true)] },
    }),
    "GET /api/v1/libraries/l2": () => ({
      status: 200,
      body: { ...movies4k, ...settings, locations: [location("o2", "/media/Movies 4K/", false)] },
    }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: /^1080p \(4K offline\)/ }));
  const menu = screen.getByRole("dialog", { name: "How it plays" });
  expect(within(menu).getByText("SDR · English 5.1")).toBeTruthy();
  // Its folder, once the library's are known: "Movies" isn't "Movies 4K".
  expect(
    await within(menu).findByText(
      (_, el) => el?.tagName === "SMALL" && el.textContent === "6.2\u00a0GB · /media/Movies",
    ),
  ).toBeTruthy();
  expect(within(menu).getByText("HDR10 · English 7.1")).toBeTruthy();
  const offline = await within(menu).findByText("Offline");
  await waitFor(() => expect(offline.parentElement?.textContent).toBe("19.6\u00a0GB · /media/Movies 4K/ · Offline"));
});

test("with every copy offline, an administrator's line says so rather than naming one that plays", async () => {
  const off = heatDetail.copies.map((c) => ({ ...c, available: false }));
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heatDetail, available: false, copies: off } }) });
  start("/works/w1");
  expect(
    await screen.findByRole("button", {
      name: "1080p (every copy offline) · English 5.1 · English · Forced subtitles",
    }),
  ).toBeTruthy();
});

test("several offline copies are listed in the line, and one not yet read is another copy", async () => {
  const unread = { ...heatDetail.copies[1], id: "c3", width: null, height: null };
  const sd = { ...heatDetail.copies[1], id: "c4", width: 720, height: 480 };
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...heatDetail, copies: [heatDetail.copies[0], heatDetail.copies[1], sd] },
    }),
  });
  start("/works/w1");
  expect(await screen.findByRole("button", { name: /^1080p \(4K and SD offline\) · / })).toBeTruthy();
  cleanup();
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heatDetail, copies: [heatDetail.copies[0], unread] } }),
  });
  start("/works/w1");
  expect(await screen.findByRole("button", { name: /^1080p \(another copy offline\) · / })).toBeTruthy();
  cleanup();
  // Copies named alike are named once; editions, where they differ, tell them apart.
  const theatrical = { ...heatDetail.copies[1], edition: "Theatrical" };
  const copies = (cut: string) => [heatDetail.copies[0], theatrical, { ...theatrical, id: "c5", edition: cut }];
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heatDetail, copies: copies("Theatrical") } }) });
  start("/works/w1");
  expect(await screen.findByRole("button", { name: /^1080p \(4K · Theatrical offline\) · / })).toBeTruthy();
  cleanup();
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heatDetail, copies: copies("Director's Cut") } }),
  });
  start("/works/w1");
  expect(
    await screen.findByRole("button", { name: /^1080p \(4K · Theatrical and 4K · Director's Cut offline\) · / }),
  ).toBeTruthy();
});

test("a copy chosen that has gone offline since is said to be, not every copy", async () => {
  let gone = false;
  const online = heatDetail.copies.map((c) => ({ ...c, available: true }));
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...heatDetail, copies: gone ? [online[0], { ...online[1], available: false }] : online },
    }),
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: /^1080p · / }));
  await user.click(within(screen.getByRole("dialog", { name: "How it plays" })).getByRole("radio", { name: /^4K/ }));
  await user.keyboard("{Escape}");
  gone = true;
  await act(() => client.invalidateQueries({ queryKey: ["work", "w1"] }));
  expect(await screen.findByRole("button", { name: /^4K \(offline\)/ })).toBeTruthy();
});

test("a chosen copy gone offline names the other offline copies too", async () => {
  let gone = false;
  const sd = { ...heatDetail.copies[1], id: "c4", width: 720, height: 480, available: false };
  const copies = () => [heatDetail.copies[0], { ...heatDetail.copies[1], available: !gone }, sd];
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heatDetail, copies: copies() } }) });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: /^1080p \(SD offline\) · / }));
  await user.click(within(screen.getByRole("dialog", { name: "How it plays" })).getByRole("radio", { name: /^4K/ }));
  await user.keyboard("{Escape}");
  gone = true;
  await act(() => client.invalidateQueries({ queryKey: ["work", "w1"] }));
  expect(await screen.findByRole("button", { name: "4K (offline; SD offline)" })).toBeTruthy();
});

test("an existing unscannable library never suggests a scan", async () => {
  signedIn({
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: "l2", name: "Albums", kind: "music" }], scan_kinds: ["movies", "shows"] },
    }),
    "GET /api/v1/libraries/l2/works": () => ({ status: 200, body: { total: 0, items: [] } }),
  });
  start("/libraries/l2");
  expect(await screen.findByText(/can't scan this kind/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Scan now" })).toBeNull();
});

test("an administrator can scan a shows library from its grid", async () => {
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l2", name: "Shows", kind: "shows" }] } }),
    "GET /api/v1/libraries/l2/works": () => ({ status: 200, body: { total: 0, items: [] } }),
  });
  start("/libraries/l2");
  expect(await screen.findByRole("heading", { level: 1, name: "Shows" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Scan now" })).toBeTruthy();
});

test("a library filling shows what arrives while it's scanned, and a page that failed isn't asked for again by itself", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let found = false;
  let asked = 0;
  // The end of the grid is always in view.
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(private seen: (entries: { isIntersecting: boolean }[]) => void) {}
      observe() {
        this.seen([{ isIntersecting: true }]);
      }
      disconnect() {}
    },
  );
  signedIn({
    "GET /api/v1/libraries/l1/works": (_, url) => {
      if (url.searchParams.get("after") === "n1") {
        asked += 1;
        return { status: 500, body: { code: "internal", message: "The second page broke." } };
      }
      return {
        status: 200,
        body: found ? { total: 2, next: "n1", items: [work("w1", "Heat", 1995)] } : { total: 0, items: [] },
      };
    },
  });
  start("/libraries/l1");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  expect(await screen.findByText(/Scanning; works arrive here/)).toBeTruthy();
  found = true;
  await vi.advanceTimersByTimeAsync(5000);
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  const error = await screen.findByText("The second page broke.");
  const last = screen.getByRole("link", { name: "Heat 1995" });
  const retry = screen.getByRole("button", { name: "Show more" });
  expect(last.compareDocumentPosition(error) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(error.compareDocumentPosition(retry) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  await vi.advanceTimersByTimeAsync(6000);
  expect(asked).toBe(1);
});

test("while a library is scanned only its first page is asked again, and its end refreshes every page once", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  const asked: string[] = [];
  let arrived = false;
  const sent = signedIn({
    "GET /api/v1/libraries/l1/works": (_, url) => {
      const after = url.searchParams.get("after") ?? "";
      asked.push(after);
      if (after === "n1") return { status: 200, body: { total: 2, items: [work("w2", "Ronin", 1998)] } };
      const items = arrived ? [work("w0", "Alien", 1979), work("w1", "Heat", 1995)] : [work("w1", "Heat", 1995)];
      const stops = url.searchParams.has("include_stops")
        ? [
            { value: "A", count: Number(arrived) },
            { value: "H", count: 1 },
            { value: "R", count: 1 },
          ]
        : undefined;
      return { status: 200, body: { total: items.length + 1, next: "n1", items, stops } };
    },
  });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Show more" }));
  expect(await screen.findByRole("link", { name: "Ronin 1998" })).toBeTruthy();
  asked.length = 0;

  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  arrived = true;
  await vi.advanceTimersByTimeAsync(5000);
  expect(await screen.findByRole("link", { name: "Alien 1979" })).toBeTruthy();
  await vi.advanceTimersByTimeAsync(10_000);
  expect(asked.length).toBeGreaterThanOrEqual(2);
  expect(screen.getByRole("button", { name: "A" }).hasAttribute("disabled")).toBe(false);
  expect(
    asked.every((after) => after === ""),
    "only the first page",
  ).toBe(true);
  // What was further on stays.
  expect(screen.getByRole("link", { name: "Ronin 1998" })).toBeTruthy();

  asked.length = 0;
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  stream.send("works_changed", { libraries: ["l1"], library: "l1" });
  await vi.waitFor(() => expect(asked).toEqual(["", "n1"]));
  await vi.advanceTimersByTimeAsync(20_000);
  expect(asked).toEqual(["", "n1"]);
  expect(screen.queryByText(/Scanning/)).toBeNull();
  expect(sent.some((s) => s.route.endsWith("/letters"))).toBe(false);
  expect(sent.filter((s) => s.route === "GET /api/v1/libraries/l1/works").length).toBeGreaterThan(2);
});

test("an empty library isn't asked again with no scan running", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let asked = 0;
  signedIn({
    "GET /api/v1/libraries/l1/works": () => {
      asked += 1;
      return { status: 200, body: { total: 0, items: [] } };
    },
  });
  start("/libraries/l1");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  await vi.advanceTimersByTimeAsync(60_000);
  expect(asked).toBe(1);
  // Another library's scan isn't this one's.
  stream.send("scan_started", { library: "l9", location: "o9", scan: 9 });
  await vi.advanceTimersByTimeAsync(20_000);
  expect(asked).toBe(1);
});

test("a scan asked for is queued, then scanning, then done", async () => {
  const stream = events();
  const asks = scanAsks();
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...asks.routes,
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  expect(await screen.findByText(/Scanning; works arrive here/)).toBeTruthy();
  asks.done();
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(screen.queryByText(/Scanning|A scan is queued/)).toBeNull());
});

test("a library's grid stays shown when asking again fails", async () => {
  let fail = false;
  signedIn({
    "GET /api/v1/libraries/l1/works": () =>
      fail
        ? { status: 500, body: { code: "internal", message: "Broke." } }
        : { status: 200, body: { total: 1, items: [work("w1", "Heat", 1995)] } },
  });
  const { client } = start("/libraries/l1");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  fail = true;
  await client.refetchQueries({ queryKey: ["works", "l1"] });
  expect(screen.getByRole("link", { name: "Heat 1995" })).toBeTruthy();
  // Said above it, quietly, with Retry.
  const notice = await screen.findByText("This page couldn't be brought up to date.");
  expect(notice.closest("[role=status]")?.textContent).toMatch(/Broke\./);
  fail = false;
  await userEvent.setup().click(screen.getByRole("button", { name: "Retry" }));
  await vi.waitFor(() => expect(screen.queryByText("This page couldn't be brought up to date.")).toBeNull());
  expect(screen.getByRole("link", { name: "Heat 1995" })).toBeTruthy();
});

test("Home stays shown when asking again fails, and says so", async () => {
  let fail = false;
  signedIn({
    "GET /api/v1/home": () =>
      fail
        ? { status: 500, body: { code: "internal", message: "Broke." } }
        : {
            status: 200,
            body: {
              rows: [{ kind: "recently_added", title: "Recently Added in Movies", library: "l1", items: [heat] }],
            },
          },
  });
  const { client } = start("/");
  expect(await screen.findByRole("heading", { name: "Recently Added in Movies" })).toBeTruthy();
  fail = true;
  await client.refetchQueries({ queryKey: ["home"] });
  expect(await screen.findByText("This page couldn't be brought up to date.")).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Recently Added in Movies" })).toBeTruthy();
});

test("a page asked again while the server is out of reach leaves that to the server bar", async () => {
  let gone = false;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1" } }),
    "GET /api/v1/home": () =>
      gone
        ? { status: 502, raw: "Bad gateway" }
        : {
            status: 200,
            body: {
              rows: [{ kind: "recently_added", title: "Recently Added in Movies", library: "l1", items: [heat] }],
            },
          },
  });
  const { client } = start("/");
  expect(await screen.findByRole("heading", { name: "Recently Added in Movies" })).toBeTruthy();
  gone = true;
  await client.refetchQueries({ queryKey: ["home"] });
  expect(screen.queryByText("This page couldn't be brought up to date.")).toBeNull();
});

test("Home asks again while a library is scanned, and stops at the scan's end", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let asked = 0;
  signedIn({
    "GET /api/v1/home": () => {
      asked += 1;
      return {
        status: 200,
        body: { rows: [{ kind: "recently_added", title: "Recently Added in Movies", library: "l1", items: [heat] }] },
      };
    },
  });
  start("/");
  expect(await screen.findByRole("heading", { name: "Recently Added in Movies" })).toBeTruthy();
  await vi.advanceTimersByTimeAsync(20_000);
  expect(asked).toBe(1);

  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(asked).toBeGreaterThanOrEqual(3);
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  stream.send("works_changed", { libraries: ["l1"], library: "l1" });
  await vi.waitFor(() => expect(asked).toBeGreaterThanOrEqual(4));
  const ended = asked;
  await vi.advanceTimersByTimeAsync(20_000);
  expect(asked).toBe(ended);
});

test("a stream that starts afresh says which scans are running, and reset reloads what's shown", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let asked = 0;
  signedIn({
    "GET /api/v1/home": () => {
      asked += 1;
      return {
        status: 200,
        body: { rows: [{ kind: "recently_added", title: "Recently Added in Movies", library: "l1", items: [heat] }] },
      };
    },
  });
  start("/");
  expect(await screen.findByRole("heading", { name: "Recently Added in Movies" })).toBeTruthy();
  expect(stream.opened.map((s) => s.url)).toEqual(["/api/v1/events?for_profile=p"]);
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  // `reset` forgets the scans, reloads, and the server says again which run.
  stream.send("reset");
  await vi.waitFor(() => expect(asked).toBe(2));
  await vi.advanceTimersByTimeAsync(20_000);
  expect(asked).toBe(2);
});

describe("Home with nothing on it, though its libraries have titles", () => {
  const TITLE = "You've watched everything here";
  const shows = { id: "l2", kind: "shows", name: "TV Shows" };
  /** How many of each library's titles are watched, and of those that play now, how many there are and are watched. */
  const of = (watched: Record<string, number>, items: unknown[], plays: Record<string, [number, number]> = {}) => {
    const asked = (id: string) => (_: unknown, url: URL) => {
      const seen = url.searchParams.get("watch") === "watched";
      const [playing, playedOut] = plays[id] ?? [NaN, NaN];
      const total = !url.searchParams.has("available") ? watched[id] : seen ? playedOut : playing;
      return { status: 200, body: { items: [], total } };
    };
    return signedIn({
      "GET /api/v1/libraries": () => ({ status: 200, body: { items } }),
      "GET /api/v1/libraries/l1/works": asked("l1"),
      "GET /api/v1/libraries/l2/works": asked("l2"),
      "GET /api/v1/libraries/l2/scan": () => scanStatus(),
    });
  };

  test("says it's all watched, once every library shown is", async () => {
    const stream = events();
    // Neither an empty library nor one this profile hides is asked about.
    const sent = of({ l1: 2, l2: 3 }, [
      { ...movies, works: 2 },
      { ...shows, works: 3 },
      { ...shows, id: "l3", works: 0 },
      { ...shows, id: "l4", works: 9, hidden: true },
    ]);
    start("/");
    expect(await screen.findByRole("heading", { name: TITLE })).toBeTruthy();
    expect(screen.queryByText("Titles appear as Bosh scans your libraries.")).toBeNull();
    expect(sent.some(({ route }) => /l[34]\/works/.test(route))).toBe(false);
    // More may be on the way.
    stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
    await waitFor(() => expect(screen.queryByText(TITLE)).toBeNull());
  });

  test("says it's all watched where all that isn't can't play", async () => {
    of(
      { l1: 2, l2: 0 },
      [
        { ...movies, works: 3 },
        { ...shows, works: 1 },
      ],
      { l1: [2, 2], l2: [0, 0] },
    );
    start("/");
    expect(await screen.findByRole("heading", { name: TITLE })).toBeTruthy();
  });

  test.each<[string, Record<string, number>, number | null, Record<string, [number, number]>]>([
    ["one title that plays isn't watched", { l1: 2, l2: 2 }, 3, { l2: [3, 2] }],
    ["nothing plays, or was watched", { l1: 0, l2: 0 }, 3, { l1: [0, 0], l2: [0, 0] }],
    ["nothing plays, though one that can't was watched", { l1: 1, l2: 0 }, 3, { l1: [0, 0], l2: [0, 0] }],
    ["a library's titles couldn't be counted", { l1: 2, l2: 3 }, null, {}],
  ])("says what it did where %s", async (_, watched, works, plays) => {
    of(
      watched,
      [
        { ...movies, works: 2 },
        { ...shows, works },
      ],
      plays,
    );
    start("/");
    expect(await screen.findByRole("heading", { name: "Nothing here yet" })).toBeTruthy();
    expect(screen.getByText("Titles appear as Bosh scans your libraries.")).toBeTruthy();
    expect(screen.queryByText(TITLE)).toBeNull();
  });

  test("keeps what it says while that's asked, as a scan ends, and if it can't be read again", async () => {
    const stream = events();
    let works = 2;
    let answer: () => Promise<{ status: number; body: unknown }> = async () => ({
      status: 200,
      body: { items: [], total: 2 },
    });
    signedIn({
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ ...movies, works }] } }),
      "GET /api/v1/libraries/l1/works": () => answer(),
    });
    start("/");
    expect(await screen.findByRole("heading", { name: TITLE })).toBeTruthy();
    // An answer that can't be read again is as it was.
    let asked = 0;
    answer = async () => ((asked += 1), { status: 500, body: { code: "internal", message: "No." } });
    stream.send("works_changed", { libraries: ["l1"], library: "l1" });
    await waitFor(() => expect(asked).toBeGreaterThan(0));
    await act(async () => {});
    expect(screen.getByRole("heading", { name: TITLE })).toBeTruthy();
    // Nor does it say otherwise while a count that changed is asked for.
    works = 1;
    asked = 0;
    answer = () => ((asked += 1), new Promise(() => {}));
    stream.send("library_changed", { library: "l1" });
    await waitFor(() => expect(asked).toBeGreaterThan(0));
    expect(screen.getByRole("heading", { name: TITLE })).toBeTruthy();
  });

  test("keeps the button with focus as a scan ends", async () => {
    const stream = events();
    signedIn({
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ ...movies, works: 2 }] } }),
      "GET /api/v1/libraries/l1/works": () => new Promise(() => {}),
      "GET /api/v1/libraries/l1/scan": () => scanStatus(),
    });
    start("/");
    await waitFor(() => expect(document.querySelector("[data-start-wait]")).toBeTruthy());
    stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
    const add = await screen.findByRole("button", { name: "Add a library" });
    add.focus();
    stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
    await act(async () => {});
    expect(document.activeElement).toBe(add);
    expect(add.isConnected).toBe(true);
  });

  test("says nothing yet as a first scan ends, its line gone, until that's known", async () => {
    const stream = events();
    let scanning = true;
    signedIn({
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ ...movies, works: 2 }] } }),
      "GET /api/v1/libraries/l1/works": () => new Promise(() => {}),
      "GET /api/v1/libraries/l1/scan": () => scanStatus({ scanning, first: scanning }),
    });
    start("/");
    await waitFor(() => expect(document.querySelector("[data-start-wait]")).toBeTruthy());
    stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
    await waitFor(() => expect(document.querySelector(".getting-ready")).toBeTruthy());
    expect(screen.queryByText("Nothing here yet")).toBeNull();
    scanning = false;
    stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
    await waitFor(() => expect(document.querySelector("[data-start-wait]")).toBeTruthy());
    expect(screen.queryByText("Nothing here yet")).toBeNull();
  });

  test("says what it did in empty libraries", async () => {
    const sent = of({}, [{ ...movies, works: 0 }]);
    start("/");
    expect(await screen.findByRole("heading", { name: "Nothing here yet" })).toBeTruthy();
    expect(sent.some(({ route }) => route.endsWith("/works"))).toBe(false);
  });
});

test("a stream the browser gives up on is opened again from the last event seen", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  signedIn();
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("library_changed", { library: "l1" });
  const last = stream.seq;
  stream.giveUp();
  expect(stream.opened).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(reopenAfter);
  expect(stream.opened.map((s) => s.url)).toEqual([
    "/api/v1/events?for_profile=p",
    `/api/v1/events?after=${last}&for_profile=p`,
  ]);
});

test("the stream is opened again from the last event of any kind, waiting longer each time it's refused", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  signedIn();
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.opened[0]!.dispatchEvent(new Event("open"));
  stream.send("library_changed", { library: "l1" });
  stream.send("connection_health", { connection: "c1", health: null });
  const last = stream.seq;
  // Dropped after it opened: tried again soon, from the last event.
  stream.giveUp();
  await vi.advanceTimersByTimeAsync(reopenAfter);
  expect(stream.opened.at(-1)?.url).toBe(`/api/v1/events?after=${last}&for_profile=p`);
  // Refused before it opens, again and again: each wait is twice the last.
  stream.giveUp();
  await vi.advanceTimersByTimeAsync(reopenAfter * 2 - 100);
  expect(stream.opened).toHaveLength(2);
  await vi.advanceTimersByTimeAsync(100);
  expect(stream.opened).toHaveLength(3);
  stream.giveUp();
  await vi.advanceTimersByTimeAsync(reopenAfter * 4 - 100);
  expect(stream.opened).toHaveLength(3);
  await vi.advanceTimersByTimeAsync(100);
  expect(stream.opened).toHaveLength(4);
  expect(stream.opened.at(-1)?.url).toBe(`/api/v1/events?after=${last}&for_profile=p`);
});

test("a stream refused because the session ended leads to sign-in", async () => {
  const stream = events();
  let signedOut = false;
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () =>
      signedOut ? { status: 401, body: { code: "unauthorized", message: "Sign in." } } : { status: 200, body: me },
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  signedOut = true;
  stream.giveUp();
  await vi.waitFor(() => expect(at.current).toBe("/sign-in"));
});

test("a hidden page lets its stream go, and opens it again from where it was when it's shown", async () => {
  const stream = events();
  let hidden = false;
  vi.spyOn(document, "visibilityState", "get").mockImplementation(() => (hidden ? "hidden" : "visible"));
  signedIn();
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("library_changed", { library: "l1" });
  hidden = true;
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  expect(stream.opened[0]!.readyState).toBe(2);
  hidden = false;
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  expect(stream.opened.map((s) => s.url)).toEqual([
    "/api/v1/events?for_profile=p",
    `/api/v1/events?after=${stream.seq}&for_profile=p`,
  ]);
});

test("a page left for another address lets its stream go, and opens it again from where it was if it's shown again", async () => {
  const stream = events();
  signedIn();
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("library_changed", { library: "l1" });
  // Left by a full load: the browser may keep the page, to show again on Back.
  act(() => void globalThis.dispatchEvent(new Event("pagehide")));
  expect(stream.opened[0]!.readyState).toBe(2);
  expect(stream.opened).toHaveLength(1);
  act(() => void globalThis.dispatchEvent(new Event("pageshow")));
  expect(stream.opened.map((s) => s.url)).toEqual([
    "/api/v1/events?for_profile=p",
    `/api/v1/events?after=${stream.seq}&for_profile=p`,
  ]);
});

test("a page left before its stream said anything asks again for what it shows when it's shown again", async () => {
  const stream = events();
  let asked = 0;
  signedIn({
    "GET /api/v1/home": () => {
      asked += 1;
      return { status: 200, body: { rows: [] } };
    },
  });
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  expect(asked).toBe(1);
  act(() => {
    globalThis.dispatchEvent(new Event("pagehide"));
    globalThis.dispatchEvent(new Event("pageshow"));
  });
  // Afresh, as it can't say what it missed: what's shown is asked for again.
  expect(stream.opened.map((s) => s.url)).toEqual(["/api/v1/events?for_profile=p", "/api/v1/events?for_profile=p"]);
  await vi.waitFor(() => expect(asked).toBe(2));
});

test("nothing opens the stream of a page that was left, until it's shown again", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let down = false;
  signedIn({
    "GET /api/v1/server": () => (down ? { status: 502, raw: "Bad gateway" } : { status: 200, body: { version: "1" } }),
  });
  const { client } = start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  // Dropped, and left while the next try waits.
  stream.giveUp();
  act(() => void globalThis.dispatchEvent(new Event("pagehide")));
  await vi.advanceTimersByTimeAsync(reopenAtMost * 2);
  // Neither the server coming back nor the browser back online opens it.
  down = true;
  await client.refetchQueries({ queryKey: ["server"] });
  down = false;
  await client.refetchQueries({ queryKey: ["server"] });
  act(() => void globalThis.dispatchEvent(new Event("online")));
  expect(stream.opened).toHaveLength(1);
  // Shown again: at once, the one stream.
  act(() => void globalThis.dispatchEvent(new Event("pageshow")));
  expect(stream.opened).toHaveLength(2);
  await vi.advanceTimersByTimeAsync(reopenAtMost);
  expect(stream.opened).toHaveLength(2);
});

test("a page left and shown again without pageshow opens its stream all the same", async () => {
  const stream = events();
  let hidden = false;
  vi.spyOn(document, "visibilityState", "get").mockImplementation(() => (hidden ? "hidden" : "visible"));
  signedIn();
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("library_changed", { library: "l1" });
  hidden = true;
  act(() => {
    globalThis.dispatchEvent(new Event("pagehide"));
    document.dispatchEvent(new Event("visibilitychange"));
  });
  hidden = false;
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  expect(stream.opened.map((s) => s.url)).toEqual([
    "/api/v1/events?for_profile=p",
    `/api/v1/events?after=${stream.seq}&for_profile=p`,
  ]);
  // A late pageshow opens no second one.
  act(() => void globalThis.dispatchEvent(new Event("pageshow")));
  expect(stream.opened).toHaveLength(2);
});

test("a page shown as it first loads keeps its one stream", async () => {
  const stream = events();
  signedIn();
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  act(() => void globalThis.dispatchEvent(new Event("pageshow")));
  expect(stream.opened).toHaveLength(1);
  expect(stream.opened[0]!.readyState).toBe(1);
});

test("a page left after it signed out opens nothing when it's shown again", async () => {
  const stream = events();
  signedIn();
  start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  cleanup();
  act(() => {
    globalThis.dispatchEvent(new Event("pagehide"));
    globalThis.dispatchEvent(new Event("pageshow"));
  });
  expect(stream.opened).toHaveLength(1);
});

test("a scan asked for while another ran stays queued until one that starts after it ends", async () => {
  const stream = events();
  const asks = scanAsks();
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...asks.routes,
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  asks.done();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test("a scan of a library with several folders stays queued until the last folder's has ended", async () => {
  const stream = events();
  // The second folder's scan waits while the first's runs.
  let queued = true;
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    "POST /api/v1/libraries/l1/scan": () => ({ status: 202, body: {} }),
    "GET /api/v1/libraries/l1/scan": () => scanStatus({ queued }),
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(screen.queryByText(/Scanning/)).toBeNull());
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  queued = false;
  stream.send("scan_started", { library: "l1", location: "o2", scan: 2 });
  stream.send("scan_finished", { library: "l1", location: "o2", scan: 2 });
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test("a scan's end missed, or come before its job's, doesn't leave it queued", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  const asks = scanAsks();
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...asks.routes,
  });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  // It ran while the stream was away, which comes back with `reset`.
  asks.done();
  stream.send("reset", {});
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());

  // Its end comes while its job is still ending: it's queued until the
  // stream says its job has left the queue, with no timer asked.
  await user.click(screen.getByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await vi.advanceTimersByTimeAsync(100);
  expect(screen.getByText(/A scan is queued/)).toBeTruthy();
  asks.done();
  await vi.advanceTimersByTimeAsync(60_000);
  expect(screen.getByText(/A scan is queued/)).toBeTruthy();
  stream.send("scan_queued", { library: "l1", queued: false });
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test("a member's scans come without their folder, and still show", async () => {
  const stream = events();
  signedIn({ "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }) }, member);
  start("/libraries/l1");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  stream.send("scan_started", { library: "l1", scan: 1 });
  stream.send("scan_started", { library: "l1", scan: 2 });
  expect(await screen.findByText(/Scanning; works arrive here/)).toBeTruthy();
  stream.send("scan_finished", { library: "l1", scan: 1 });
  expect(await screen.findByText(/Scanning; works arrive here/)).toBeTruthy();
  stream.send("scan_finished", { library: "l1", scan: 2 });
  await vi.waitFor(() => expect(screen.queryByText(/Scanning/)).toBeNull());
});

test("a library's works changing after their scan refreshes the pages showing them", async () => {
  const stream = events();
  let title = "Heat";
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 1, items: [work("w1", title, 1995)] } }),
  });
  start("/libraries/l1");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  title = "Heat, la traque";
  stream.send("works_changed", { libraries: ["l1"] });
  expect(await screen.findByRole("link", { name: "Heat, la traque 1995" })).toBeTruthy();
});

test("one change naming several libraries refreshes each one's pages, once", async () => {
  const stream = events();
  let title = "Heat";
  let asked = 0;
  signedIn({
    "GET /api/v1/libraries/l1/works": () => {
      asked += 1;
      return { status: 200, body: { total: 1, items: [work("w1", title, 1995)] } };
    },
  });
  start("/libraries/l1");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  const before = asked;
  title = "Heat (new poster)";
  stream.send("works_changed", { libraries: ["l2"] });
  stream.send("works_changed", { libraries: [] });
  stream.send("works_changed", { libraries: ["l2", "l1"] });
  expect(await screen.findByRole("link", { name: "Heat (new poster) 1995" })).toBeTruthy();
  expect(asked).toBe(before + 1);
});

test("a change naming no libraries refreshes every library's pages", async () => {
  const stream = events();
  let title = "Heat";
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 1, items: [work("w1", title, 1995)] } }),
  });
  start("/libraries/l1");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  title = "Heat (new poster)";
  stream.send("works_changed", {});
  expect(await screen.findByRole("link", { name: "Heat (new poster) 1995" })).toBeTruthy();
});

test("a scan that starts and ends before the ask's answer comes isn't left queued", async () => {
  const stream = events();
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    "POST /api/v1/libraries/l1/scan": () => {
      // The job runs at once: the stream says so before the answer.
      stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
      stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
      return { status: 202, body: {} };
    },
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  await vi.waitFor(() =>
    expect(screen.getByRole("button", { name: "Scan now" }).getAttribute("aria-busy")).not.toBe("true"),
  );
  // Once the server says so.
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test("a second ask while the first's scan runs stays queued after it", async () => {
  const stream = events();
  const asks = scanAsks();
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...asks.routes,
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await user.click(screen.getByRole("button", { name: "Scan now" }));
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  asks.done();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test("a stream waiting to be tried again is tried at once when the server comes back, and keeps its time over a hidden spell", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let hidden = false;
  let down = false;
  vi.spyOn(document, "visibilityState", "get").mockImplementation(() => (hidden ? "hidden" : "visible"));
  signedIn({
    "GET /api/v1/server": () => (down ? { status: 502, raw: "Bad gateway" } : { status: 200, body: { version: "1" } }),
  });
  const { client } = start("/");
  expect(await screen.findByText("Nothing here yet")).toBeTruthy();
  // Refused twice: the next try waits 10 seconds.
  stream.giveUp();
  await vi.advanceTimersByTimeAsync(reopenAfter);
  stream.giveUp();
  expect(stream.opened).toHaveLength(2);
  // Hidden and shown again meanwhile, as the browser says it: still
  // waiting, though the page asks the server again on its return.
  const visibility = () => act(() => void document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
  hidden = true;
  visibility();
  hidden = false;
  visibility();
  await vi.advanceTimersByTimeAsync(100);
  await client.refetchQueries({ queryKey: ["server"] });
  expect(stream.opened).toHaveLength(2);
  // The server out of reach, then back: tried now.
  down = true;
  await client.refetchQueries({ queryKey: ["server"] });
  down = false;
  await client.refetchQueries({ queryKey: ["server"] });
  expect(stream.opened).toHaveLength(3);
});

test("a scan that starts and ends between two renders still ends the ask", async () => {
  const stream = events();
  const asks = scanAsks();
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...asks.routes,
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  // Both at once, as a stream opened again sends what it missed.
  asks.done();
  act(() => {
    stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
    stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  });
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test.each([
  ["its end", "scan_finished", { library: "l1", location: "o1", scan: 1 }],
  ["the stream coming back after a gap", "reset", {}],
])("a scan over before the first answer about it still ends the ask: %s", async (_said, event, data) => {
  const stream = events();
  const first = held();
  let asked = 0;
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    "POST /api/v1/libraries/l1/scan": () => ({ status: 202, body: {} }),
    "GET /api/v1/libraries/l1/scan": async (body, url) => ((asked += 1) === 1 ? first.route(body, url) : scanStatus()),
  });
  start("/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  await first.sent();
  stream.send(event, data);
  await first.answer(scanStatus({ queued: true }));
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test("a failed ask stays said when another scan ends, and a library's other locations' scans running count", async () => {
  const stream = events();
  let refuse = true;
  const asks = scanAsks();
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...asks.routes,
    "POST /api/v1/libraries/l1/scan": () =>
      refuse
        ? { status: 500, body: { code: "internal", message: "No scan today." } }
        : asks.routes["POST /api/v1/libraries/l1/scan"](),
  });
  const user = userEvent.setup();
  start("/libraries/l1");
  await user.click(await screen.findByRole("button", { name: "Scan now" }));
  expect(await screen.findByText("No scan today.")).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  expect(screen.getByText("No scan today.")).toBeTruthy();

  // Two of its locations scanned when it's asked: both end before its own.
  refuse = false;
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_started", { library: "l1", location: "o2", scan: 2 });
  await user.click(screen.getByRole("button", { name: "Scan now" }));
  // Said as Scanning while they run.
  expect(await screen.findByText(/Scanning; works arrive here/)).toBeTruthy();
  await vi.waitFor(() => expect(screen.queryByText("No scan today.")).toBeNull());
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "o2", scan: 2 });
  expect(await screen.findByText(/A scan is queued/)).toBeTruthy();
  asks.done();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(screen.queryByText(/A scan is queued/)).toBeNull());
});

test("a first page that failed while a library was scanned isn't held against it once the scan has ended", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let fail = false;
  signedIn({
    "GET /api/v1/libraries/l1/works": () =>
      fail
        ? { status: 500, body: { code: "internal", message: "Broke." } }
        : { status: 200, body: { total: 1, items: [work("w1", "Heat", 1995)] } },
  });
  start("/libraries/l1");
  expect(await screen.findByRole("link", { name: "Heat 1995" })).toBeTruthy();
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  fail = true;
  await vi.advanceTimersByTimeAsync(5000);
  expect(await screen.findByText("This page couldn't be brought up to date.")).toBeTruthy();
  fail = false;
  stream.send("scan_finished", { library: "l1", location: "o1", scan: 1 });
  await vi.waitFor(() => expect(screen.queryByText("This page couldn't be brought up to date.")).toBeNull());
});

test("a library changed elsewhere is shown as it is now", async () => {
  const stream = events();
  let name = "Movies";
  signedIn({ "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ ...movies, name }] } }) });
  start("/");
  expect(await screen.findByRole("link", { name: "Movies" })).toBeTruthy();
  name = "Films";
  stream.send("library_changed", { library: "l1" });
  expect(await screen.findByRole("link", { name: "Films" })).toBeTruthy();
});

test("Home doesn't keep asking with no libraries", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let asked = 0;
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => {
      asked += 1;
      return { status: 200, body: { rows: [] } };
    },
  });
  start("/");
  expect(await screen.findByText("Nothing to watch yet")).toBeTruthy();
  const first = asked;
  await vi.advanceTimersByTimeAsync(20_000);
  expect(asked).toBe(first);
});

test("an administrator can add another library from an empty Home", async () => {
  signedIn({ "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }) });
  start("/");
  expect(await screen.findByRole("button", { name: "Add a library" })).toBeTruthy();
  expect(screen.queryByRole("link", { name: /Arrange Home.s rows/ })).toBeNull();
});

test("a work's page stays shown when asking again fails", async () => {
  let fail = false;
  signedIn({
    "GET /api/v1/works/w1": () =>
      fail
        ? { status: 500, body: { code: "internal", message: "Broke." } }
        : { status: 200, body: { ...heat, library: movies, ...noFacts, copies: [] } },
  });
  const { client } = start("/works/w1");
  expect(await screen.findByRole("heading", { level: 1, name: "Heat" })).toBeTruthy();
  fail = true;
  await client.refetchQueries({ queryKey: ["work", "w1"] });
  expect(screen.getByRole("heading", { level: 1, name: "Heat" })).toBeTruthy();
  expect(await screen.findByText("This page couldn't be brought up to date.")).toBeTruthy();
});

test("a shelf offers its arrows once what arrives makes it overflow", () => {
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(300);
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) {
    return this.children.length * 200;
  });
  const shelf = (n: number) => (
    <MemoryRouter>
      <Shelf title="Row">
        {Array.from({ length: n }, (_, i) => (
          <span key={i} />
        ))}
      </Shelf>
    </MemoryRouter>
  );
  const { rerender } = render(shelf(1));
  expect(screen.queryByRole("button", { name: "On in Row" })).toBeNull();
  rerender(shelf(3));
  expect(screen.getByRole("button", { name: "On in Row" })).toBeTruthy();
});

test("Home says when its libraries can't be listed", async () => {
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 500, body: { code: "internal", message: "The libraries broke." } }),
  });
  start("/");
  expect((await screen.findByRole("alert")).textContent).toMatch(/The libraries broke\./);
});

test("a work waiting for a match is badged Not matched for administrators; to others its details are on the way", async () => {
  const routes = {
    "GET /api/v1/libraries/l1/works": () => ({
      status: 200,
      body: {
        total: 3,
        items: [
          work("w1", "Beast", 2026, { origin: "unidentified" }),
          work("w2", "Heat", 1995),
          work("w3", "Ronin", 1998, { origin: "unidentified" }),
        ],
      },
    }),
    // Ronin hasn't been tried yet: it's on its way to a match, not waiting.
    "GET /api/v1/libraries/needs-match": () => ({
      status: 200,
      body: {
        total: 1,
        items: [
          {
            id: "w1",
            library: { id: "l1", name: "Movies" },
            title: "Beast",
            year: 2026,
            path: "/media/Movies/Beast (2026)/Beast.mkv",
            parsed: { title: "Beast" },
            files: 1,
            alike: 0,
            tried: "2026-11-24T09:31:00Z",
            candidates: [],
          },
        ],
      },
    }),
  };
  signedIn(routes);
  start("/libraries/l1");
  const beast = await screen.findByRole("link", { name: "Beast 2026 · Not matched yet" });
  expect(within(beast).getByText("Not matched")).toBeTruthy();
  expect(within(beast).getByText("2026 · Not matched yet")).toBeTruthy();
  const heat = screen.getByRole("link", { name: "Heat 1995" });
  expect(within(heat).queryByText("Not matched")).toBeNull();
  const ronin = screen.getByRole("link", { name: "Ronin 1998 · Waiting for its details" });
  expect(within(ronin).queryByText("Not matched")).toBeNull();
  cleanup();

  // A list asked for before Beast was matched doesn't badge it once it is.
  signedIn({
    ...routes,
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 1, items: [work("w1", "Beast", 2026)] } }),
  });
  start("/libraries/l1");
  const matched = await screen.findByRole("link", { name: "Beast 2026" });
  expect(within(matched).queryByText("Not matched")).toBeNull();
  cleanup();

  signedIn(routes, member);
  start("/libraries/l1");
  const theirs = await screen.findByRole("link", { name: "Beast 2026 · Waiting for its details" });
  expect(within(theirs).queryByText("Not matched")).toBeNull();
  expect(within(theirs).getByText("2026 · Waiting for its details")).toBeTruthy();
});

test("Search includes matching collections and only the profile's matching playlists", async () => {
  signedIn({
    "GET /api/v1/search": () => ({ status: 200, body: { titles: [], people: [] } }),
    "GET /api/v1/libraries/l1/collections": (_, url) => ({
      status: 200,
      body: {
        items:
          url.searchParams.get("q") === "night" ? [{ id: "c1", title: "Late Night", library: "l1", count: 2 }] : [],
      },
    }),
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: {
        items: [
          { id: "p1", title: "Film Night", count: 1, covers: [] },
          { id: "p2", title: "Morning", count: 1, covers: [] },
          { id: "p3", title: "Níght Owls, late", count: 1, covers: [] },
        ],
      },
    }),
  });
  start("/search?q=night");
  expect((await screen.findByRole("link", { name: /Late Night/ })).getAttribute("href")).toBe("/collections/c1");
  expect((await screen.findByRole("link", { name: /Film Night/ })).getAttribute("href")).toBe("/playlists/p1");
  // Its accents aside, as titles and collections are found.
  expect(screen.getByRole("link", { name: /Níght Owls/ }).getAttribute("href")).toBe("/playlists/p3");
  expect(screen.queryByText("Morning")).toBeNull();
  await userEvent.click(screen.getByRole("link", { name: /Playlists 2/ }));
  await userEvent.click(screen.getByRole("link", { name: /Film Night/ }));
  expect(at.state).toMatchObject({ searchFrom: "/search?q=night&kind=playlists" });
});

test("a slow playlist search never flashes results from other categories", async () => {
  signedIn({
    "GET /api/v1/search": () => ({ status: 200, body: { titles: [heat], people: [] } }),
    "GET /api/v1/playlists": () => ({
      status: 200,
      body: { items: [{ id: "p1", title: "Heat wave", count: 1, covers: [] }] },
    }),
  });
  const serveRequest = globalThis.fetch;
  let release!: () => void;
  const waiting = new Promise<void>((resolve) => {
    release = resolve;
  });
  vi.stubGlobal("fetch", async (request: Request) => {
    if (new URL(request.url).pathname === "/api/v1/playlists") await waiting;
    return serveRequest(request);
  });
  const { client } = start("/search?q=heat&kind=playlists");
  await waitFor(() => expect(client.getQueryState(["search", "heat"])?.status).toBe("success"));
  expect(screen.queryByRole("link", { name: /^Heat 1995/ })).toBeNull();
  expect(screen.getByText(/Searching for/)).toBeTruthy();
  release();
  expect(await screen.findByRole("link", { name: /Heat wave/ })).toBeTruthy();
});

test("a result returns to its filtered search and restores focus", async () => {
  signedIn({
    "GET /api/v1/search": () => ({
      status: 200,
      body: { titles: [heat], people: [{ id: "p1", name: "Heather", role: "cast", works: 1 }] },
    }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: heatDetail }),
  });
  const user = userEvent.setup();
  start("/search?q=heat&kind=titles");
  await user.click(await screen.findByRole("link", { name: /^Heat 1995/ }));
  const back = await screen.findByRole("link", { name: "Search results" });
  expect(back.getAttribute("href")).toBe("/search?q=heat&kind=titles");
  await user.click(back);
  const result = await screen.findByRole("link", { name: /^Heat 1995/ });
  await waitFor(() => expect(document.activeElement === result).toBe(true));
  expect(at.current).toBe("/search?q=heat&kind=titles");
});

test("search offers the kinds it found, with their counts, when there's more than one", async () => {
  signedIn({
    "GET /api/v1/search": (_, url) => ({
      status: 200,
      body:
        url.searchParams.get("q") === "heat"
          ? {
              titles: [{ id: "w1", kind: "movie", title: "Heat", year: 1995, available: true, watched: false }],
              people: [{ id: "p1", name: "Heather Graham", works: 1, role: "cast" }],
            }
          : {
              titles: [{ id: "w1", kind: "movie", title: "Heat", year: 1995, available: true, watched: false }],
              people: [],
            },
    }),
  });
  const user = userEvent.setup();
  start("/search?q=heat");
  const kinds = await screen.findByRole("navigation", { name: "Show" });
  expect(
    within(kinds)
      .getAllByRole("link")
      .map((l) => l.textContent),
  ).toEqual(["All 2", "Movies 1", "People 1"]);
  expect(within(kinds).getByRole("link", { name: "All 2" }).getAttribute("aria-current")).toBe("page");
  expect(screen.getByRole("region", { name: "Movies" })).toBeTruthy();
  expect(screen.getByText("2 matches")).toBeTruthy();

  await user.click(within(kinds).getByRole("link", { name: "People 1" }));
  expect(at.current).toBe("/search?q=heat&kind=people");
  expect(screen.queryByRole("region", { name: "Movies" })).toBeNull();
  expect(screen.getByRole("region", { name: "People" })).toBeTruthy();
  expect(screen.getByText("1 of 2 matches")).toBeTruthy();
  expect(within(kinds).getByRole("link", { name: "People 1" }).getAttribute("aria-current")).toBe("page");
  // A person's page goes back to the kind chosen.
  await user.click(screen.getByRole("link", { name: /^Heather Graham/ }));
  expect(at.state).toMatchObject({ from: { href: "/search?q=heat&kind=people", label: "Search" } });
  cleanup();

  // One kind found: nothing to choose between.
  start("/search?q=heath");
  expect(await screen.findByRole("region", { name: "Movies" })).toBeTruthy();
  expect(screen.queryByRole("navigation", { name: "Show" })).toBeNull();
});

test("a search that finds nothing offers Edit search, back in the field with its words chosen", async () => {
  signedIn({ "GET /api/v1/search": () => ({ status: 200, body: { titles: [], people: [] } }) });
  const user = userEvent.setup();
  start("/search?q=zzz");
  expect(await screen.findByRole("heading", { level: 1, name: "No matches for “zzz”" })).toBeTruthy();
  const field = screen.getByRole("searchbox", { name: "Search" }) as HTMLInputElement;
  await user.click(screen.getByRole("button", { name: "Edit search" }));
  expect(document.activeElement).toBe(field);
  expect(field.value.slice(field.selectionStart ?? 0, field.selectionEnd ?? 0)).toBe(field.value);
  expect(screen.getByRole("link", { name: "Go to Home" }).getAttribute("href")).toBe("/");
});

test("a library jump skips empty letters, focuses the match and keeps earlier titles reachable", async () => {
  const user = userEvent.setup();
  const requests: string[] = [];
  const sent = signedIn({
    "GET /api/v1/libraries/l1/works": (_, url) => {
      requests.push(url.search);
      const stops =
        url.searchParams.get("sort") === "duration"
          ? []
          : url.searchParams.has("sort")
            ? [
                { value: "2020", count: 1 },
                { value: "1995", count: 1 },
              ]
            : [
                { value: "H", count: 1 },
                { value: "I", count: 0 },
                { value: "T", count: 1 },
              ];
      const page = url.searchParams.has("from")
        ? { start: 1, total: 2, previous: "earlier", items: [work("w2", "Tenet", 2020)] }
        : { start: 0, total: 2, next: "more", items: [heat] };
      return { status: 200, body: { ...page, stops: url.searchParams.has("include_stops") ? stops : undefined } };
    },
  });
  const { client } = start("/libraries/l1?watch=started");
  const bar = await screen.findByRole("group", { name: "Jump to a title" });
  expect(requests).toHaveLength(1);
  expect(requests[0]).toContain("include_stops=true");
  const letter = (name: string) => within(bar).getByRole("button", { name });
  expect(letter("I").hasAttribute("disabled")).toBe(true);
  letter("H").focus();
  await user.keyboard("{ArrowRight}");
  expect(document.activeElement).toBe(letter("T"));
  await user.keyboard("{Home}");
  expect(document.activeElement).toBe(letter("H"));
  await user.keyboard("{End}{Enter}");
  const target = await screen.findByRole("link", { name: "Tenet 2020" });
  await waitFor(() => expect(document.activeElement).toBe(target));
  expect(requests.at(-1)).toContain("from=T");
  await user.click(screen.getByRole("button", { name: "Show earlier titles" }));
  await screen.findByRole("link", { name: /Heat 1995/ });
  expect(requests.at(-1)).toContain("before=earlier");
  expect(document.activeElement).toBe(screen.getByRole("link", { name: /Heat 1995/ }));
  expect(target.isConnected).toBe(true);
  expect(requests.at(-1)).not.toContain("include_stops");
  expect(bar.isConnected).toBe(true);
  await act(() => client.invalidateQueries({ queryKey: ["works"] }));
  expect(requests.filter((r) => r.includes("before=")).at(-1)).toContain("include_stops=true");
  expect(sent.some((s) => s.route.endsWith("/letters"))).toBe(false);
  await user.selectOptions(screen.getByLabelText("Sort"), "released");
  await screen.findByRole("group", { name: "Jump to a year" });
  expect(requests.at(-1)).toContain("descending=true");
  expect(requests.at(-1)).not.toContain("from=");
  await user.click(screen.getByRole("button", { name: "Reverse sort order" }));
  await waitFor(() => expect(requests.at(-1)).not.toContain("descending=true"));
  expect(requests.every((r) => r.includes("watch=started"))).toBe(true);
  await user.selectOptions(screen.getByLabelText("Sort"), "duration");
  expect(screen.queryByRole("group", { name: "Jump to a year" })).toBeNull();
});

test("only a library of shows sorts by the latest episode", async () => {
  const user = userEvent.setup();
  const asked: string[] = [];
  const list = (_: unknown, url: URL) => {
    asked.push(url.search);
    return { status: 200, body: { items: [heat], total: 1, start: 0 } };
  };
  const shows = { id: "l2", name: "TV Shows", kind: "shows" };
  signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies, shows] } }),
    "GET /api/v1/libraries/l2": () => ({ status: 200, body: shows }),
    "GET /api/v1/libraries/l1/works": list,
    "GET /api/v1/libraries/l2/works": list,
    "GET /api/v1/libraries/l1/letters": () => ({ status: 200, body: [] }),
    "GET /api/v1/libraries/l2/letters": () => ({ status: 200, body: [] }),
  });
  start("/libraries/l2");
  await user.selectOptions(await screen.findByLabelText("Sort"), "Latest episode");
  // The newest first, as other dates are.
  await waitFor(() => expect(asked.at(-1)).toContain("sort=latest_episode"));
  expect(asked.at(-1)).toContain("descending=true");
  cleanup();
  start("/libraries/l1?sort=latest_episode");
  const sort = await screen.findByLabelText<HTMLSelectElement>("Sort");
  expect(within(sort).queryByRole("option", { name: "Latest episode" })).toBeNull();
  expect(sort.value).toBe("title");
});

const alphabet = [
  { value: "#", count: 0 },
  { value: "H", count: 1 },
  { value: "I", count: 0 },
  { value: "T", count: 1 },
];

function jumpPage(url: URL) {
  const stops = url.searchParams.get("include_stops") === "true" ? alphabet : undefined;
  return {
    status: 200,
    body: url.searchParams.has("from")
      ? { start: 1, total: 2, previous: "earlier", items: [work("w2", "Tenet", 2020)], stops }
      : { start: 0, total: 2, items: [heat], stops },
  };
}

test("the jump bar keeps up with a scan if the first grid page fails", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const stream = events();
  let stops = alphabet;
  signedIn({
    "GET /api/v1/libraries/l1/works": () => ({ status: 500, body: { code: "internal", message: "The page failed." } }),
    "GET /api/v1/libraries/l1/letters": () => ({ status: 200, body: stops }),
  });
  start("/libraries/l1");
  await screen.findByText("The page failed.");
  await screen.findByRole("group", { name: "Jump to a title" });
  stream.send("scan_started", { library: "l1", location: "o1", scan: 1 });
  await screen.findByText(/Scanning/);
  stops = [...alphabet, { value: "Z", count: 1 }];
  await vi.advanceTimersByTimeAsync(fillEvery + 100);
  await screen.findByRole("button", { name: "Z" });
});

test("a failed jump asks for fresh counts even when the last page is still fresh", async () => {
  signedIn({
    "GET /api/v1/libraries/l1/works": (_, url) =>
      url.searchParams.has("from")
        ? { status: 500, body: { code: "internal", message: "The jump failed." } }
        : jumpPage(url),
    "GET /api/v1/libraries/l1/letters": () => ({ status: 200, body: [...alphabet, { value: "Z", count: 1 }] }),
  });
  const { client } = start("/libraries/l1");
  client.setQueryDefaults(["works"], { staleTime: FRESH_FOR });
  await userEvent.click(await screen.findByRole("button", { name: "T" }));
  await screen.findByText("The jump failed.");
  await screen.findByRole("button", { name: "Z" });
});

test("the TV remote reaches Sort and the letter bar from Library", async () => {
  await withTv(async () => {
    signedIn({
      "GET /api/v1/libraries/l1/works": () => ({
        status: 200,
        body: { items: [heat, work("w2", "Tenet", 2020)], total: 2, start: 0, stops: alphabet },
      }),
    });
    start("/libraries/l1");
    const bar = await screen.findByRole("group", { name: "Jump to a title" });
    const tab = screen.getByRole("link", { name: "Library" });
    tab.focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement === screen.getByLabelText("Sort")).toBe(true);
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement === within(bar).getByRole("button", { name: "H" })).toBe(true);
    await userEvent.keyboard("{ArrowRight}");
    expect(document.activeElement === within(bar).getByRole("button", { name: "T" })).toBe(true);
    // Back past the first letter, the sidebar.
    await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
    expect(document.activeElement?.closest("[data-tv=rail]")).not.toBeNull();
    // Beside the posters, as on a desktop, Right from the last in a row reaches the letters.
    const beside = document.createElement("style");
    beside.textContent = ".jump-alphabet { flex-direction: column }";
    document.head.append(beside);
    try {
      screen.getByRole("link", { name: "Tenet 2020" }).focus();
      await userEvent.keyboard("{ArrowRight}");
      expect(document.activeElement?.closest(".jump-bar") === bar).toBe(true);
    } finally {
      beside.remove();
    }
  });
});

test("after a jump, earlier titles wait for the way up and leave the page where it was scrolled", async () => {
  const requests: string[] = [];
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/libraries/l1/works": async (_, url) => {
      requests.push(url.search);
      if (url.searchParams.has("before")) await waits;
      return jumpPage(url);
    },
  });
  // The page, and where its cards are in it: Tenet moves down once Heat is above it.
  let y = 0;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => y);
  const by = vi.spyOn(window, "scrollBy").mockImplementation(() => undefined);
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const down = this.matches(".poster-grid li") && this.previousElementSibling ? 400 : 100;
    return new DOMRect(0, down - y, 100, 40);
  });
  const { client } = start("/libraries/l1");
  const bar = await screen.findByRole("group", { name: "Jump to a title" });
  expect(within(bar).getByRole("button", { name: "Numbers and other scripts" }).textContent).toBe("#");
  await userEvent.click(within(bar).getByRole("button", { name: "T" }));
  await screen.findByRole("link", { name: "Tenet 2020" });
  const scroll = (to: number) => {
    y = to;
    act(() => void window.dispatchEvent(new Event("scroll")));
  };
  // Under a bar above the posters, the way up leads back to the bar.
  scroll(300);
  scroll(200);
  await settled(client);
  expect(requests.some((r) => r.includes("before="))).toBe(false);
  // Beside the desktop alphabet, it loads what's before.
  const beside = document.createElement("style");
  beside.textContent = ".jump-alphabet { flex-direction: column }";
  document.head.append(beside);
  onTestFinished(() => beside.remove());
  scroll(300);
  expect(requests.some((r) => r.includes("before="))).toBe(false);
  scroll(200);
  await waitFor(() => expect(requests.some((r) => r.includes("before="))).toBe(true));
  // The viewer goes on while it loads: that isn't undone.
  scroll(250);
  by.mockClear();
  answer();
  await screen.findByRole("link", { name: /Heat 1995/ });
  expect(by).toHaveBeenCalledWith(0, 300);
});

test("on a TV, earlier titles coming keep the focused one in the middle, unless it was scrolled away from", async () => {
  await withTv(async () => {
    const into = vi.fn();
    Object.defineProperty(Element.prototype, "scrollIntoView", { configurable: true, value: into });
    try {
      for (const [entry, times] of [
        [500, 1],
        [2000, 0],
      ] as const) {
        const requests: string[] = [];
        let answer = () => {};
        const waits = new Promise<void>((resolve) => (answer = resolve));
        signedIn({
          "GET /api/v1/libraries/l1/works": async (_, url) => {
            requests.push(url.search);
            if (url.searchParams.has("before")) await waits;
            return jumpPage(url);
          },
        });
        vi.spyOn(window, "scrollBy").mockImplementation(() => undefined);
        vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
          return new DOMRect(0, this.matches(".entry") ? entry : 100, 100, 40);
        });
        start("/libraries/l1");
        await userEvent.click(await screen.findByRole("button", { name: "T" }));
        const tenet = await screen.findByRole("link", { name: "Tenet 2020" });
        await waitFor(() => expect(document.activeElement).toBe(tenet));
        // Asked for, then back to the posters before they come.
        await userEvent.click(screen.getByRole("button", { name: "Show earlier titles" }));
        act(() => tenet.focus());
        into.mockClear();
        answer();
        await screen.findByRole("link", { name: /Heat 1995/ });
        expect(requests.at(-1)).toContain("before=earlier");
        expect(document.activeElement).toBe(tenet);
        expect(into.mock.calls.filter(([how]) => (how as ScrollIntoViewOptions).block === "center")).toHaveLength(
          times,
        );
        cleanup();
      }
    } finally {
      Reflect.deleteProperty(Element.prototype, "scrollIntoView");
    }
  });
});

test("earlier titles asked for as the library changes still come, once it's been read again", async () => {
  const stream = events();
  const requests: string[] = [];
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/libraries/l1/works": async (_, url) => {
      requests.push(url.search);
      if (url.searchParams.has("before")) await waits;
      return jumpPage(url);
    },
  });
  start("/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "T" }));
  const target = await screen.findByRole("link", { name: "Tenet 2020" });
  await waitFor(() => expect(document.activeElement).toBe(target));
  await userEvent.click(await screen.findByRole("button", { name: "Show earlier titles" }));
  // The library changes while they're on their way.
  await waitFor(() => expect(requests.at(-1)).toContain("before="));
  stream.send("works_changed", { libraries: ["l1"] });
  answer();
  const came = await screen.findByRole("link", { name: /Heat 1995/ });
  await waitFor(() => expect(document.activeElement).toBe(came));
  expect(requests.slice(-3).map((r) => r.includes("before="))).toEqual([true, false, true]);
});

test("earlier titles asked for as the library changes leave a failed refresh in sight", async () => {
  const stream = events();
  const requests: string[] = [];
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/libraries/l1/works": async (_, url) => {
      requests.push(url.search);
      if (url.searchParams.has("from") && requests.some((r) => r.includes("before=")))
        return { status: 400, body: { code: "invalid", message: "The refresh broke." } };
      if (url.searchParams.has("before")) await waits;
      return jumpPage(url);
    },
  });
  const { client } = start("/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "T" }));
  const target = await screen.findByRole("link", { name: "Tenet 2020" });
  await waitFor(() => expect(document.activeElement).toBe(target));
  await userEvent.click(await screen.findByRole("button", { name: "Show earlier titles" }));
  // The library changes while they're on their way.
  await waitFor(() => expect(requests.at(-1)).toContain("before="));
  stream.send("works_changed", { libraries: ["l1"] });
  answer();
  await screen.findByText("The refresh broke.", { exact: false });
  await settled(client);
  expect(screen.getByText("The refresh broke.", { exact: false })).toBeTruthy();
  expect(requests.filter((r) => r.includes("before=")).length).toBe(1);
});

test("earlier titles that failed don't stop the ones after from loading by themselves", async () => {
  const requests: string[] = [];
  let near = false;
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(private seen: (entries: { isIntersecting: boolean }[]) => void) {}
      observe() {
        if (near) this.seen([{ isIntersecting: true }]);
      }
      disconnect() {}
    },
  );
  signedIn({
    "GET /api/v1/libraries/l1/works": async (_, url) => {
      requests.push(url.search);
      // Not before the page shows it loading.
      if (url.searchParams.has("after")) await screen.findByRole("button", { name: "Loading more…" });
      if (url.searchParams.has("before"))
        return { status: 500, body: { code: "internal", message: "The earlier page broke." } };
      const after = url.searchParams.get("after");
      const page =
        after === "n1"
          ? { next: "n2", items: [work("w3", "Thief", 1981)] }
          : after === "n2"
            ? { items: [work("w4", "Tron", 1982)] }
            : url.searchParams.has("from")
              ? { previous: "earlier", next: "n1", items: [work("w2", "Tenet", 2020)] }
              : { items: [heat] };
      return {
        status: 200,
        body: { start: 1, total: 4, ...page, stops: url.searchParams.has("include_stops") ? alphabet : undefined },
      };
    },
  });
  start("/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "T" }));
  await userEvent.click(await screen.findByRole("button", { name: "Show earlier titles" }));
  await screen.findByText("The earlier page broke.");
  near = true;
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));
  await screen.findByRole("link", { name: "Tron 1982" });
  expect(requests.filter((r) => r.includes("after=")).length).toBe(2);
  expect(requests.filter((r) => r.includes("after=")).every((r) => !r.includes("include_stops"))).toBe(true);
});

test("a jump whose last title disappeared returns to the remaining library", async () => {
  let removed = false;
  signedIn({
    "GET /api/v1/libraries/l1/works": (_, url) => {
      removed ||= url.searchParams.has("from");
      return {
        status: 200,
        body: { start: 0, total: 1, items: url.searchParams.has("from") ? [] : [heat], stops: removed ? [] : alphabet },
      };
    },
  });
  start("/libraries/l1");
  await userEvent.click(await screen.findByRole("button", { name: "T" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Jump to a title" })).toBeNull());
  await screen.findByRole("link", { name: /Heat 1995/ });
});
