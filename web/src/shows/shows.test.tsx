import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetCollecting, seeHere } from "../downloads/collector";
import { keptDownload } from "../downloads/testing";
import { noteListening, streaming, video } from "../player/testing";
import { at, me, serve, settled, start, type Route, noFacts } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

// The player isn't tested here.
vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const tv = { id: "l2", name: "TV Shows", kind: "shows", language: "en" };
const member = { ...me, profile: { ...me.profile, role: "member" } };
const still = (id: string) => ({
  address: `/api/v1/works/${id}/artwork/still?v=1`,
  hash: "1",
  width: 1280,
  height: 720,
});

/** Slow Horses as `GET /works/{id}` has it: what More's tools work on. */
const showWork = {
  id: "s1",
  kind: "show",
  title: "Slow Horses",
  year: 2022,
  genres: ["Thriller", "Drama"],
  origin: "provider",
  available: true,
  watched: false,
  library: tv,
  ids: [{ provider: "tmdb", value: "95480" }],
  credits: [],
  copies: [],
  ...noFacts,
};

const season = (
  number: number,
  counts: Partial<Record<"episodes" | "aired" | "copied" | "available" | "missing" | "watched" | "left", number>>,
) => ({
  id: `season-${number}`,
  number,
  title: number === 0 ? "Specials" : `Season ${number}`,
  episodes: 3,
  aired: 3,
  copied: 3,
  available: 3,
  missing: 0,
  watched: 0,
  ...counts,
  left: counts.left ?? Math.max(0, (counts.copied ?? 3) - (counts.watched ?? 0)),
});

const show = {
  id: "s1",
  title: "Slow Horses",
  year: 2022,
  genres: ["Thriller", "Drama"],
  content_rating: "TV-MA",
  summary: "A dysfunctional team of MI5 agents.",
  origin: "provider",
  status: "continuing",
  episode_order: "aired",
  episode_orders: ["aired"],
  first_aired: "2022-04-01",
  last_aired: "2025-09-24",
  available: true,
  library: tv,
  ids: [{ provider: "tmdb", value: "95480" }],
  credits: [
    { person: "p1", name: "Gary Oldman", role: "cast", character: "Jackson Lamb" },
    { person: "p2", name: "Will Smith", role: "creator" },
  ],
  seasons: [
    season(1, { copied: 2, missing: 1, watched: 1 }),
    season(2, { episodes: 2, aired: 1, copied: 1 }),
    season(0, { episodes: 1, aired: 1, copied: 1 }),
  ],
  episodes: 3,
  watched_episodes: 1,
  formats: { pictures: [], audio: [], audio_description: false },
  next: {
    id: "e2",
    season: 1,
    number: 2,
    title: "Work Drinks",
    why: "resume",
    duration_ms: 3_540_000,
    resume: { position_ms: 600_000, duration_ms: 3_540_000 },
  },
  studios: [],
  countries: [],
};

const episode = (id: string, number: number, title: string, more: Record<string, unknown> = {}) => ({
  id,
  number,
  title,
  state: "here",
  date: "2022-04-01",
  runtime_ms: 2_700_000,
  summary: `${title}: what happens.`,
  copies: 1,
  available: true,
  watched: false,
  still: still(id),
  ...more,
});

const seasonOne = {
  id: "season-1",
  show: "s1",
  number: 1,
  title: "Season 1",
  episodes: [
    episode("e1", 1, "Failure's Contagious", { watched: true }),
    episode("e2", 2, "Work Drinks", { resume: { position_ms: 600_000, duration_ms: 3_540_000 } }),
    episode("e3", 3, "Visiting Hours", {
      state: "missing",
      copies: 0,
      available: false,
      still: null,
      date: "2022-04-08",
    }),
  ],
};

const seasonTwo = {
  id: "season-2",
  show: "s1",
  number: 2,
  title: "Season 2",
  episodes: [
    episode("e4", 1, "Last Stop", {
      also: [{ id: "e5", number: 2, title: "From Upshott with Love", watched: false }],
      duration_ms: 5_940_000,
      runtime_ms: 5_940_000,
    }),
    episode("e6", 3, "Cleaning Up", { state: "to_air", copies: 0, available: false, date: "2099-01-01", still: null }),
  ],
};

const specials = {
  id: "season-0",
  show: "s1",
  number: 0,
  title: "Specials",
  episodes: [episode("x1", 1, "Inside Slough House")],
};

/** What the profile may request: shows, for this library. */
const requestOptions = (requests: boolean) => ({
  may: true,
  not_here: "on",
  libraries: [{ library: tv.id, name: tv.name, kind: "shows" }],
  requests,
});

/** The profile's request of the show, as the server lists it. */
const showRequest = (asked: { episodes: string; seasons: number[] } & Record<string, unknown>) => ({
  id: "r1",
  work: "s1",
  kind: "show",
  title: "Slow Horses",
  library: tv.id,
  profile: me.profile.id,
  by: [me.profile.id],
  names: [me.profile.name],
  gone: [],
  made: Date.now() - 60_000,
  state: "requested",
  wanted: 3,
  here: 0,
  ...asked,
});

/** A signed-in server with Slow Horses, as `who`, and `routes`. */
function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [tv] } }),
    "GET /api/v1/works/s1": () => ({ status: 200, body: showWork }),
    "GET /api/v1/shows/s1": () => ({ status: 200, body: show }),
    "GET /api/v1/shows/s1/seasons/1": () => ({ status: 200, body: seasonOne }),
    "GET /api/v1/shows/s1/seasons/2": () => ({ status: 200, body: seasonTwo }),
    "GET /api/v1/shows/s1/seasons/0": () => ({ status: 200, body: specials }),
    "GET /api/v1/works/e2": () => ({
      status: 200,
      body: {
        ...showWork,
        id: "e2",
        kind: "episode",
        title: "Work Drinks",
        show: { id: "s1", title: "Slow Horses", season: 1, number: 2 },
      },
    }),
    ...routes,
  });
}

/** An answer to a mark: what it was, and the Undo that puts it back. */
const marked = (body: unknown) => ({
  status: 200,
  body: {
    watched: (body as { watched: boolean }).watched,
    was_watched: !(body as { watched: boolean }).watched,
    undo: "u1",
  },
});

test("a show's page plays its next episode, counts its episodes, and opens on that season", async () => {
  signedIn();
  start("/works/s1");

  expect(await screen.findByRole("heading", { level: 1, name: "Slow Horses" })).toBeTruthy();
  expect(screen.getByText("2022–2025")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "2 seasons, jump to episodes" }));
  expect(document.activeElement === screen.getByRole("tab", { name: "Season 1" })).toBe(true);
  expect(screen.getByLabelText("Rated TV-MA")).toBeTruthy();
  // Play names the episode; its title and the time left hang under it.
  expect(await screen.findByRole("button", { name: "Resume S1 E2" })).toBeTruthy();
  expect(screen.getByText("“Work Drinks”").closest(".play-note")?.textContent).toContain("49 min left");
  // The side facts count the episodes here, and those the library lacks.
  expect(screen.getByText("Watched").nextElementSibling?.textContent).toBe("1 of 3 episodes");
  expect(screen.getByText("In the library").nextElementSibling?.textContent).toBe("3 of 4 aired episodes");
  expect(screen.getByText(/Created by/).textContent).toContain("Will Smith");
  expect(screen.getByText(/Starring/).textContent).toContain("Gary Oldman");
  // Seasons as tabs, specials last, open on Play's season.
  const tabs = screen.getAllByRole("tab");
  expect(tabs.map((tab) => tab.textContent)).toEqual(["Season 1", "Season 2", "Specials"]);
  expect(screen.getByRole("tab", { name: "Season 1" }).getAttribute("aria-selected")).toBe("true");
  expect(await screen.findByText("3 episodes · 2022 · 1 not in the library")).toBeTruthy();
});

test("Play's ▾ offers no stream of a next episode Bosh can't reach, though others of the show play", async () => {
  onTestFinished(forgetCollecting);
  seeHere([keptDownload({ work: "e2", title: "Work Drinks" })]);
  // Away from home, where the download plays.
  const away = { ...me, server: { home: false } };
  const e2 = (available: boolean) => ({
    "GET /api/v1/works/e2": () => ({ status: 200, body: { ...showWork, id: "e2", kind: "episode", available } }),
  });
  for (const available of [true, false]) {
    signedIn(e2(available), away);
    const { client } = start("/works/s1");
    await userEvent.click(await screen.findByRole("button", { name: "More ways to play" }));
    await settled(client);
    expect(screen.queryAllByRole("button", { name: /^Stream/ })).toHaveLength(available ? 1 : 0);
    cleanup();
  }
});

test("the arrows move along the seasons as they're drawn, right to left too", async () => {
  signedIn();
  start("/works/s1");
  const selected = () => document.querySelector("[role=tab][aria-selected=true]")?.textContent;
  (await screen.findByRole("tab", { name: "Season 1" })).focus();
  await userEvent.keyboard("{ArrowRight}");
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Season 2"));
  document.documentElement.dir = "rtl";
  try {
    await userEvent.keyboard("{ArrowRight}");
    await waitFor(() => expect(document.activeElement?.textContent).toBe("Season 1"));
    expect(selected()).toBe("Season 1");
  } finally {
    document.documentElement.removeAttribute("dir");
  }
});

test("a show with only its creators has them in the byline and no Cast & crew row", async () => {
  signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, credits: [{ person: "p9", name: "Will Smith", role: "creator" }] },
    }),
  });
  start("/works/s1");
  const details = await screen.findByRole("region", { name: "Details" });
  expect(within(details).getByRole("link", { name: "Will Smith" }).getAttribute("href")).toBe("/people/p9");
  expect(screen.queryByRole("region", { name: "Cast & crew" })).toBeNull();
});

test("a show's details: its tagline, first aired, status, network and score, then its rows in order", async () => {
  signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: {
        ...show,
        tagline: "Failure is an option.",
        studios: ["Apple TV+"],
        countries: ["GB"],
        audience_rating: 8.3,
        audience_votes: 1_204,
        audience_provider: "tmdb",
        // Its episodes differ: a season in 4K HDR, one heard in French too, one described.
        formats: {
          pictures: [
            { width: 1920, height: 1080, dynamic_range: "sdr" },
            { width: 3840, height: 2160, dynamic_range: "hdr10" },
          ],
          audio: [
            { language: "eng", channels: 6 },
            { language: "fre", channels: 2 },
          ],
          audio_description: true,
        },
      },
    }),
    "GET /api/v1/works/e2": () => ({
      status: 200,
      body: {
        ...showWork,
        id: "e2",
        kind: "episode",
        title: "Work Drinks",
        show: { id: "s1", title: "Slow Horses", season: 1, number: 2 },
        copies: [
          {
            id: "c1",
            available: true,
            width: 1920,
            height: 1080,
            dynamic_range: "sdr",
            audio_tracks: [
              { id: 1, codec: "eac3", language: "en", channels: 6, title: null, default: true, label_marks: [] },
            ],
            subtitle_tracks: [],
          },
        ],
      },
    }),
    "GET /api/v1/works/s1/related": () => ({
      status: 200,
      body: {
        items: [
          {
            id: "s2",
            kind: "show",
            title: "The Day of the Jackal",
            year: 2024,
            available: true,
            copies: 0,
            ids: [],
            listable: true,
            origin: "provider",
            watched: false,
          },
        ],
      },
    }),
  });
  start("/works/s1");
  const details = await screen.findByRole("region", { name: "Details" });
  const fact = (term: string) => within(details).getByText(term).nextElementSibling?.textContent;
  expect(within(details).getByText("Failure is an option.")).toBeTruthy();
  expect(fact("First aired")).toBe("April 1, 2022");
  expect(fact("Status")).toBe("Continuing");
  expect(fact("Network")).toBe("Apple TV+");
  expect(fact("Country")).toBe("United Kingdom");
  expect(fact("TMDB score")).toBe("8.3 out of 10 · 1.2K votes");
  // Every episode's copies here, not only the one Play plays.
  expect(fact("Picture and sound")).toBe("4K HDR, 1080p · English and French 5.1 · Audio description");
  // Episodes first, then the faces, then what's like it.
  const like = await screen.findByRole("region", { name: "More like this" });
  const headings = [...document.querySelectorAll("article h2")].map((h) => h.textContent);
  expect(headings.indexOf("Episodes")).toBeLessThan(headings.indexOf("Cast & crew"));
  expect(headings.indexOf("Cast & crew")).toBeLessThan(headings.indexOf("More like this"));
  expect(
    within(like)
      .getByRole("link", { name: /The Day of the Jackal/ })
      .getAttribute("href"),
  ).toBe("/works/s2");
});

test("an episode with a saved position and unknown duration still offers Resume", async () => {
  signedIn({
    "GET /api/v1/shows/s1/seasons/1": () => ({
      status: 200,
      body: { ...seasonOne, episodes: [episode("e2", 2, "Work Drinks", { resume: { position_ms: 90_000 } })] },
    }),
  });
  start("/works/s1/season-1");
  const button = await screen.findByRole("button", { name: "Resume S1 E2, Work Drinks" });
  expect(button.querySelector("progress")).toBeNull();
});

test("an episode seen before and stopped part way again stays watched, with its bar and Resume", async () => {
  signedIn({
    "GET /api/v1/shows/s1/seasons/1": () => ({
      status: 200,
      body: {
        ...seasonOne,
        episodes: [
          episode("e1", 1, "Failure's Contagious", {
            watched: true,
            resume: { position_ms: 600_000, duration_ms: 3_540_000 },
          }),
        ],
      },
    }),
  });
  start("/works/s1/season-1");
  const button = await screen.findByRole("button", { name: "Resume S1 E1, Failure's Contagious, 49 min left" });
  expect(button.querySelector("progress")).toBeTruthy();
  const row = button.closest<HTMLElement>("li.episode")!;
  expect(within(row).getByText("45 min · Apr 1, 2022 · Watched · 49 min left")).toBeTruthy();
  expect(
    within(row).getByRole("button", { name: "Watched: S1 E1, Failure's Contagious" }).getAttribute("aria-pressed"),
  ).toBe("true");
});

test("an episode's row has its still, number, title, runtime, date and summary, and its states", async () => {
  signedIn();
  start("/works/s1/season-1");

  await screen.findByRole("button", { name: /3 Visiting Hours/ });
  const [watched, going, missing] = [...document.querySelectorAll<HTMLElement>("li.episode")];
  expect(within(watched!).getByText("45 min · Apr 1, 2022 · Watched")).toBeTruthy();
  expect(
    within(watched!).getByRole("button", { name: "Watched: S1 E1, Failure's Contagious" }).getAttribute("aria-pressed"),
  ).toBe("true");
  expect(within(going!).getByRole("button", { name: "Resume S1 E2, Work Drinks, 49 min left" })).toBeTruthy();
  expect(within(going!).getByText("45 min · Apr 1, 2022 · 49 min left")).toBeTruthy();
  // Not in the library: a frame, not a button; its own toggle marks it.
  expect(within(missing!).queryByRole("button", { name: /^Play/ })).toBeNull();
  expect(within(missing!).getByText("Apr 8, 2022 · Not in the library")).toBeTruthy();
  expect(within(missing!).getByRole("button", { name: "Watched: S1 E3, Visiting Hours" })).toBeTruthy();
});

test("two episodes in one file are one row, and an episode to come says when it airs", async () => {
  signedIn();
  const user = userEvent.setup();
  start("/works/s1");

  await user.click(await screen.findByRole("tab", { name: "Season 2" }));
  expect(at.current).toBe("/works/s1/season-2");
  await screen.findByRole("button", { name: /3 Cleaning Up/ });
  const pair = await screen.findByRole("button", { name: /1–2 Last Stop \/ From Upshott with Love/ });
  const row = pair.closest("li")!;
  expect(within(row).getByText("99 min · Apr 1, 2022 · Two episodes, one file")).toBeTruthy();
  expect(within(row).getByRole("button", { name: "Play S2 E1–2, Last Stop / From Upshott with Love" })).toBeTruthy();
  const coming = screen.getByRole("button", { name: /3 Cleaning Up/ }).closest("li")!;
  expect(within(coming).getByText("Jan 1, 2099 · Airs January 1")).toBeTruthy();
  // No still yet: its number on the well.
  expect(coming.querySelector(".episode-still.no-still .still-number")?.textContent).toBe("3");
  // Nothing to play or mark.
  expect(
    within(coming)
      .queryAllByRole("button")
      .map((b) => b.className),
  ).toEqual(["ep-open"]);
  expect(screen.getByText("2 episodes · 2022–2099 · 1 still to air")).toBeTruthy();
});

test("specials are the last tab, coded as specials, with their own Mark", async () => {
  signedIn();
  start("/works/s1/season-0");

  expect(await screen.findByRole("button", { name: "Play Special 1, Inside Slough House" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Mark specials as watched" })).toBeTruthy();
  expect(screen.getByText("1 special · 2022")).toBeTruthy();
});

test("an episode's address opens its row, in view and focused, with its file for administrators", async () => {
  signedIn({
    "GET /api/v1/works/e2": () => ({
      status: 200,
      body: {
        ...showWork,
        id: "e2",
        kind: "episode",
        title: "Work Drinks",
        show: { id: "s1", title: "Slow Horses", season: 1, number: 2 },
        copies: [
          {
            id: "c2",
            available: true,
            audio_tracks: [],
            subtitle_tracks: [],
            files: [{ path: "/volume1/TV/Slow Horses/Season 01/Slow Horses - S01E02.mkv", size: 1, available: true }],
          },
        ],
      },
    }),
  });
  const user = userEvent.setup();
  start("/works/s1/season-1/episode-2");

  const open = await screen.findByRole("button", { name: /2 Work Drinks/ });
  expect(open.getAttribute("aria-expanded")).toBe("true");
  await waitFor(() => expect(document.activeElement).toBe(open));
  expect(await screen.findByText("/volume1/TV/Slow Horses/Season 01/Slow Horses - S01E02.mkv")).toBeTruthy();
  // Closing it takes the episode off the address; another opens its own.
  await user.click(open);
  expect(at.current).toBe("/works/s1/season-1");
  await user.click(screen.getByRole("button", { name: /1 Failure's Contagious/ }));
  expect(at.current).toBe("/works/s1/season-1/episode-1");
});

test("an episode's own address is its row on its show's page", async () => {
  signedIn();
  start("/works/e2");
  await waitFor(() => expect(at.current).toBe("/works/s1/season-1/episode-2"));
  expect(await screen.findByRole("heading", { level: 1, name: "Slow Horses" })).toBeTruthy();
});

test("an episode's toggle marks it, and says so", async () => {
  const sent = signedIn({ "PUT /api/v1/works/e2/watched": marked });
  const user = userEvent.setup();
  start("/works/s1/season-1");

  await user.click(await screen.findByRole("button", { name: "Watched: S1 E2, Work Drinks" }));
  await waitFor(() => expect(sent.some((s) => s.route === "PUT /api/v1/works/e2/watched")).toBe(true));
  expect(sent.find((s) => s.route === "PUT /api/v1/works/e2/watched")?.body).toEqual({ watched: true });
  expect(await screen.findByText("S1 E2, Work Drinks: watched.")).toBeTruthy();
});

test("Mark season marks the season at once, and Undo puts its marks back", async () => {
  const sent = signedIn({
    "PUT /api/v1/shows/s1/seasons/1/watched": () => ({
      status: 200,
      body: {
        episodes: [
          { id: "e1", watched: true },
          { id: "e2", watched: true },
        ],
        undo: "u1",
      },
    }),
  });
  const user = userEvent.setup();
  start("/works/s1/season-1");

  await user.click(await screen.findByRole("button", { name: "Mark season 1 as watched" }));
  expect(await screen.findByText("Season 1 marked as watched.")).toBeTruthy();
  const marks = () => sent.filter((s) => s.route.startsWith("PUT")).map((s) => [s.route, s.body]);
  expect(marks()).toEqual([["PUT /api/v1/shows/s1/seasons/1/watched", { watched: true }]]);
  await user.click(screen.getByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Undone.")).toBeTruthy();
  expect(marks()[1]).toEqual(["PUT /api/v1/shows/s1/seasons/1/watched", { restore: "u1" }]);
  // The page stays on the season.
  expect(at.current).toBe("/works/s1/season-1");
});

test("Mark all as watched marks the whole show at once, with one Undo", async () => {
  const sent = signedIn({
    "PUT /api/v1/shows/s1/watched": () => ({
      status: 200,
      body: { episodes: [{ id: "e1", watched: true }], undo: "u2" },
    }),
  });
  const user = userEvent.setup();
  start("/works/s1");

  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Mark all as watched/ }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  const marks = () => sent.filter((s) => s.route.startsWith("PUT")).map((s) => [s.route, s.body]);
  await waitFor(() => expect(marks()).toHaveLength(2));
  expect(marks()).toEqual([
    ["PUT /api/v1/shows/s1/watched", { watched: true }],
    ["PUT /api/v1/shows/s1/watched", { restore: "u2" }],
  ]);
});

test("a limited profile sees only the episodes it may, with their own numbers", async () => {
  signedIn(
    {
      "GET /api/v1/shows/s1/seasons/1": () => ({
        status: 200,
        body: { ...seasonOne, episodes: [seasonOne.episodes[0], seasonOne.episodes[2]] },
      }),
      // The server's Next up passes over what the profile can't see.
      "GET /api/v1/shows/s1": () => ({
        status: 200,
        body: { ...show, next: { id: "e4", season: 2, number: 1, title: "Last Stop", why: "next" } },
      }),
    },
    member,
  );
  start("/works/s1/season-1");

  expect(await screen.findByRole("button", { name: /1 Failure's Contagious/ })).toBeTruthy();
  expect(screen.getByRole("button", { name: /3 Visiting Hours/ })).toBeTruthy();
  expect(screen.queryByText(/Work Drinks/)).toBeNull();
  expect(screen.getByText("2 episodes · 2022 · 1 not in the library")).toBeTruthy();
});

test("caught up, Play plays from the start and the line says what's coming", async () => {
  let place: object | undefined;
  signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: {
        ...show,
        seasons: [season(1, { watched: 3 }), season(2, { episodes: 2, aired: 1, copied: 1, watched: 1 })],
        episodes: 4,
        watched_episodes: 4,
        next: {
          id: "e1",
          season: 1,
          number: 1,
          title: "Failure's Contagious",
          why: "caught_up",
          resume: place,
          duration_ms: 2_700_000,
        },
      },
    }),
    "GET /api/v1/shows/s1/seasons/1": () => ({
      status: 200,
      body: {
        ...seasonOne,
        episodes: seasonOne.episodes.map((e) => ({ ...e, watched: true, state: "here", copies: 1, available: true })),
      },
    }),
  });
  start("/works/s1");

  expect(await screen.findByText("You’re caught up. S2 E3, “Cleaning Up”, airs January 1.")).toBeTruthy();
  expect(await screen.findByRole("button", { name: "Play" })).toBeTruthy();

  // Its first left part way the first time: resumed, and named, with what's coming still said.
  cleanup();
  place = { position_ms: 1_200_000, duration_ms: 2_700_000 };
  start("/works/s1");
  expect(await screen.findByText("You’re caught up. S2 E3, “Cleaning Up”, airs January 1.")).toBeTruthy();
  expect(await screen.findByRole("button", { name: "Resume S1 E1" })).toBeTruthy();
});

test("a show waiting for its match says its details are on their way to watchers", async () => {
  signedIn(
    {
      "GET /api/v1/works/s1": () => ({ status: 200, body: { ...showWork, origin: "unidentified" } }),
      "GET /api/v1/shows/s1": () => ({ status: 200, body: { ...show, origin: "unidentified" } }),
    },
    member,
  );
  start("/works/s1");
  expect(await screen.findByText("Waiting for its details.")).toBeTruthy();
  expect(screen.getByText("Episodes", { selector: "dt" }).nextElementSibling?.textContent).toBe("5 episodes");
  expect(screen.queryByText("Folder", { selector: "dt" })).toBeNull();
});

test("an administrator fixes a show's match among shows", async () => {
  const sent = signedIn({ "GET /api/v1/metadata/candidates": () => ({ status: 200, body: { items: [] } }) });
  const user = userEvent.setup();
  start("/works/s1");

  await user.click(await screen.findByRole("button", { name: "More" }));
  expect(screen.getByRole("button", { name: /Mark all as watched/ })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: /Fix the match/ }));
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/metadata/candidates")).toBe(true));
  expect(screen.getByRole("option", { name: "TVDB" })).toBeTruthy();
});

test("a show's own date after its last episode's is a year alone, never a range backward", async () => {
  signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, first_aired: "2023-01-01", last_aired: "2022-04-29" },
    }),
  });
  start("/works/s1");
  expect(await screen.findByText("January 1, 2023")).toBeTruthy();
  expect(screen.getByText("2023")).toBeTruthy();
  expect(screen.queryByText("2023–2022")).toBeNull();
});

test("Edit details calls a show's date First aired, and says its first air date was saved", async () => {
  const fields = (date: string, source: string) => ({
    provider: "tmdb",
    fields: [
      { field: "title", value: "Slow Horses", source: "provider" },
      { field: "date", value: date, source },
      { field: "content_rating", value: "TV-MA", source: "provider" },
    ],
  });
  const sent = signedIn({
    "GET /api/v1/works/s1/fields": () => ({ status: 200, body: fields("2022-04-01", "provider") }),
    "PATCH /api/v1/works/s1/fields": () => ({ status: 200, body: fields("2022-03-31", "owner") }),
  });
  const user = userEvent.setup();
  start("/works/s1");

  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Edit details/ }));
  const dialog = screen.getByRole("dialog", { name: "Edit details" });
  const aired = (await within(dialog).findByLabelText("First aired")) as HTMLInputElement;
  expect(aired.value).toBe("2022-04-01");
  expect(within(dialog).queryByLabelText("Release date")).toBeNull();
  expect((within(dialog).getByLabelText("Rating") as HTMLInputElement).value).toBe("TV-MA");
  fireEvent.change(aired, { target: { value: "2022-03-31" } });
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(document.getElementById("announce")?.textContent).toBe("Saved: Slow Horses' first air date."),
  );
  expect(sent.find((s) => s.route === "PATCH /api/v1/works/s1/fields")?.body).toEqual({
    set: { date: "2022-03-31" },
    revert: [],
  });
});

test("a show library's cards count the episodes left, and Filters go in the address and the request", async () => {
  const asked: string[] = [];
  signedIn({
    "GET /api/v1/libraries/l2/works": (_, url) => {
      asked.push(url.search);
      return {
        status: 200,
        body: {
          total: 2,
          items: [
            {
              id: "s1",
              kind: "show",
              title: "Slow Horses",
              year: 2022,
              copies: 9,
              seasons: 5,
              available: true,
              origin: "provider",
              ids: [],
              watched: false,
              left: 4,
              watched_episodes: 5,
            },
            {
              id: "s2",
              kind: "show",
              title: "Silo",
              year: 2023,
              copies: 20,
              seasons: 2,
              available: true,
              origin: "provider",
              ids: [],
              watched: true,
              left: 0,
              watched_episodes: 20,
            },
          ],
        },
      };
    },
    "GET /api/v1/libraries/l2/genres": () => ({
      status: 200,
      body: {
        items: [
          { name: "Drama", works: 2 },
          { name: "Thriller", works: 1 },
        ],
      },
    }),
  });
  const user = userEvent.setup();
  start("/libraries/l2");

  const begun = await screen.findByRole("link", { name: "Slow Horses 2022 · 5 seasons 4 episodes left" });
  // The badge says what its number is: short on the card, in full as its tooltip.
  const badge = begun.querySelector(".count-badge")!;
  expect([badge.textContent, badge.getAttribute("title")]).toEqual(["4 left", "4 episodes left"]);
  expect(screen.getByRole("link", { name: "Silo 2023 · 2 seasons Watched" })).toBeTruthy();
  expect(screen.getByText("2 shows")).toBeTruthy();

  await user.click(screen.getByRole("button", { name: "Filters" }));
  await user.selectOptions(screen.getByRole("combobox", { name: "Watch status" }), "started");
  await waitFor(() => expect(at.current).toBe("/libraries/l2?watch=started"));
  await waitFor(() => expect(asked.at(-1)).toContain("watch=started"));
  await screen.findByRole("option", { name: "Thriller" });
  await user.selectOptions(screen.getByRole("combobox", { name: "Genre" }), "Thriller");
  await waitFor(() => expect(asked.at(-1)).toContain("genre=Thriller"));
  // Each chosen filter is a chip that takes itself off.
  await user.click(screen.getByRole("button", { name: "Remove Watch status filter: Started" }));
  expect(at.current).toBe("/libraries/l2?genre=Thriller");
  await user.click(screen.getByRole("button", { name: "Remove Genre filter: Thriller" }));
  expect(at.current).toBe("/libraries/l2");
});

test("search lists episodes apart, each opening its row on its show's page", async () => {
  signedIn({
    "GET /api/v1/search": () => ({
      status: 200,
      body: {
        titles: [
          { id: "s1", kind: "show", title: "Slow Horses", year: 2022, available: true, watched: false },
          {
            id: "e2",
            kind: "episode",
            title: "Work Drinks",
            available: true,
            watched: false,
            show: { id: "s1", title: "Slow Horses", season: 1, number: 2 },
          },
        ],
        people: [],
      },
    }),
  });
  start("/search?q=slow");

  const hit = await screen.findByRole("link", { name: "Slow Horses, S1 E2 · Work Drinks" });
  expect(hit.getAttribute("href")).toBe("/works/s1/season-1/episode-2");
  expect(screen.getByRole("region", { name: "TV Shows" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Episodes 1" })).toBeTruthy();
});

test("Continue Watching's episode card names the show, the episode and the time left, or Next episode", async () => {
  const work = (
    id: string,
    title: string,
    number: number,
    resume?: { position_ms: number; duration_ms: number },
    next = false,
  ) => ({
    id,
    kind: "episode",
    title,
    copies: 1,
    available: true,
    origin: "provider",
    ids: [],
    watched: false,
    ...(resume ? { resume } : {}),
    episode: { show: "s1", show_title: "Slow Horses", season: 5, number, next, duration_ms: 2_640_000 },
  });
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [
          {
            kind: "continue_watching",
            title: "Continue Watching",
            items: [
              work("e9", "Hello Goodbye", 3, { position_ms: 1_000_000, duration_ms: 2_600_000 }),
              work("e10", "Missiles", 4, { position_ms: 1_000_000, duration_ms: 2_640_000 }),
              work("e11", "Circus", 5, undefined, true),
            ],
          },
        ],
      },
    }),
  });
  start("/");

  expect(
    await screen.findByRole("button", { name: "Resume Slow Horses S5 E3 · Hello Goodbye 27 min left" }),
  ).toBeTruthy();
  expect(screen.getByRole("button", { name: "Resume Slow Horses S5 E4 · Missiles 27 min left" })).toBeTruthy();
  const next = screen.getByRole("button", { name: "Play Slow Horses S5 E5 · Circus Next episode" });
  expect(within(next).getByText("Next episode")).toBeTruthy();
  await act(async () => {});
});

test("the second of two episodes in one file opens their row", async () => {
  signedIn();
  start("/works/s1/season-2/episode-2");

  const pair = await screen.findByRole("button", { name: /1–2 Last Stop \/ From Upshott with Love/ });
  expect(pair.getAttribute("aria-expanded")).toBe("true");
  await waitFor(() => expect(document.activeElement).toBe(pair));
});

test("following a link to the episode already in the address brings its row into view again", async () => {
  signedIn();
  const scrolled = vi.fn();
  // jsdom has none: one stands in for this test alone.
  Element.prototype.scrollIntoView = scrolled;
  onTestFinished(() => void delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView);
  start("/works/s1/season-1/episode-2");

  const open = await screen.findByRole("button", { name: /2 Work Drinks/ });
  await waitFor(() => expect(document.activeElement).toBe(open));
  await waitFor(() => expect(scrolled).toHaveBeenCalledTimes(1));
  // The viewer scrolls away and focuses something else.
  screen
    .getByRole("heading", { level: 1, name: "Slow Horses" })
    .closest("article")
    ?.querySelector<HTMLElement>("a,button")
    ?.focus();
  expect(document.activeElement).not.toBe(open);

  act(() => at.navigate("/works/s1/season-1/episode-2"));
  await waitFor(() => expect(scrolled).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(document.activeElement).toBe(open));
});

const waitingSeverance = {
  id: "s1",
  library: { id: "l2", name: "TV Shows" },
  title: "Severence",
  path: "/volume1/media/TV/Severence/Season 1/Severence.S01E01.mkv",
  parsed: { title: "Severence" },
  files: 5,
  alike: 0,
  tried: "2026-11-24T09:31:00Z",
  candidates: [],
};

test("to an administrator, a show waiting for its match names its folder and ends in one linked sentence", async () => {
  signedIn({
    "GET /api/v1/works/s1": () => ({ status: 200, body: { ...showWork, origin: "unidentified", title: "Severence" } }),
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, origin: "unidentified", title: "Severence", folder: "/volume1/media/TV/Severence" },
    }),
    "GET /api/v1/libraries/needs-match": () => ({ status: 200, body: { total: 1, items: [waitingSeverance] } }),
  });
  start("/works/s1");

  expect(await screen.findByText("Not matched yet.")).toBeTruthy();
  const said = screen.getByText(/Bosh couldn't tell which show this is/);
  expect(said.textContent).toBe(
    "Bosh couldn't tell which show this is, so it shows the name from its folder. It plays like any other. Choose the match from More, or with the others in Needs a match.",
  );
  expect(within(said).getByRole("link", { name: "Needs a match" }).getAttribute("href")).toBe(
    "/settings/libraries/match",
  );
  expect(screen.queryByRole("link", { name: "See it in Needs a match" })).toBeNull();
  expect(screen.getByText("Named from its folder")).toBeTruthy();
  const folder = screen.getByText("Folder", { selector: "dt" }).nextElementSibling;
  expect(folder?.textContent).toBe("/volume1/media/TV/Severence");
  expect(screen.getByText("Episodes", { selector: "dt" }).nextElementSibling?.textContent).toBe("5 episodes");
});

test("a show whose details are on their way names its folder to an administrator", async () => {
  // Not listed in Needs a match: its folder is the show's own answer.
  signedIn({
    "GET /api/v1/works/s1": () => ({ status: 200, body: { ...showWork, origin: "unidentified" } }),
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, origin: "unidentified", folder: "/volume1/media/TV/Slow Horses" },
    }),
  });
  start("/works/s1");
  expect(await screen.findByText("Waiting for its details.")).toBeTruthy();
  const folder = screen.getByText("Folder", { selector: "dt" }).nextElementSibling;
  expect(folder?.textContent).toBe("/volume1/media/TV/Slow Horses");
});

test("a show that can't be had says why, with Try again", async () => {
  let fail = true;
  signedIn({
    "GET /api/v1/shows/s1": () =>
      fail
        ? { status: 500, body: { code: "internal", message: "The show couldn't be read." } }
        : { status: 200, body: show },
  });
  const user = userEvent.setup();
  start("/works/s1");

  expect(await screen.findByText("The show couldn't be read.")).toBeTruthy();
  fail = false;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Slow Horses" })).toBeTruthy();
});

test("a season that can't be had says why in its place, with Try again, and not that nothing's here", async () => {
  let fail = true;
  signedIn({
    "GET /api/v1/shows/s1/seasons/1": () =>
      fail
        ? { status: 500, body: { code: "internal", message: "The season couldn't be read." } }
        : { status: 200, body: seasonOne },
  });
  const user = userEvent.setup();
  start("/works/s1/season-1");

  expect(await screen.findByText("The season couldn't be read.")).toBeTruthy();
  expect(screen.queryByText("None of its episodes are in the library.")).toBeNull();
  fail = false;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("button", { name: /1 Failure's Contagious/ })).toBeTruthy();
});

test("with none of its episodes here, the page says so once, and nothing contradicts it", async () => {
  signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: {
        ...show,
        seasons: [season(1, { copied: 0, available: 0, missing: 3 })],
        episodes: 0,
        watched_episodes: 0,
        next: null,
      },
    }),
    "GET /api/v1/shows/s1/seasons/1": () => ({
      status: 200,
      body: {
        ...seasonOne,
        episodes: seasonOne.episodes.map((e) => ({
          ...e,
          state: "missing",
          copies: 0,
          available: false,
          watched: false,
          resume: null,
        })),
      },
    }),
  });
  start("/works/s1");

  expect(await screen.findByText("None of its episodes are in the library.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^(Play|Resume)/ })).toBeNull();
  expect(screen.queryByText(/caught up|watched every episode/)).toBeNull();
});

test("an episode's toggle that fails says why, and can be pressed again", async () => {
  const sent = signedIn({
    "PUT /api/v1/works/e2/watched": () => ({
      status: 500,
      body: { code: "internal", message: "The mark wasn't kept." },
    }),
  });
  const user = userEvent.setup();
  start("/works/s1/season-1");

  const toggle = await screen.findByRole("button", { name: "Watched: S1 E2, Work Drinks" });
  await user.click(toggle);
  expect(await screen.findByText("The mark wasn't kept.")).toBeTruthy();
  await waitFor(() => expect((toggle as HTMLButtonElement).disabled).toBe(false));
  await user.click(toggle);
  await waitFor(() => expect(sent.filter((s) => s.route === "PUT /api/v1/works/e2/watched")).toHaveLength(2));
});

test("Mark season that fails says why, and the season can be marked again", async () => {
  const sent = signedIn({
    "PUT /api/v1/shows/s1/seasons/1/watched": () => ({
      status: 500,
      body: { code: "internal", message: "The marks weren't kept." },
    }),
  });
  const user = userEvent.setup();
  start("/works/s1/season-1");

  const mark = await screen.findByRole("button", { name: "Mark season 1 as watched" });
  await user.click(mark);
  expect(await screen.findByText("The marks weren't kept.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  await waitFor(() => expect((mark as HTMLButtonElement).disabled).toBe(false));
  await user.click(mark);
  await waitFor(() => expect(sent.filter((s) => s.route === "PUT /api/v1/shows/s1/seasons/1/watched")).toHaveLength(2));
});

test("Mark all as watched that fails says why, with no Undo", async () => {
  signedIn({
    "PUT /api/v1/shows/s1/watched": () => ({
      status: 500,
      body: { code: "internal", message: "The marks weren't kept." },
    }),
  });
  const user = userEvent.setup();
  start("/works/s1");

  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Mark all as watched/ }));
  expect(await screen.findByText("The marks weren't kept.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

test("Undo of Mark all that fails says why", async () => {
  signedIn({
    "PUT /api/v1/shows/s1/watched": (body) =>
      (body as { restore?: string }).restore
        ? { status: 409, body: { code: "conflict", message: "Those marks have changed since." } }
        : { status: 200, body: { episodes: [{ id: "e1", watched: true }], undo: "u2" } },
  });
  const user = userEvent.setup();
  start("/works/s1");

  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Mark all as watched/ }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Those marks have changed since.")).toBeTruthy();
});

test("two episodes in one file are marked with one mark, and both are asked for again", async () => {
  const sent = signedIn({ "PUT /api/v1/works/e4/watched": marked });
  const user = userEvent.setup();
  start("/works/s1/season-2");

  await user.click(await screen.findByRole("button", { name: "Watched: S2 E1–2, Last Stop / From Upshott with Love" }));
  await waitFor(() => expect(sent.some((s) => s.route === "PUT /api/v1/works/e4/watched")).toBe(true));
  // The server marks the second with the first: the client sends one.
  expect(sent.filter((s) => s.route.startsWith("PUT")).map((s) => [s.route, s.body])).toEqual([
    ["PUT /api/v1/works/e4/watched", { watched: true }],
  ]);
  expect(await screen.findByText("S2 E1–2, Last Stop / From Upshott with Love: watched.")).toBeTruthy();
});

test("a season whose box says what isn't here doesn't say it again in its line", async () => {
  signedIn({
    "GET /api/v1/requests/options": () => ({ status: 200, body: requestOptions(false) }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [] } }),
  });
  start("/works/s1/season-1");
  expect(await screen.findByText("1 episode isn’t here")).toBeTruthy();
  expect(await screen.findByText("3 episodes · 2022")).toBeTruthy();
  expect(screen.queryByText(/not in the library$/)).toBeNull();
});

test("specials are requested from their own tab, though the whole show is asked for", async () => {
  const asked = showRequest({ episodes: "all", seasons: [] });
  const sent = signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, seasons: [season(0, { copied: 1, missing: 2 }), ...show.seasons.filter((s) => s.number > 0)] },
    }),
    "GET /api/v1/requests/options": () => ({ status: 200, body: requestOptions(true) }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked] } }),
    "POST /api/v1/requests": () => {
      asked.seasons = [0];
      return { status: 200, body: asked };
    },
  });
  start("/works/s1/season-0");
  expect(await screen.findByText("2 episodes aren’t here")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: /Request specials/ }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({
      work: "s1",
      library: tv.id,
      seasons: [0],
    }),
  );
  expect(await screen.findByRole("button", { name: /Remove request/ })).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Request specials/ })).toBeNull();
});

const whole = { episodes: "all", seasons: [0], seasons_waiting: true };
const alexs = {
  profile: "p9",
  by: ["p9"],
  names: ["Alex"],
  episodes: "seasons",
  seasons: [0, 1, 2],
  state: "searching",
};
// The state and Remove request in a season's tab are the whole request's.
test.each([
  [
    "the whole show's, in Specials",
    0,
    whole,
    me,
    "Waiting for a copy · Every season, with specials · Requested by you",
  ],
  ["a member's own", 1, whole, member, "Waiting for a copy · Every season, with specials · Requested by you"],
  [
    "the whole show's, only episodes to come missing",
    2,
    { ...whole, seasons_waiting: false },
    me,
    "As each one airs · Every season, with specials · Requested by you",
  ],
  ["someone else's", 2, alexs, me, "Seasons 1 and 2, with specials · Requested by Alex"],
  [
    "coming episodes' beside it",
    2,
    { episodes: "coming", seasons: [2], seasons_waiting: true },
    me,
    "Waiting for a copy · Coming episodes and season 2 · Requested by you",
  ],
  // Alex asked for some of it only, so what it covers isn't said to be Alex's.
  [
    "one others share, as an administrator sees it",
    2,
    { ...whole, by: ["p9", me.profile.id], names: ["Alex", me.profile.name] },
    me,
    "Waiting for a copy · Every season, with specials · Requested by you",
  ],
  // The tab names the season already.
  [
    "that season's alone",
    2,
    { episodes: "seasons", seasons: [2], seasons_waiting: true },
    me,
    "Waiting for a copy · Requested by you",
  ],
  [
    "the specials' alone, only those to come missing",
    0,
    { episodes: "seasons", seasons: [0], seasons_waiting: false },
    me,
    "As each one airs · Requested by you",
  ],
])("a season's tab says what its request covers beyond it: %s", async (_, number, asked, who, line) => {
  signedIn(
    {
      "GET /api/v1/shows/s1": () => ({
        status: 200,
        body: { ...show, seasons: [1, 2, 0].map((n) => season(n, { missing: 1 })) },
      }),
      "GET /api/v1/requests/options": () => ({ status: 200, body: requestOptions(true) }),
      "GET /api/v1/requests": () => ({ status: 200, body: { requests: [showRequest(asked)] } }),
    },
    who,
  );
  start(`/works/s1/season-${number}`);
  expect((await screen.findByText(/Requested by/)).textContent).toBe(line);
  expect(screen.getByRole("button", { name: /Remove request/ })).toBeTruthy();
});

// What came for the whole show's request and has gone since.
test.each([
  ["all of a season", false, "Partly here", "1 episode isn’t here"],
  ["some of a season, the rest on its way", true, "Requested", "Waiting for a copy · Every season"],
])("a season is requested again once it has gone: %s", async (_, waiting, mark, line) => {
  const asked = showRequest({ episodes: "all", seasons: [], seasons_waiting: true, gone: [{ season: 2, waiting }] });
  const sent = signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, seasons: [1, 2].map((n) => season(n, { copied: 2, missing: 1 })) },
    }),
    "GET /api/v1/requests/options": () => ({ status: 200, body: requestOptions(true) }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked] } }),
    "POST /api/v1/requests": () => {
      asked.gone = [];
      return { status: 201, body: asked };
    },
  });
  start("/works/s1/season-2");
  const again = await screen.findByRole("button", { name: /Request season 2/ });
  expect(screen.getByText(line, { exact: false })).toBeTruthy();
  const tabs = screen.getAllByRole("tab").map((tab) => tab.textContent);
  expect(tabs).toEqual(["Season 1Requested", `Season 2${mark}`]);
  // The hero's choice has that season alone, and not the coming episodes the request follows.
  await userEvent.click(screen.getByRole("button", { name: "Request" }));
  expect(screen.getAllByRole("radio").map((r) => (r as HTMLInputElement).value)).toEqual(["season-2"]);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await userEvent.click(again);
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({
      work: "s1",
      library: tv.id,
      seasons: [2],
    }),
  );
  await waitFor(() => expect(screen.queryByRole("button", { name: /Request season 2/ })).toBeNull());
  expect(screen.getByRole("button", { name: /Remove request/ })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Request" })).toBeNull();
});

// Season 2 was asked for into 4K TV and has gone since; the rest is here.
test.each([
  ["4K TV takes no more requests: the show's own library", false, tv.id],
  ["alone in the hero's choice, as coming ones go where the show is", true, "l9"],
])("a season that went to another library is asked for again: %s", async (_, takes, library) => {
  const gone = [{ season: 2, waiting: false }];
  const asked = showRequest({ library: "l9", episodes: "seasons", seasons: [2], state: "available", gone });
  const options = requestOptions(true);
  const others = [
    { library: "l8", name: "Kids TV", kind: "shows" },
    ...(takes ? [{ library: "l9", name: "4K TV", kind: "shows" }] : []),
  ];
  const sent = signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, seasons: [season(1, { copied: 3 }), season(2, { copied: 2, missing: 1 })] },
    }),
    "GET /api/v1/requests/options": () => ({
      status: 200,
      body: { ...options, libraries: [...others, ...options.libraries] },
    }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked] } }),
    "POST /api/v1/requests": () => ({ status: 201, body: asked }),
  });
  start("/works/s1/season-2");
  await userEvent.click(await screen.findByRole("button", { name: "Request" }));
  const offered = screen.getAllByRole("radio").map((r) => (r as HTMLInputElement).value);
  expect(offered).toEqual(takes ? ["season-2"] : ["season-2", "coming"]);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await userEvent.click(screen.getByRole("button", { name: /Request season 2/ }));
  const body = () => sent.find((s) => s.route === "POST /api/v1/requests")?.body;
  await waitFor(() => expect(body()).toEqual({ work: "s1", library, seasons: [2] }));
});

test("the hero's Request asks for a season where it's meant to go, not where another went", async () => {
  // Season 2 went to 4K TV and has gone since; season 1 was never asked for.
  const gone = [{ season: 2, waiting: false }];
  const asked = showRequest({ library: "l9", episodes: "seasons", seasons: [2], state: "available", gone });
  const options = requestOptions(true);
  const sent = signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, seasons: [1, 2].map((n) => season(n, { copied: 2, missing: 1 })) },
    }),
    "GET /api/v1/requests/options": () => ({
      status: 200,
      body: { ...options, libraries: [...options.libraries, { library: "l9", name: "4K TV", kind: "shows" }] },
    }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked] } }),
    "POST /api/v1/requests": () => ({ status: 201, body: asked }),
  });
  start("/works/s1/season-2");
  await userEvent.click(await screen.findByRole("button", { name: "Request" }));
  expect(screen.getAllByRole("radio").map((r) => (r as HTMLInputElement).value)).toEqual(["season-1", "coming"]);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await userEvent.click(screen.getByRole("button", { name: /Request season 2/ }));
  const body = () => sent.find((s) => s.route === "POST /api/v1/requests")?.body;
  await waitFor(() => expect(body()).toEqual({ work: "s1", library: "l9", seasons: [2] }));
});

test("the chosen season's tab comes back into view once the requests' words widen the tabs", async () => {
  // jsdom lays nothing out: a tab is as wide as its words, in a row 100 wide.
  const width = (el: Element) => (el.textContent ?? "").length * 10;
  const tabs = (row: Element) => [...row.children];
  let resized = () => {};
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private then: () => void) {}
      observe(el: Element) {
        if (el.matches(".season-tabs")) resized = this.then;
      }
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(100);
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) {
    return tabs(this).reduce((all, tab) => all + width(tab), 0);
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (!this.matches(".season-tabs > *")) return new DOMRect(0, 0, 100, 40);
    const row = this.parentElement!;
    const before = tabs(row).slice(0, tabs(row).indexOf(this));
    const left = before.reduce((all, tab) => all + width(tab), 0);
    return new DOMRect(left - row.scrollLeft, 0, width(this), 40);
  });
  let answer = () => {};
  const held = new Promise<void>((go) => (answer = go));
  signedIn({
    "GET /api/v1/shows/s1": () => ({
      status: 200,
      body: { ...show, seasons: [1, 2, 0].map((n) => season(n, { missing: 1 })) },
    }),
    "GET /api/v1/requests/options": () => ({ status: 200, body: requestOptions(true) }),
    "GET /api/v1/requests": () => held.then(() => ({ status: 200, body: { requests: [showRequest(whole)] } })),
  });
  start("/works/s1/season-0");
  const chosen = await screen.findByRole("tab", { name: "Specials" });
  /** In the row's middle. */
  const inView = () => {
    const box = chosen.getBoundingClientRect();
    return Math.abs(box.left + box.right - 100) <= 1;
  };
  expect(inView()).toBe(true);
  answer();
  await waitFor(() => expect(chosen.textContent).toBe("SpecialsRequested"));
  resized();
  expect(inView()).toBe(true);
});

/** A show whose follow choice and place in My List are kept, as the server keeps them. */
function followedShow(
  kept: { following: boolean | null; listed: boolean },
  channels: Record<string, boolean>,
  settingsAfter?: Promise<void>,
) {
  const put = <Key extends keyof typeof kept>(key: Key, value: (typeof kept)[Key]) => {
    const was = kept[key];
    kept[key] = value;
    return { status: 200, body: { [key]: value, ["was_" + key]: was } };
  };
  return signedIn({
    "GET /api/v1/works/s1": () => ({
      status: 200,
      body: { ...showWork, listable: true, in_my_list: kept.listed, following: kept.following ?? kept.listed },
    }),
    "GET /api/v1/notifications/settings": async () => {
      await settingsAfter;
      return { status: 200, body: { kinds: { new_episodes: channels } } };
    },
    "GET /api/v1/notifications/destinations": () => ({
      status: 200,
      body: [{ service: "ntfy", connected: false, paused: false, configured: true, failed: false }],
    }),
    "PUT /api/v1/works/s1/follow": (body) => put("following", (body as { following: boolean | null }).following),
    "PUT /api/v1/works/s1/my-list": (body) => put("listed", (body as { listed: boolean }).listed),
  });
}

test("More follows and stops following even when episode alerts are off, and Undo leaves no choice behind", async () => {
  // A ticked box for a service that isn't connected delivers nothing.
  const kept = { following: null as boolean | null, listed: false };
  followedShow(kept, { push: false, bosh: false, ntfy: true });
  const { client } = start("/works/s1");
  client.setQueryData(["home"], { rows: [] });
  await userEvent.click(await screen.findByRole("button", { name: "More" }));
  expect(await screen.findByText("New episode notifications are off.")).toBeTruthy();
  await userEvent.click(screen.getByText("Follow"));
  expect(await screen.findByText("Following this show.")).toBeTruthy();
  expect(kept.following).toBe(true);
  expect(client.getQueryState(["home"])?.isInvalidated).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Undone.")).toBeTruthy();
  expect(kept.following).toBeNull();
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

test("adding a show to My List says it's followed too, and taking it out that it isn't", async () => {
  followedShow({ following: null, listed: false }, { push: true, bosh: true });
  start("/works/s1");
  await userEvent.click(await screen.findByRole("button", { name: "My List" }));
  expect(
    await screen.findByText("Added to My List. Bosh will tell you when new episodes arrive (stop in More)."),
  ).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "In My List" }));
  expect(await screen.findByText("Removed from My List. Stopped following this show.")).toBeTruthy();
});

test("what My List says about following never replaces a newer message", async () => {
  let answer = () => {};
  const asked = new Promise<void>((done) => (answer = done));
  const sent = followedShow({ following: null, listed: false }, { push: true, bosh: true }, asked);
  const { client } = start("/works/s1");
  await userEvent.click(await screen.findByRole("button", { name: "My List" }));
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/notifications/settings")).toBe(true));
  await userEvent.click(screen.getByRole("button", { name: "More" }));
  await userEvent.click(await screen.findByText("Stop following"));
  expect(await screen.findByRole("button", { name: "Undo" })).toBeTruthy();
  answer();
  // The answers read, and anything they'd say shown.
  await settled(client);
  await act(() => new Promise((drawn) => requestAnimationFrame(drawn)));
  expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
  expect(screen.queryByText(/Added to My List/)).toBeNull();
});

test("pressing My List twice ends on what the second press did", async () => {
  let answer = () => {};
  const asked = new Promise<void>((done) => (answer = done));
  const sent = followedShow({ following: null, listed: false }, { push: true, bosh: true }, asked);
  start("/works/s1");
  await userEvent.click(await screen.findByRole("button", { name: "My List" }));
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/notifications/settings")).toBe(true));
  await userEvent.click(screen.getByRole("button", { name: "In My List" }));
  await act(async () => answer());
  expect(await screen.findByText("Removed from My List. Stopped following this show.")).toBeTruthy();
  expect(screen.queryByText(/Added to My List/)).toBeNull();
});

test("a list follow that only push would tell of says so where this browser has none", async () => {
  followedShow({ following: null, listed: false }, { push: true, bosh: false });
  start("/works/s1");
  await userEvent.click(await screen.findByRole("button", { name: "My List" }));
  expect(await screen.findByText(/^Added to My List\. .*devices where you allow push notifications\.$/)).toBeTruthy();
});

test("a show followed by hand stays as it was when My List changes, with nothing said", async () => {
  followedShow({ following: true, listed: false }, { push: true, bosh: true });
  start("/works/s1");
  await userEvent.click(await screen.findByRole("button", { name: "My List" }));
  await screen.findByRole("button", { name: "In My List" });
  expect(screen.queryByText(/Added to My List/)).toBeNull();
});

/** What a play answers with: a file played as it is. */
const stream = {
  session: "p1",
  copy: "c1",
  method: "direct",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 0,
  duration_ms: 2_700_000,
  audio: 1,
  quality: { chosen: "auto", playing: "original", offered: [], server_choice: "original" },
  adaptive: false,
  original_only: false,
  reasons: [],
  subtitles: null,
  subtitle_tracks: [],
  parts: [],
};

test.each([
  ["Resume", "Resume S1 E2", "e2"],
  ["From start", "Play S1 E2 from the start", "e2"],
  ["an episode's row", "Play S1 E1, Failure's Contagious", "e1"],
  ["an episode's row part way through", /^Resume S1 E2, Work Drinks/, "e2"],
])("%s on a show's page plays from the show, so its next episode follows", async (_, name, work) => {
  const sent = signedIn({ "POST /api/v1/play": () => ({ status: 200, body: stream }) });
  start("/works/s1");
  const button = await screen.findByRole("button", { name });
  await userEvent.click(button);
  await waitFor(() => expect(at.current).toBe(`/play/${work}`));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).toMatchObject({
      work,
      from: { kind: "show", id: "s1" },
    }),
  );
});

test("an episode played from its show's page goes on to the next at its end", async () => {
  // As the server does: what's next is the show's only where the queue plays from the show.
  let follows = false;
  const upNext = {
    entry: { id: "q1", work: "e2", kind: "episode", title: "Work Drinks", show: "Slow Horses", season: 1, episode: 2 },
    from_source: true,
    autoplay: true,
    count_s: 10,
    still_watching: false,
  };
  const sent = signedIn({
    "POST /api/v1/play": (body) => {
      const asked = body as { work: string; from?: { kind: string } };
      if (asked.work === "e1") follows = asked.from?.kind === "show";
      return { status: 200, body: { ...stream, session: asked.work === "e1" ? "p1" : "p2" } };
    },
    "GET /api/v1/playback/p1/queue": () => ({
      status: 200,
      body: {
        session: "p1",
        version: 1,
        kind: "video",
        now: { id: "q0", work: "e1", kind: "episode", title: "Failure's Contagious", show: "Slow Horses" },
        next: [],
        source: follows ? { kind: "show", id: "s1", title: "Slow Horses", next: [upNext.entry] } : null,
        held_by: "server",
        autoplay: true,
      },
    }),
    "POST /api/v1/playback/p1/report": () => ({ status: 200, body: follows ? { next: upNext } : {} }),
    "POST /api/v1/playback/p2/report": () => ({ status: 200, body: {} }),
  });
  noteListening();
  start("/works/s1");
  await userEvent.click(await screen.findByRole("button", { name: "Play S1 E1, Failure's Contagious" }));
  await streaming();
  fireEvent.playing(video());
  const card = await screen.findByRole("region", { name: /Work Drinks$/ });
  expect(within(card).getByText(/^Next in Slow Horses/)).toBeTruthy();
  fireEvent.ended(video());
  await waitFor(() => expect(at.current).toBe("/play/e2"));
  await waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(2));
  // Taken from the queue: it names the entry, never a source of its own.
  const next = sent.filter((s) => s.route === "POST /api/v1/play")[1]!.body;
  expect(next).toMatchObject({ work: "e2", entry: "q1", replaces: "p1", autoplayed: true });
  expect(next).not.toHaveProperty("from");
});
