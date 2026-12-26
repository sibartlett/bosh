import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "./ahead";
import { broken, describedAs, focused, held, press, refused } from "./forms/testing";
import { forgetReads } from "./player/ahead";
import { setTvMode, startTv, stopTv } from "./shell/tv";
import {
  ARABIC,
  at,
  DROPPED,
  events,
  framesAtOnce,
  HEBREW,
  itemNames,
  leftToRight,
  me,
  nextFrame,
  serve,
  settled,
  start,
  twoTabs,
  type Handler,
  type Route,
  noConnection,
  UNREACHABLE,
} from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

// The player isn't tested here.
vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
  forgetReads();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const movies = { id: "l1", name: "Movies", kind: "movies", language: "en" };
const member = { ...me, profile: { ...me.profile, role: "member" } };
const photo = (id: string) => ({ address: `/api/v1/people/${id}/photo?v=ab`, hash: "ab" });

const tenet = {
  id: "w1",
  kind: "movie",
  title: "Tenet",
  year: 2020,
  date: "2020-08-26",
  genres: ["Action", "Thriller"],
  content_rating: "PG-13",
  summary: "Armed with only one word, a protagonist fights for the survival of the world.",
  origin: "provider",
  available: true,
  watched: false,
  library: movies,
  duration_ms: 9_000_000,
  ids: [
    { provider: "imdb", value: "tt6723592" },
    { provider: "tmdb", value: "577922" },
  ],
  credits: [
    { person: "p1", name: "John David Washington", role: "cast", character: "The Protagonist", photo: photo("p1") },
    { person: "p2", name: "Robert Pattinson", role: "cast", character: "Neil" },
    { person: "p3", name: "Christopher Nolan", role: "director", photo: photo("p3") },
    { person: "p3", name: "Christopher Nolan", role: "writer", photo: photo("p3") },
    { person: "p4", name: "Emma Thomas", role: "producer" },
    { person: "p3", name: "Christopher Nolan", role: "producer", photo: photo("p3") },
    { person: "p5", name: "Ludwig Göransson", role: "composer" },
  ],
  copies: [
    {
      id: "c1",
      available: true,
      width: 3840,
      height: 1600,
      dynamic_range: "hdr10",
      audio_tracks: [
        { id: 1, codec: "eac3", language: "en", channels: 6, title: null, default: true, label_marks: [] },
      ],
      subtitle_tracks: [],
      subtitles: null,
      files: [
        {
          path: "Movies/Tenet (2020)/Tenet.mkv",
          size: 58_200_000_000,
          available: true,
          container: "matroska",
          video_codec: "hevc",
          width: 3840,
          height: 1600,
          bit_rate: 52_100_000,
        },
      ],
    },
  ],
  formats: {
    pictures: [{ width: 3840, height: 1600, dynamic_range: "hdr10" }],
    audio: [{ language: "en", channels: 6 }],
    audio_description: false,
  },
  studios: [],
  countries: [],
};

/** A signed-in server with Tenet, as `who`, and `routes`. */
function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: tenet }),
    ...routes,
  });
}

test("a film's page has its facts, its bylines and a row of faces, each opening their page", async () => {
  signedIn({
    "GET /api/v1/people/p3": () => ({
      status: 200,
      body: { id: "p3", name: "Christopher Nolan", works: [] },
    }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  expect(await screen.findByRole("heading", { level: 1, name: "Tenet" })).toBeTruthy();
  // The facts line: year, runtime, rating and genres.
  expect(screen.getByText("2 hr 30 min")).toBeTruthy();
  expect(screen.getByLabelText("Rated PG-13")).toBeTruthy();
  expect(screen.getByText("Action, Thriller")).toBeTruthy();
  // The details: Released, and what the library holds.
  const details = screen.getByRole("region", { name: "Details" });
  expect(within(details).getByText("Released").nextElementSibling?.textContent).toBe("August 26, 2020");
  expect(within(details).getByText("Picture and sound").nextElementSibling?.textContent).toBe("4K HDR · English 5.1");
  // The bylines name who made it and its stars, each a link to their page.
  const directed = within(details).getByText(/Directed by/);
  expect(within(directed).getByRole("link", { name: "Christopher Nolan" }).getAttribute("href")).toBe("/people/p3");
  expect(within(details).getByText(/Written by/).textContent).toBe("Written by Christopher Nolan");
  expect(within(details).getByText(/Starring/).textContent).toBe("Starring John David Washington and Robert Pattinson");

  // Cast & crew: the cast, then those who directed and wrote it, a face each; See all has the rest.
  const credits = screen.getByRole("region", { name: "Cast & crew" });
  expect(within(credits).getAllByRole("link")).toEqual(
    [
      "See all 5",
      "John David Washington The Protagonist",
      "Robert Pattinson Neil",
      "Christopher Nolan Director, Writer, Producer",
    ].map((name) => within(credits).getByRole("link", { name })),
  );
  // Without a photo, their initials.
  expect(within(credits).getByText("RP")).toBeTruthy();

  // Their page goes back to the film.
  await user.click(within(credits).getByRole("link", { name: /^Christopher Nolan/ }));
  expect(at.current).toBe("/people/p3");
  expect((await screen.findByRole("link", { name: "Tenet" })).getAttribute("href")).toBe("/works/w1");
});

test("See all is Cast & crew as a page of its own, which a person's page goes back to", async () => {
  signedIn({
    "GET /api/v1/people/p5": () => ({ status: 200, body: { id: "p5", name: "Ludwig Göransson", works: [] } }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("link", { name: "See all 5" }));
  expect(at.current).toBe("/works/w1/cast");

  expect(await screen.findByRole("heading", { level: 1, name: "Cast & crew" })).toBeTruthy();
  expect(document.title).toMatch(/^Cast & crew · Tenet/);
  expect(screen.getByRole("link", { name: "Tenet" }).getAttribute("href")).toBe("/works/w1");
  expect(screen.getByText("5 credits")).toBeTruthy();
  const cast = screen.getByRole("region", { name: "Cast" });
  expect(
    within(cast)
      .getAllByRole("link")
      .map((a) => a.textContent),
  ).toEqual(["John David Washington", "Robert Pattinson"]);
  expect(within(cast).getByText("Neil")).toBeTruthy();
  // A person with several jobs is one credit, directors first; without a photo, their initials.
  const crew = screen.getByRole("region", { name: "Crew" });
  expect(
    within(crew)
      .getAllByRole("link")
      .map((a) => a.textContent),
  ).toEqual(["Christopher Nolan", "Emma Thomas", "Ludwig Göransson"]);
  expect(within(crew).getByText("Director, Writer, Producer")).toBeTruthy();
  expect(within(crew).getByText("Music")).toBeTruthy();
  expect(within(crew).getByText("ET")).toBeTruthy();
  // No search over so few.
  expect(screen.queryByRole("searchbox", { name: "Find a person or role in these credits" })).toBeNull();

  // Back from a person comes back to the list.
  await user.click(within(crew).getByRole("link", { name: "Ludwig Göransson" }));
  expect(at.current).toBe("/people/p5");
  await user.click(await screen.findByRole("link", { name: "Cast & crew · Tenet" }));
  expect(at.current).toBe("/works/w1/cast");
});

test("an episode's Cast & crew lists its guest stars with the cast, by whom they play", async () => {
  const credits = [
    { person: "p1", name: "Ada Ferris", role: "cast", character: "Captain Orla Finch" },
    { person: "p2", name: "Bram Hale", role: "guest", character: "The Harbormaster" },
    { person: "p3", name: "Cleo Marsh", role: "guest" },
    { person: "p4", name: "Dev Okoro", role: "director" },
  ];
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, kind: "episode", title: "Fog Signal", credits } }),
  });
  start("/works/w1/cast");
  const cast = await screen.findByRole("region", { name: "Cast" });
  expect(
    within(cast)
      .getAllByRole("listitem")
      .map((li) => li.querySelector(".credit-name")!.textContent),
  ).toEqual([
    "Ada FerrisCaptain Orla Finch",
    "Bram HaleThe Harbormaster",
    // One whose character isn't known is a guest, as on their own page.
    "Cleo MarshGuest",
  ]);
  const crew = screen.getByRole("region", { name: "Crew" });
  expect(
    within(crew)
      .getAllByRole("link")
      .map((a) => a.textContent),
  ).toEqual(["Dev Okoro"]);
});

test("the details say what the library holds and the facts it has, and leave out the rest", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...tenet,
        // The library's language with its region: the original's is said once it isn't English.
        library: { ...movies, language: "en-US" },
        genres: ["Action", "Thriller", "Science Fiction"],
        tagline: "Time runs out.",
        original_title: "Tenet: Inversion",
        original_language: "fr",
        studios: ["Syncopy", "Warner Bros. Pictures"],
        countries: ["GB", "US"],
        audience_rating: 7.234,
        audience_votes: 22_412,
        audience_provider: "tmdb",
        copies: [
          { ...tenet.copies[0], id: "c2", width: 1920, height: 800, dynamic_range: "sdr" },
          {
            ...tenet.copies[0],
            audio_tracks: [
              ...(tenet.copies[0]?.audio_tracks ?? []),
              { id: 2, codec: "ac3", language: "fre", channels: 2, title: null, default: false, label_marks: [] },
              {
                id: 3,
                codec: "aac",
                language: "en",
                channels: 2,
                title: null,
                default: false,
                audio_description: true,
                label_marks: [],
              },
              {
                id: 4,
                codec: "aac",
                language: "de",
                channels: 2,
                title: "Director",
                default: false,
                commentary: true,
                label_marks: [],
              },
            ],
          },
        ],
        // As the server sums the copies up: the commentary left out.
        formats: {
          pictures: [
            { width: 1920, height: 800, dynamic_range: "sdr" },
            { width: 3840, height: 1600, dynamic_range: "hdr10" },
          ],
          audio: [
            { language: "en", channels: 6 },
            { language: "fre", channels: 2 },
          ],
          audio_description: true,
        },
      },
    }),
  });
  start("/works/w1");
  const details = await screen.findByRole("region", { name: "Details" });
  const fact = (term: string) => within(details).queryByText(term)?.nextElementSibling;
  expect(within(details).getByText("Time runs out.")).toBeTruthy();
  expect(fact("Studios")?.textContent).toBe("Syncopy and Warner Bros. Pictures");
  expect(fact("Countries")?.textContent).toBe("United Kingdom and United States");
  // In its own language, marked as such.
  expect(fact("Original title")?.querySelector("[lang=fr]")?.textContent).toBe("Tenet: Inversion");
  expect(within(details).getByText("Original language")).toBeTruthy();
  expect(fact("Original language")?.textContent).toBe("French");
  // The outside score, named by where it's from.
  expect(fact("TMDB score")?.textContent).toBe("7.2 out of 10 · 22.4K votes");
  // Each picture, best first; the languages it's heard in; audio description.
  expect(fact("Picture and sound")?.textContent).toBe("4K HDR, 1080p · English and French 5.1 · Audio description");
  // Two genres in the facts line.
  expect(screen.getByText("Action, Thriller")).toBeTruthy();
  expect(screen.queryByText(/Science Fiction/)).toBeNull();
});

test("a sparse film's details have only what it has, and no row of faces", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...tenet, credits: [], original_language: "en", studios: [], countries: [] },
    }),
  });
  start("/works/w1");
  const details = await screen.findByRole("region", { name: "Details" });
  expect(
    within(details)
      .getAllByRole("term")
      .map((dt) => dt.textContent),
  ).toEqual(["Released", "Picture and sound", "Labels"]);
  expect(details.classList.contains("no-lead")).toBe(true);
  expect(screen.queryByRole("region", { name: "Cast & crew" })).toBeNull();
});

test("a film whose only people are its bylines' has no Cast & crew row, its director a link", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...tenet,
        credits: [{ person: "p3", name: "Christopher Nolan", role: "director", photo: photo("p3") }],
      },
    }),
  });
  start("/works/w1");
  const details = await screen.findByRole("region", { name: "Details" });
  expect(within(details).getByRole("link", { name: "Christopher Nolan" }).getAttribute("href")).toBe("/people/p3");
  expect(screen.queryByRole("region", { name: "Cast & crew" })).toBeNull();
  expect(screen.queryByRole("link", { name: /See all/ })).toBeNull();
});

test("with no cast but others besides its bylines' people, the row stays with See all", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...tenet,
        credits: [
          { person: "p3", name: "Christopher Nolan", role: "director", photo: photo("p3") },
          { person: "p4", name: "Emma Thomas", role: "producer" },
        ],
      },
    }),
  });
  start("/works/w1");
  const row = await screen.findByRole("region", { name: "Cast & crew" });
  expect(within(row).getByRole("link", { name: "See all 2" }).getAttribute("href")).toBe("/works/w1/cast");
});

test("How it plays doesn't say a track is the original, which its menu does", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...tenet,
        copies: [
          {
            ...tenet.copies[0],
            audio: 1,
            audio_tracks: [
              {
                id: 1,
                codec: "eac3",
                language: "en",
                channels: 6,
                title: null,
                default: true,
                original: true,
                label_marks: ["original"],
              },
            ],
          },
        ],
      },
    }),
  });
  start("/works/w1");
  await waitFor(() => expect(document.querySelector(".play-settings")?.textContent).toMatch(/English 5\.1/));
  expect(document.querySelector(".play-settings")?.textContent).not.toMatch(/Original/);
});

test("More like this is a shelf of poster cards, left out when there's nothing like it", async () => {
  const card = (id: string, title: string, year: number) => ({
    id,
    kind: "movie",
    title,
    year,
    available: true,
    copies: 1,
    ids: [],
    listable: true,
    origin: "provider",
    watched: false,
  });
  let related = [card("w2", "Inception", 2010), card("w3", "Interstellar", 2014)];
  const sent = signedIn({ "GET /api/v1/works/w1/related": () => ({ status: 200, body: { items: related } }) });
  start("/works/w1");
  const row = await screen.findByRole("region", { name: "More like this" });
  expect(within(row).getByRole("link", { name: "Inception 2010" }).getAttribute("href")).toBe("/works/w2");
  expect(within(row).getByRole("link", { name: "Interstellar 2014" })).toBeTruthy();
  expect(sent.some((s) => s.route === "GET /api/v1/works/w1/related")).toBe(true);

  cleanup();
  related = [];
  signedIn({ "GET /api/v1/works/w1/related": () => ({ status: 200, body: { items: related } }) });
  start("/works/w1");
  await screen.findByRole("region", { name: "Details" });
  await waitFor(() => expect(screen.queryByRole("region", { name: "More like this" })).toBeNull());
});

test("opening a work's page has the start of what Play plays read ahead, and From the start's as it's pointed at", async () => {
  const sent = signedIn({ "POST /api/v1/play/ahead": () => ({ status: 202 }) });
  const user = userEvent.setup();
  start("/works/w1");
  await screen.findByRole("heading", { level: 1, name: "Tenet" });
  const reads = () =>
    sent.filter((s) => s.route === "POST /api/v1/play/ahead").map((s) => s.body as { start_ms: unknown });
  await waitFor(() => expect(reads().length).toBe(1));
  // Not watched: Play plays from the start.
  expect(reads()[0]).toMatchObject({ work: "w1", start_ms: 0 });
  // Pointed at, Play is read already: not asked again.
  await user.hover(screen.getByRole("button", { name: "Play" }));
  expect(reads().length).toBe(1);
});

test("a long list of credits can be searched by name or role", async () => {
  const many = Array.from({ length: 30 }, (_, i) => ({
    person: `x${i}`,
    name: `Actor ${i}`,
    role: "cast",
    character: `Part ${i}`,
  }));
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, credits: [...tenet.credits, ...many] } }),
  });
  const user = userEvent.setup();
  start("/works/w1/cast");

  const find = await screen.findByRole("searchbox", { name: "Find a person or role in these credits" });
  await user.type(find, "music");
  const credits = document.querySelector<HTMLElement>(".credits")!;
  expect(within(credits).getByText("1 of 35 credits")).toBeTruthy();
  expect(
    within(credits)
      .getAllByRole("link")
      .map((a) => a.textContent),
  ).toEqual(["Ludwig Göransson"]);
  await user.clear(find);
  await user.type(find, "nobody");
  expect(within(credits).getByText("No matching credits.")).toBeTruthy();
  await user.click(within(credits).getByRole("button", { name: "Clear search" }));
  expect(within(credits).getByText("35 credits")).toBeTruthy();
});

test("members have no administrators' tools in More, nor the copies' files", async () => {
  signedIn(
    {
      "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, copies: [{ ...tenet.copies[0], files: [] }] } }),
    },
    member,
  );
  const user = userEvent.setup();
  start("/works/w1");
  expect(await screen.findByRole("heading", { level: 1, name: "Tenet" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "More" }));
  expect(screen.getByRole("button", { name: /Mark as watched/ })).toBeTruthy();
  expect(screen.queryByText("For administrators")).toBeNull();
  expect(screen.queryByRole("button", { name: /Edit details/ })).toBeNull();
  expect(screen.queryByText("Copies and files")).toBeNull();
});

test("Copies and files, folded at the foot, says how each copy's files were read", async () => {
  signedIn();
  const user = userEvent.setup();
  start("/works/w1");

  const files = await screen.findByRole("region", { name: "Copies and files Administrators" });
  const fold = files.querySelector("details.files-fold") as HTMLDetailsElement;
  expect(fold.open).toBe(false);
  await user.click(within(files).getByRole("heading", { name: "Copies and files Administrators" }));
  expect(fold.open).toBe(true);
  expect(within(files).getByText("4K · HDR10")).toBeTruthy();
  expect(within(files).getByText("Online")).toBeTruthy();
  expect(within(files).getByText("Movies/Tenet (2020)/Tenet.mkv")).toBeTruthy();
  expect(within(files).getByText("matroska")).toBeTruthy();
  expect(within(files).getByText(/^hevc · 3840 × 1600 · 52\.1\sMbps$/)).toBeTruthy();
  expect(within(files).getByText("English 5.1")).toBeTruthy();
  expect(within(files).getAllByText(/^58\.2\sGB$/).length).toBeGreaterThan(0);
});

/** Tenet's copy's seek previews as `state` says, and Copies and files and the copy opened. */
async function copyPreviews(state: Record<string, unknown>, routes: Record<string, Handler> = {}) {
  const sent = signedIn({
    "GET /api/v1/works/w1/previews": () => ({ status: 200, body: { items: [{ copy: "c1", file: "f1", ...state }] } }),
    ...routes,
  });
  const user = userEvent.setup();
  start("/works/w1");
  const files = await screen.findByRole("region", { name: "Copies and files Administrators" });
  await user.click(within(files).getByRole("heading", { name: "Copies and files Administrators" }));
  await user.click(within(files).getByText("4K · HDR10"));
  const row = (await within(files).findByText("Seek previews")).nextElementSibling as HTMLElement;
  return { sent, user, files, row };
}

const justNow = () => new Date(Date.now() - 60_000).toISOString();

test.each([
  [{ state: "made", sheets: 9, bytes: 3_200_000 }, /^Made · 9 sheets, 3\.2\sMB$/],
  [{ state: "making", opened: true, progress: 62 }, /^Being made now, since this page opened · 62\s%$/],
  [{ state: "waiting" }, /^In line behind another title someone opened$/],
  [{ state: "waiting", tried_again: true }, /^Trying again: next in line$/],
  [{ state: "making", tried_again: true, progress: 38 }, /^Being made again, as you asked · 38\s%$/],
  [
    { state: "made", sheets: 9, bytes: 3_200_000, tried_again: true, ended: justNow() },
    /^Made just now, when tried again · 9 sheets, 3\.2\sMB$/,
  ],
  [{ state: "offline" }, /^Waiting for its folder to come back$/],
  [{ state: "later" }, /^Not made yet: in the backlog$/],
  [{ state: "none", strm: true }, /^None: \.strm copies don't get them\. The seek bar shows the time and chapter/],
  [{ state: "none" }, /^None: only copies in folders on this server get them\./],
  [
    { state: "none", several_files: true },
    /^None: copies in several files don't get them\. The seek bar shows the time and chapter, without a picture\.$/,
  ],
])("a copy's seek previews say where they are: %o", async (state, words) => {
  const { row } = await copyPreviews(state);
  expect(row.textContent).toMatch(words);
  expect(within(row).queryByRole("button")).toBeNull();
});

test("a copy's seek previews off for its library say so, with Change to its page", async () => {
  const { row } = await copyPreviews({ state: "off", library: { id: "l1", name: "Movies" } });
  expect(row.textContent).toBe("Off for Movies · Change");
  expect(within(row).getByRole("link", { name: "Change" }).getAttribute("href")).toBe("/settings/libraries/l1");
});

test("a copy's seek previews that failed again say so, the same way, with Try again", async () => {
  const { row } = await copyPreviews({
    state: "failed",
    reason: "unreadable",
    tried_again: true,
    ended: justNow(),
    same_way: true,
  });
  expect(row.textContent).toMatch(/^Failed again just now, the same way: /);
  expect(within(row).getByRole("button", { name: "Try making this copy's seek previews again" })).toBeTruthy();
});

test.each([
  ["unreadable", "Couldn't be made: the file looks damaged: its video couldn't be read."],
  ["refused", "Couldn't be made: the transcoder found no video in it, or couldn't tell how long it runs."],
])("why a copy's seek previews couldn't be made goes on from the colon: %s", async (reason, words) => {
  const { row } = await copyPreviews({ state: "failed", reason });
  expect(row.querySelector("span")?.textContent).toBe(words);
});

test("Try again on a copy's seek previews keeps it marked as being tried again, focus on the copy", async () => {
  let asked = false;
  const { sent, user, row, files } = await copyPreviews(
    { state: "failed", reason: "unreadable" },
    {
      "GET /api/v1/works/w1/previews": () => ({
        status: 200,
        body: {
          items: [
            asked
              ? { copy: "c1", file: "f1", state: "waiting", tried_again: true }
              : { copy: "c1", file: "f1", state: "failed", reason: "unreadable" },
          ],
        },
      }),
      "POST /api/v1/libraries/background/previews/failed/f1/retry": () => {
        asked = true;
        return { status: 202, body: { ok: true } };
      },
    },
  );
  expect(row.textContent).toMatch(/^Couldn't be made: /);
  await user.click(within(row).getByRole("button", { name: "Try making this copy's seek previews again" }));
  expect(sent.some((r) => r.route === "POST /api/v1/libraries/background/previews/failed/f1/retry")).toBe(true);
  expect(await within(row).findByText("Trying again: next in line")).toBeTruthy();
  expect(within(row).queryByRole("button")).toBeNull();
  expect(document.activeElement).toBe(within(files).getByText("4K · HDR10").closest("summary"));
  expect(await screen.findByText("Trying again. Its seek previews are next in line.")).toBeTruthy();
});

test("Try again on a copy's seek previews that can't be made now says why, the button kept", async () => {
  const why = "It can't be tried now: the folder it's in is offline.";
  const { user, row } = await copyPreviews(
    { state: "failed", reason: "unreadable" },
    {
      "POST /api/v1/libraries/background/previews/failed/f1/retry": () => ({
        status: 409,
        body: { code: "conflict", message: why, details: { reason: "offline" } },
      }),
    },
  );
  const again = within(row).getByRole("button", { name: "Try making this copy's seek previews again" });
  await user.click(again);
  await waitFor(() => expect(row.querySelector("span")?.textContent).toContain(why));
  expect(row.contains(again)).toBe(true);
});

test("Fix the match lists the candidates with why they scored, and choosing one matches it", async () => {
  const sent = signedIn({
    "GET /api/v1/metadata/candidates": (_, url) => ({
      status: 200,
      body: {
        items:
          url.searchParams.get("title") === "Tenet"
            ? [
                {
                  provider: "tmdb",
                  id: "577922",
                  kind: "movie",
                  title: "Tenet",
                  year: 2020,
                  score: 96,
                  same_title: true,
                  years_off: 0,
                },
                {
                  provider: "tmdb",
                  id: "999",
                  kind: "movie",
                  title: "Tenet",
                  year: 2018,
                  score: 70,
                  same_title: true,
                  years_off: 2,
                  poster: "/api/v1/metadata/posters/tmdb/tenet.jpg",
                },
              ]
            : [
                {
                  provider: "tmdb",
                  id: "5",
                  kind: "movie",
                  title: "Ten Nights",
                  year: 1999,
                  score: 30,
                  same_title: false,
                  years_off: null,
                },
              ],
      },
    }),
    "POST /api/v1/works/w1/match": () => ({ status: 200, body: { work: "w1", merged: false } }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  await user.click(await screen.findByRole("button", { name: "More" }));
  const more = screen.getByRole("dialog", { name: "More for Tenet" });
  expect(within(more).getByText("Matched to TMDB 577922")).toBeTruthy();
  await user.click(within(more).getByRole("button", { name: /Fix the match/ }));

  const dialog = screen.getByRole("dialog", { name: "Fix the match" });
  expect(within(dialog).getByText(/Now matched to/).textContent).toContain("Tenet (2020), TMDB 577922");
  const list = await within(dialog).findByRole("list", { name: "Candidates, best first" });
  const [current, other] = within(list)
    .getAllByRole("listitem")
    .filter((li) => li.classList.contains("cand"));
  // The current match can't be chosen again.
  expect(within(current!).getByText("Current match")).toBeTruthy();
  expect(within(current!).queryByRole("button")).toBeNull();
  expect(within(other!).getByText("The year is 2 years off")).toBeTruthy();
  expect(within(other!).getByText(/Score 70/)).toBeTruthy();
  // Its poster, served through Bosh.
  expect(other!.querySelector("img")?.getAttribute("src")).toBe("/api/v1/metadata/posters/tmdb/tenet.jpg");
  expect(sent.find((s) => s.route === "GET /api/v1/metadata/candidates")).toBeTruthy();

  // Searching again asks with the new words.
  const title = within(dialog).getByRole("textbox", { name: "Title" });
  await user.clear(title);
  await user.type(title, "Ten Nights");
  await user.clear(within(dialog).getByRole("textbox", { name: "Year (optional)" }));
  await user.click(within(dialog).getByRole("button", { name: "Search" }));
  expect(await within(dialog).findByText("Ten Nights")).toBeTruthy();
  expect(within(dialog).getByText("The title differs")).toBeTruthy();

  await user.click(within(dialog).getByRole("button", { name: "Choose Ten Nights (1999)" }));
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/works/w1/match")).toBe(true));
  expect(sent.find((s) => s.route === "POST /api/v1/works/w1/match")?.body).toEqual({ provider: "tmdb", id: "5" });
  expect(await screen.findByText("Matched to Ten Nights (1999). Bosh is fetching its artwork.")).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Fix the match" })).toBeNull();
});

test("an id entered that the provider doesn't have says so by the field, and a match merged goes to the work it joined", async () => {
  let tries = 0;
  const sent = signedIn({
    "GET /api/v1/metadata/candidates": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/works/w1/match": () => {
      tries += 1;
      return tries === 1
        ? {
            status: 422,
            body: {
              code: "invalid",
              message: "Check the fields.",
              details: { fields: { id: "The provider has nothing with that id." } },
            },
          }
        : { status: 200, body: { work: "w2", merged: true } };
    },
    "GET /api/v1/works/w2": () => ({ status: 200, body: { ...tenet, id: "w2" } }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Fix the match/ }));
  const dialog = screen.getByRole("dialog", { name: "Fix the match" });
  expect(await within(dialog).findByText(/No candidates/)).toBeTruthy();
  await user.selectOptions(within(dialog).getByRole("combobox", { name: "Provider" }), "imdb");
  await user.type(within(dialog).getByRole("textbox", { name: "Id" }), "tt0000001");
  await user.click(within(dialog).getByRole("button", { name: "Look up" }));
  expect(await within(dialog).findByText("The provider has nothing with that id.")).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/works/w1/match")?.body).toEqual({
    provider: "imdb",
    id: "tt0000001",
  });

  await user.click(within(dialog).getByRole("button", { name: "Look up" }));
  await vi.waitFor(() => expect(at.current).toBe("/works/w2"));
  expect(await screen.findByText(/this copy joined it/)).toBeTruthy();
});

const fields = (title: { value: string; source: string; replaced?: unknown }) => ({
  provider: "tmdb",
  fields: [
    { field: "title", ...title },
    { field: "sort_title", value: title.value, source: "provider" },
    { field: "date", value: "2020-08-26", source: "provider" },
    { field: "genres", value: ["Action", "Thriller"], source: "provider" },
    { field: "summary", value: "Armed with only one word.", source: "provider" },
  ],
});

test("Edit details writes nothing until Save, then every change in one request", async () => {
  const edited = fields({
    value: "Tenet (IMAX)",
    source: "owner",
    replaced: { value: "Tenet", source: "provider", on: Date.UTC(2026, 10, 24, 12) },
  });
  const sent = signedIn({
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
    "PATCH /api/v1/works/w1/fields": () => ({ status: 200, body: edited }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  const more = await screen.findByRole("button", { name: "More" });
  await user.click(more);
  await user.click(screen.getByRole("button", { name: /Edit details/ }));
  const dialog = screen.getByRole("dialog", { name: "Edit details" });
  const title = await within(dialog).findByRole("textbox", { name: "Title" });
  expect(within(dialog).getAllByText("From TMDB").length).toBe(5);
  expect((within(dialog).getByRole("textbox", { name: "Genres" }) as HTMLInputElement).value).toBe("Action, Thriller");
  expect(within(dialog).queryByText(/save as you/i)).toBeNull();

  // Save is grayed out until something changes, and still focusable.
  const save = within(dialog).getByRole("button", { name: "Save" });
  expect(save.getAttribute("aria-disabled")).toBe("true");
  expect(save.hasAttribute("disabled")).toBe(false);
  await user.click(save);
  expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(false);

  // Typing and leaving a field writes nothing.
  await user.clear(title);
  await user.type(title, "Tenet (IMAX)");
  await user.tab();
  const genres = within(dialog).getByRole("textbox", { name: "Genres" });
  await user.clear(genres);
  await user.type(genres, "Action, Science Fiction,");
  await user.tab();
  expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(false);
  expect(save.getAttribute("aria-disabled")).toBe("false");

  // Put back by hand, it's grayed out again.
  await user.clear(genres);
  await user.type(genres, "Action, Thriller");
  await user.clear(title);
  await user.type(title, "Tenet");
  expect(save.getAttribute("aria-disabled")).toBe("true");
  await user.clear(title);
  await user.type(title, "Tenet (IMAX)");
  await user.clear(genres);
  await user.type(genres, "Action, Science Fiction,");

  // Enter in a field is Save.
  await user.keyboard("{Enter}");
  await vi.waitFor(() => expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(true));
  // One request, both fields: written all or none.
  const patches = sent.filter((s) => s.route === "PATCH /api/v1/works/w1/fields");
  expect(patches.length).toBe(1);
  expect(patches[0]?.body).toEqual({
    set: { title: "Tenet (IMAX)", genres: ["Action", "Science Fiction"] },
    revert: [],
  });
  // Closed, focus back on More, and said quietly.
  await vi.waitFor(() => expect(screen.queryByRole("dialog", { name: "Edit details" })).toBeNull());
  await vi.waitFor(() => expect(document.activeElement).toBe(more));
  await vi.waitFor(() =>
    expect(document.getElementById("announce")?.textContent).toBe("Saved: Tenet (IMAX)'s title and genres."),
  );
});

test("Edit details says which country a rating is for, where that's known", async () => {
  let rating: Record<string, unknown> = {};
  signedIn({
    "GET /api/v1/works/w1/fields": () => ({
      status: 200,
      body: { provider: "tmdb", fields: [{ field: "content_rating", value: "PG-13", source: "provider", ...rating }] },
    }),
  });
  const on = Date.UTC(2026, 10, 24, 12);
  const replaced = { value: "PG-13", source: "provider", on };
  const rows: [given: Record<string, unknown>, said: string, goesBack?: string][] = [
    [{ country: "US" }, "From TMDB, for the United States"],
    [{ country: "DE" }, "From TMDB, for Germany"],
    // Unknown, or one the browser has no name for: nothing said of it.
    [{}, "From TMDB"],
    [{ country: "ZZ" }, "From TMDB"],
    [{ country: "XQ" }, "From TMDB"],
    [{ value: null, source: "generated" }, "Not set"],
    // The country of the one replaced is said only where it's another.
    [
      { value: "15", source: "owner", country: "GB", replaced: { ...replaced, country: "US" } },
      "Your edit, Nov 24, 2026, for the United Kingdom. It replaced the value from TMDB, for the United States: “PG-13”.",
      "TMDB's, for the United States: “PG-13”. It goes back on Save.",
    ],
    [
      { value: "R", source: "owner", country: "US", replaced: { ...replaced, country: "US" } },
      "Your edit, Nov 24, 2026, for the United States. It replaced the value from TMDB: “PG-13”.",
      "TMDB's: “PG-13”. It goes back on Save.",
    ],
  ];
  for (const [given, said, goesBack] of rows) {
    rating = given;
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "More" }));
    await user.click(screen.getByRole("button", { name: /Edit details/ }));
    const field = await screen.findByRole("textbox", { name: "Rating" });
    const line = document.getElementById(field.getAttribute("aria-describedby")!)!;
    expect(line.querySelector("span")?.textContent).toBe(said);
    if (goesBack) {
      await user.click(within(line).getByRole("button", { name: "Use TMDB's" }));
      expect(line.querySelector("span")?.textContent).toBe(goesBack);
    }
    cleanup();
  }
});

test("Use TMDB's only changes the form, Keep mine undoes it, and Save takes the field back", async () => {
  const edited = fields({
    value: "Tenet (IMAX)",
    source: "owner",
    replaced: { value: "Tenet", source: "provider", on: Date.UTC(2026, 10, 24, 12) },
  });
  const sent = signedIn({
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: edited }),
    "PATCH /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Edit details/ }));
  const dialog = screen.getByRole("dialog", { name: "Edit details" });
  const title = (await within(dialog).findByRole("textbox", { name: "Title" })) as HTMLInputElement;
  expect(within(dialog).getByText(/Your edit, Nov 24, 2026\. It replaced the value from TMDB: “Tenet”/)).toBeTruthy();

  await user.click(within(dialog).getByRole("button", { name: "Use TMDB's" }));
  expect(title.value).toBe("Tenet");
  expect(within(dialog).getByText("TMDB's: “Tenet”. It goes back on Save.")).toBeTruthy();
  expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(false);
  // Focus goes to Keep mine, which takes the place of what was pressed.
  const keep = within(dialog).getByRole("button", { name: "Keep mine" });
  await vi.waitFor(() => expect(document.activeElement).toBe(keep));

  await user.click(keep);
  expect(title.value).toBe("Tenet (IMAX)");
  expect(within(dialog).getByRole("button", { name: "Save" }).getAttribute("aria-disabled")).toBe("true");
  await vi.waitFor(() =>
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Use TMDB's" })),
  );

  await user.click(within(dialog).getByRole("button", { name: "Use TMDB's" }));
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  await vi.waitFor(() => expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(true));
  expect(sent.find((s) => s.route === "PATCH /api/v1/works/w1/fields")?.body).toEqual({ set: {}, revert: ["title"] });
});

test("on a TV, the OK that ends a date's edit doesn't save Edit details", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
    "PATCH /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
  });
  startTv();
  setTvMode(true);
  try {
    const user = userEvent.setup();
    start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "More" }));
    await user.click(screen.getByRole("button", { name: /Edit details/ }));
    const dialog = screen.getByRole("dialog", { name: "Edit details" });
    const date = await within(dialog).findByLabelText("Release date");
    date.focus();
    fireEvent.keyDown(date, { key: "Enter" });
    fireEvent.change(date, { target: { value: "2020-08-27" } });
    fireEvent.keyDown(date, { key: "Enter" });
    expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(false);
    // In a field of words, OK is still Save.
    within(dialog).getByRole("textbox", { name: "Title" }).focus();
    fireEvent.keyDown(document.activeElement!, { key: "Enter" });
    await vi.waitFor(() => expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(true));
  } finally {
    stopTv();
    sessionStorage.clear();
    document.documentElement.classList.remove("tv");
  }
});

test("Edit details says why a value was refused, by its field, and saves nothing", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
    "PATCH /api/v1/works/w1/fields": () => ({
      status: 422,
      body: {
        code: "invalid",
        message: "Check the fields.",
        details: { fields: { title: "A title can't be that long." } },
      },
    }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Edit details/ }));
  const dialog = screen.getByRole("dialog", { name: "Edit details" });
  const title = await within(dialog).findByRole("textbox", { name: "Title" });

  // An empty title is checked first, and nothing is sent.
  await user.clear(title);
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(await within(dialog).findByText("Give it a title.")).toBeTruthy();
  expect(title.getAttribute("aria-invalid")).toBe("true");
  await vi.waitFor(() => expect(document.activeElement).toBe(title));
  expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(false);

  await user.type(title, "Tenet!");
  expect(within(dialog).queryByText("Give it a title.")).toBeNull();
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(await within(dialog).findByText("A title can't be that long.")).toBeTruthy();
  expect(title.getAttribute("aria-invalid")).toBe("true");
  // It stays open with the change kept.
  expect((title as HTMLInputElement).value).toBe("Tenet!");
});

test("Edit details takes focus to a refused field with its reason, whenever a frame comes, unless the person moved on", async () => {
  const it = held();
  signedIn({
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
    "PATCH /api/v1/works/w1/fields": it.route,
  });
  const { client } = start("/works/w1");
  await press("More");
  await press(/Edit details/);
  const dialog = screen.getByRole("dialog", { name: "Edit details" });
  const title = await within(dialog).findByRole("textbox", { name: "Title" });
  framesAtOnce();
  await userEvent.clear(title);
  await press("Save", dialog);
  expect(focused()).toBe(title);
  expect(describedAs()).toMatch(/Give it a title\./);
  await userEvent.paste("Tenet!");
  await press("Save", dialog);
  await it.answer(refused({ title: "A title can't be that long." }));
  await settled(client);
  expect(focused()).toBe(title);
  expect(describedAs()).toMatch(/A title can't be that long\./);
  await press("Save", dialog);
  await it.sent();
  const genres = within(dialog).getByRole("textbox", { name: "Genres" });
  act(() => genres.focus());
  await it.answer(refused({ title: "A title can't be that long." }));
  await settled(client);
  expect(title.getAttribute("aria-invalid")).toBe("true");
  expect(focused()).toBe(genres);
  // Failed for something else, the title isn't blamed again.
  await press("Save", dialog);
  await it.answer(broken);
  await settled(client);
  expect(within(dialog).getByText("Something went wrong.")).toBeTruthy();
  expect(title.getAttribute("aria-invalid")).toBeNull();
  expect(focused()).toBe(within(dialog).getByRole("button", { name: "Save" }));
});

test("backing out of a changed Edit details asks first, on every way out; unchanged, it closes at once", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  const more = await screen.findByRole("button", { name: "More" });
  const open = async () => {
    await user.click(more);
    await user.click(screen.getByRole("button", { name: /Edit details/ }));
    const dialog = screen.getByRole("dialog", { name: "Edit details" });
    return { dialog, title: await within(dialog).findByRole("textbox", { name: "Title" }) };
  };

  // Unchanged: Cancel closes at once.
  let { dialog, title } = await open();
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog", { name: "Edit details" })).toBeNull();
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();

  // Unchanged: a TV's Back (cancel) closes at once.
  ({ dialog } = await open());
  dialog.dispatchEvent(new Event("cancel", { cancelable: true }));
  await vi.waitFor(() => expect(screen.queryByRole("dialog", { name: "Edit details" })).toBeNull());

  // Changed: each way out asks, and Keep editing returns with the change.
  // Each way, and where focus is when it's taken: Keep editing puts it back there.
  const ways: [string, (d: HTMLElement) => Promise<HTMLElement>][] = [
    [
      "Cancel",
      async (d) => {
        const button = within(d).getByRole("button", { name: "Cancel" });
        await user.click(button);
        return button;
      },
    ],
    [
      "the close button",
      async (d) => {
        const button = within(d).getByRole("button", { name: "Close" });
        await user.click(button);
        return button;
      },
    ],
    [
      "Escape",
      async () => {
        await user.keyboard("{Escape}");
        return title;
      },
    ],
    [
      "Back",
      async (d) => {
        d.dispatchEvent(new Event("cancel", { cancelable: true }));
        return title;
      },
    ],
    [
      "a click outside",
      async (d) => {
        fireEvent.pointerDown(d, { clientX: 900, clientY: 900 });
        fireEvent.click(d, { clientX: 900, clientY: 900 });
        return title;
      },
    ],
  ];
  ({ dialog, title } = await open());
  await user.type(title, "!");
  for (const [way, go] of ways) {
    title.focus();
    const from = await go(dialog);
    const ask = await screen.findByRole("dialog", { name: "Discard changes?" }, { timeout: 2000 }).catch(() => {
      throw new Error(`${way} didn't ask`);
    });
    expect(within(ask).getByText("Your changes to Tenet's details aren't saved.")).toBeTruthy();
    const keep = within(ask).getByRole("button", { name: "Keep editing" });
    expect(document.activeElement).toBe(keep);
    expect(within(ask).getByRole("button", { name: "Discard changes" }).className).toContain("bg-danger");
    await user.click(keep);
    await vi.waitFor(() => expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull());
    expect(screen.getByRole("dialog", { name: "Edit details" })).toBeTruthy();
    expect((title as HTMLInputElement).value).toBe("Tenet!");
    // Focus where it was.
    await vi.waitFor(() => expect(document.activeElement).toBe(from));
  }

  // Back on the question is Keep editing.
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  const ask = await screen.findByRole("dialog", { name: "Discard changes?" });
  ask.dispatchEvent(new Event("cancel", { cancelable: true }));
  await vi.waitFor(() => expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull());
  expect(screen.getByRole("dialog", { name: "Edit details" })).toBeTruthy();

  // A held Escape, or one ending composing text, doesn't ask.
  fireEvent.keyDown(title, { key: "Escape", repeat: true });
  fireEvent.keyDown(title, { key: "Escape", isComposing: true });
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();

  // A drag from a field that ends outside isn't a click outside.
  fireEvent.pointerDown(title, { clientX: 10, clientY: 10 });
  fireEvent.click(dialog, { clientX: 900, clientY: 900 });
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();

  // Discard closes both, writes nothing, and focus goes back to More.
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await user.click(
    within(await screen.findByRole("dialog", { name: "Discard changes?" })).getByRole("button", {
      name: "Discard changes",
    }),
  );
  await vi.waitFor(() => expect(screen.queryByRole("dialog", { name: "Edit details" })).toBeNull());
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();
  await vi.waitFor(() => expect(document.activeElement).toBe(more));
  expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/fields")).toBe(false);
});

test("a changed dialog asks before the tab closes; an unchanged one doesn't", async () => {
  signedIn({
    "GET /api/v1/works/w1/fields": () => ({ status: 200, body: fields({ value: "Tenet", source: "provider" }) }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Edit details/ }));
  const dialog = screen.getByRole("dialog", { name: "Edit details" });
  const title = await within(dialog).findByRole("textbox", { name: "Title" });
  const leave = () => {
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  };
  expect(leave()).toBe(false);
  await user.type(title, "!");
  expect(leave()).toBe(true);
});

test("Choose artwork holds the choices until Save, then writes both kinds at once", async () => {
  let byOwner = false;
  const sent = signedIn({
    "GET /api/v1/works/w1/artwork": () => ({
      status: 200,
      body: {
        kinds: [
          {
            kind: "poster",
            by_owner: byOwner,
            options: [
              {
                id: "a1",
                source: "provider",
                language: "en",
                width: 2000,
                height: 3000,
                chosen: !byOwner,
                address: "/api/v1/works/w1/artwork/options/a1",
              },
              {
                id: "a2",
                source: "provider",
                language: "fr",
                width: 1000,
                height: 1500,
                chosen: byOwner,
                address: "/api/v1/works/w1/artwork/options/a2",
              },
            ],
          },
          {
            kind: "backdrop",
            by_owner: false,
            options: [
              {
                id: "b1",
                source: "provider",
                language: null,
                width: 3840,
                height: 2160,
                chosen: true,
                address: "/api/v1/works/w1/artwork/options/b1",
              },
            ],
          },
        ],
      },
    }),
    "PATCH /api/v1/works/w1/artwork": () => {
      byOwner = true;
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start("/works/w1");

  const more = await screen.findByRole("button", { name: "More" });
  await user.click(more);
  await user.click(screen.getByRole("button", { name: /Choose artwork/ }));
  const dialog = screen.getByRole("dialog", { name: "Choose artwork" });
  const posterTab = await within(dialog).findByRole("tab", { name: "Poster" });
  expect(posterTab.getAttribute("aria-selected")).toBe("true");
  expect(within(dialog).queryByText(/saves at once/)).toBeNull();
  const poster = within(dialog).getByRole("tabpanel", { name: "Poster" });
  expect((within(poster).getByRole("radio", { name: /Automatic choice/ }) as HTMLInputElement).checked).toBe(true);
  expect(within(poster).getByText("Shown now", { exact: false })).toBeTruthy();
  const save = within(dialog).getByRole("button", { name: "Save" });
  expect(save.getAttribute("aria-disabled")).toBe("true");

  // A choice changes the form only.
  await user.click(within(poster).getByRole("radio", { name: "TMDB · French, 1000 × 1500" }));
  expect((within(poster).getByRole("radio", { name: "TMDB · French, 1000 × 1500" }) as HTMLInputElement).checked).toBe(
    true,
  );
  expect(sent.some((s) => s.route.startsWith("PATCH /api/v1/works/w1/artwork"))).toBe(false);
  expect(sent.some((s) => s.route.startsWith("PUT /api/v1/works/w1/artwork"))).toBe(false);
  expect(save.getAttribute("aria-disabled")).toBe("false");

  // Back to what's saved, nothing's changed.
  await user.click(within(poster).getByRole("radio", { name: /Automatic choice/ }));
  expect(save.getAttribute("aria-disabled")).toBe("true");
  await user.click(within(poster).getByRole("radio", { name: "TMDB · French, 1000 × 1500" }));

  // The arrow keys move between the kinds.
  posterTab.focus();
  await user.keyboard("{ArrowRight}");
  const backdrop = within(dialog).getByRole("tabpanel", { name: "Backdrop" });
  expect(within(backdrop).getByText("TMDB · No text")).toBeTruthy();
  expect(within(dialog).getByRole("tab", { name: "Backdrop" }).getAttribute("aria-selected")).toBe("true");
  // Right to left, the tab before is at the right.
  document.documentElement.dir = "rtl";
  await user.keyboard("{ArrowRight}");
  document.documentElement.removeAttribute("dir");
  expect(document.activeElement).toBe(posterTab);
  await user.keyboard("{ArrowRight}");
  await user.click(within(backdrop).getByRole("radio", { name: "TMDB · No text, 3840 × 2160" }));

  // A changed Choose artwork asks before backing out.
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  const ask = await screen.findByRole("dialog", { name: "Discard changes?" });
  expect(within(ask).getByText("Your changes to Tenet's artwork aren't saved.")).toBeTruthy();
  await user.click(within(ask).getByRole("button", { name: "Keep editing" }));

  await user.click(save);
  await vi.waitFor(() => expect(sent.some((s) => s.route === "PATCH /api/v1/works/w1/artwork")).toBe(true));
  const patches = sent.filter((s) => s.route === "PATCH /api/v1/works/w1/artwork");
  expect(patches.length).toBe(1);
  expect(patches[0]?.body).toEqual({ choose: { poster: "a2", backdrop: "b1" } });
  await vi.waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose artwork" })).toBeNull());
  await vi.waitFor(() => expect(document.activeElement).toBe(more));
  await vi.waitFor(() =>
    expect(document.getElementById("announce")?.textContent).toBe("Saved. This poster and backdrop show for everyone."),
  );
});

test("a film's page leads with its backdrop and logo, no poster, the title kept for screen readers", async () => {
  const picture = (kind: string) => ({ address: `/api/v1/works/w1/artwork/${kind}?v=ab`, hash: "ab" });
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...tenet,
        poster: { ...picture("poster"), width: 780, height: 1170 },
        backdrop: { ...picture("backdrop"), width: 3840, height: 2160 },
        logo: { ...picture("logo"), width: 612, height: 236 },
        logo_tone: "light",
      },
    }),
  });
  start("/works/w1");
  const heading = await screen.findByRole("heading", { level: 1, name: "Tenet" });
  const logo = heading.querySelector("img.title-logo")!;
  expect(logo.getAttribute("alt")).toBe("");
  expect(logo.getAttribute("src")).toBe("/api/v1/works/w1/artwork/logo?v=ab");
  const hero = heading.closest(".film-banner")!;
  expect(hero.classList.contains("has-art")).toBe(true);
  // The story and the actions sit in the hero on a wide screen; no poster anywhere.
  expect(within(hero as HTMLElement).getByText(tenet.summary)).toBeTruthy();
  expect(within(hero as HTMLElement).getByRole("button", { name: /^Play/ })).toBeTruthy();
  expect(document.querySelector('img[src*="artwork/poster"]')).toBeNull();
});

test("a work without a backdrop leads with its poster blurred, and a dark logo shows the title as text", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: {
        ...tenet,
        poster: { address: "/api/v1/works/w1/artwork/poster?v=ab", hash: "ab", width: 780, height: 1170 },
        logo: { address: "/api/v1/works/w1/artwork/logo?v=ab", hash: "ab", width: 612, height: 236 },
        logo_tone: "dark",
      },
    }),
  });
  start("/works/w1");
  const heading = await screen.findByRole("heading", { level: 1, name: "Tenet" });
  expect(heading.querySelector("img")).toBeNull();
  const blurred = heading.closest(".film-banner")!.querySelector("img.lead-blur");
  expect(blurred?.getAttribute("src")).toBe("/api/v1/works/w1/artwork/poster?v=ab&width=240");
});

test("Choose artwork's Logo tab shows each logo's tone, and No logo shows the title as text", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1/artwork": () => ({
      status: 200,
      body: {
        kinds: [
          { kind: "poster", by_owner: false, options: [] },
          { kind: "backdrop", by_owner: false, options: [] },
          {
            kind: "logo",
            by_owner: false,
            options: [
              {
                id: "l1",
                source: "provider",
                language: "en",
                width: 612,
                height: 236,
                tone: "light",
                chosen: true,
                address: "/api/v1/works/w1/artwork/options/l1",
              },
              {
                id: "l2",
                source: "provider",
                language: "en",
                width: 612,
                height: 236,
                tone: "dark",
                chosen: false,
                address: "/api/v1/works/w1/artwork/options/l2",
              },
            ],
          },
        ],
      },
    }),
    "PATCH /api/v1/works/w1/artwork": () => ({ status: 204 }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Choose artwork/ }));
  const dialog = screen.getByRole("dialog", { name: "Choose artwork" });
  await user.click(await within(dialog).findByRole("tab", { name: "Logo" }));
  const logos = within(dialog).getByRole("tabpanel", { name: "Logo" });
  expect(within(logos).getByText("Light · 612 × 236 · Shown now")).toBeTruthy();
  expect(within(logos).getByText("Dark · over art, the title shows as text · 612 × 236")).toBeTruthy();
  // No logo is drawn as the title on night.
  expect(within(logos).getByText("Tenet")).toBeTruthy();
  await user.click(within(logos).getByRole("radio", { name: /No logo/ }));
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/works/w1/artwork")?.body).toEqual({ choose: { logo: "none" } }),
  );
  await vi.waitFor(() =>
    expect(document.getElementById("announce")?.textContent).toBe("Saved. The title shows as text for everyone."),
  );
});

test("Scan its folder asks for a scan, and says so", async () => {
  const sent = signedIn({ "POST /api/v1/works/w1/scan": () => ({ status: 202, body: {} }) });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Scan its folder/ }));
  expect(await screen.findByText(/Scanning its folder/)).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/works/w1/scan")).toBe(true);
});

const nolan = {
  id: "p3",
  name: "Christopher Nolan",
  born: "1970-07-30",
  birthplace: "London, England",
  biography: "Christopher Nolan is a British and American filmmaker.",
  photo: photo("p3"),
  works: [
    {
      work: {
        id: "w1",
        kind: "movie",
        title: "Tenet",
        year: 2020,
        available: true,
        watched: false,
        copies: 1,
        origin: "provider",
        ids: [],
      },
      roles: [{ role: "director" }, { role: "writer" }, { role: "producer" }],
    },
    {
      work: {
        id: "w3",
        kind: "movie",
        title: "Following",
        year: 1998,
        available: true,
        watched: false,
        copies: 1,
        origin: "provider",
        ids: [],
      },
      roles: [{ role: "director" }, { role: "cast", character: "Burglar" }],
    },
  ],
};

test("a person's page has who they are, and their works here with their part, narrowed by job", async () => {
  signedIn({ "GET /api/v1/people/p3": () => ({ status: 200, body: nolan }) });
  const user = userEvent.setup();
  start("/people/p3");

  expect(await screen.findByRole("heading", { level: 1, name: "Christopher Nolan" })).toBeTruthy();
  expect(screen.getByText("Directing · Acting · Writing · Producing")).toBeTruthy();
  expect(screen.getByText(/Born July 30, 1970/).textContent).toBe("Born July 30, 1970, London, England");
  expect(screen.getByText("Christopher Nolan is a British and American filmmaker.")).toBeTruthy();
  // A visit by address goes back to Search.
  expect(screen.getByRole("link", { name: "Search" }).getAttribute("href")).toBe("/search");

  const works = screen.getByRole("region", { name: /In your libraries/ });
  expect(within(works).getByText("2 titles")).toBeTruthy();
  expect(
    within(works).getByRole("link", { name: "Tenet 2020 · Director, Writer, Producer" }).getAttribute("href"),
  ).toBe("/works/w1");
  expect(within(works).getByRole("link", { name: "Following 1998 · as Burglar · Director" })).toBeTruthy();

  // Directing is in every title: it names the first choice; the rest narrow it.
  const choice = within(works).getByRole("navigation", { name: "Show their work in" });
  expect(
    within(choice)
      .getAllByRole("link")
      .map((a) => a.textContent),
  ).toEqual(["Directing2", "Acting1", "Writing1", "Producing1"]);
  expect(within(choice).getByRole("link", { name: "Directing2" }).getAttribute("aria-current")).toBe("page");
  await user.click(within(choice).getByRole("link", { name: "Acting1" }));
  expect(at.current).toBe("/people/p3/acting");
  expect(
    within(works)
      .getAllByRole("link", { name: / 19| 20/ })
      .map((a) => a.getAttribute("href")),
  ).toEqual(["/works/w3"]);
  expect(within(choice).getByRole("link", { name: "Acting1" }).getAttribute("aria-current")).toBe("page");
});

test("a guest star's episode names its show and whom they played, and opens the episode", async () => {
  const episode = {
    id: "e1",
    kind: "episode",
    title: "Fog Signal",
    year: 2021,
    copies: 1,
    available: true,
    episode: { show: "s1", show_title: "Harbor Lights", season: 1, number: 3, next: false },
  };
  const works = [
    { work: episode, roles: [{ role: "guest", character: "Ines Calloway" }] },
    { work: { ...episode, id: "e2", title: "Salvage", year: 2022 }, roles: [{ role: "guest" }] },
    // Without its show, where the server doesn't say it.
    { work: { ...episode, id: "e3", title: "Undertow", episode: undefined }, roles: [{ role: "guest" }] },
  ];
  signedIn({ "GET /api/v1/people/p8": () => ({ status: 200, body: { id: "p8", name: "Maren Oyelaran", works } }) });
  start("/people/p8");
  const guest = await screen.findByRole("link", { name: "Fog Signal Harbor Lights · S1 E3 2021 · as Ines Calloway" });
  expect(guest.getAttribute("href")).toBe("/works/e1");
  // One whose character isn't known is a guest.
  expect(screen.getByRole("link", { name: "Salvage Harbor Lights · S1 E3 2022 · Guest" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Undertow 2021 · Guest" })).toBeTruthy();
});

test("a person without a photo shows their initials, and one not here says so", async () => {
  signedIn({
    "GET /api/v1/people/p4": () => ({ status: 200, body: { id: "p4", name: "Emma Thomas", works: [nolan.works[0]] } }),
  });
  start("/people/p4");
  expect(await screen.findByRole("heading", { level: 1, name: "Emma Thomas" })).toBeTruthy();
  expect(screen.getByText("ET")).toBeTruthy();
  // One title: no choice to make.
  expect(screen.queryByRole("navigation", { name: "Show their work in" })).toBeNull();
  cleanup();

  start("/people/gone");
  expect(await screen.findByRole("heading", { level: 1, name: "Nobody by that name here" })).toBeTruthy();
});

test("search lists the people it finds after the titles, each opening their page", async () => {
  signedIn({
    "GET /api/v1/search": () => ({
      status: 200,
      body: {
        titles: [],
        people: [
          { id: "p3", name: "Christopher Nolan", works: 2, role: "director", photo: photo("p3") },
          { id: "p9", name: "Nolan North", works: 1, role: "cast" },
        ],
      },
    }),
    "GET /api/v1/people/p3": () => ({ status: 200, body: nolan }),
  });
  const user = userEvent.setup();
  start("/search?q=nolan");

  const people = await screen.findByRole("region", { name: "People" });
  expect(screen.getByText("2 matches")).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Titles" })).toBeNull();
  expect(within(people).getByRole("link", { name: "Nolan North, Acting, 1 title" })).toBeTruthy();
  await user.click(within(people).getByRole("link", { name: "Christopher Nolan, Directing, 2 titles" }));
  expect(at.current).toBe("/people/p3");
  expect((await screen.findByRole("link", { name: "Search results" })).getAttribute("href")).toBe("/search?q=nolan");
});

test("a copy whose two parts are one file counts the file once", async () => {
  const file = tenet.copies[0]!.files[0]!;
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...tenet, copies: [{ ...tenet.copies[0], files: [file, file] }] },
    }),
  });
  const errors = vi.spyOn(console, "error").mockImplementation(() => {});
  start("/works/w1");
  const files = await screen.findByRole("region", { name: "Copies and files Administrators" });
  expect(within(files).getByText(/^58\.2\sGB · 1 file$/)).toBeTruthy();
  expect(within(files).getByText("Part 2")).toBeTruthy();
  expect(errors.mock.calls.some((call) => String(call[0]).includes("same key"))).toBe(false);
});

test("a chosen picture the work no longer lists is shown as the choice, and can be given back", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1/artwork": () => ({
      status: 200,
      body: {
        kinds: [
          {
            kind: "poster",
            by_owner: true,
            options: [
              {
                id: "o1",
                source: "owner",
                language: "fr",
                width: 1000,
                height: 1500,
                chosen: true,
                address: "/api/v1/works/w1/artwork/options/o1",
              },
              {
                id: "a1",
                source: "provider",
                language: "en",
                width: 2000,
                height: 3000,
                chosen: false,
                address: "/api/v1/works/w1/artwork/options/a1",
              },
            ],
          },
        ],
      },
    }),
    "PATCH /api/v1/works/w1/artwork": () => ({ status: 204 }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Choose artwork/ }));
  const poster = await screen.findByRole("tabpanel", { name: "Poster" });
  expect((within(poster).getByRole("radio", { name: "Your choice, 1000 × 1500" }) as HTMLInputElement).checked).toBe(
    true,
  );
  await user.click(within(poster).getByRole("radio", { name: /Automatic choice/ }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/works/w1/artwork")?.body).toEqual({ choose: { poster: null } }),
  );
  await vi.waitFor(() =>
    expect(document.getElementById("announce")?.textContent).toBe("Saved. Bosh chooses the poster again."),
  );
});

const waitingTenet = {
  id: "w1",
  library: { id: "l1", name: "Movies" },
  title: "Tenet",
  year: 2026,
  path: "/media/Movies/Tenet (2020)/Tenet.mkv",
  parsed: { title: "Tenet" },
  files: 1,
  alike: 0,
  tried: "2026-11-24T09:31:00Z",
  candidates: [],
};

test("a work waiting for a match says so to administrators, named from its file, with the way to Needs a match", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, origin: "unidentified", ids: [] } }),
    "GET /api/v1/libraries/needs-match": () => ({ status: 200, body: { total: 1, items: [waitingTenet] } }),
  });
  start("/works/w1");
  expect(await screen.findByRole("heading", { level: 1, name: "Tenet" })).toBeTruthy();
  expect(await screen.findByText("Named from its file")).toBeTruthy();
  expect(screen.getByText("Not matched yet.")).toBeTruthy();
  expect(
    screen.getByText(
      /Bosh couldn't tell which movie this is, so it shows the name from its file\. It plays like any other\./,
    ),
  ).toBeTruthy();
  expect(screen.getByRole("link", { name: "See it in Needs a match" }).getAttribute("href")).toBe(
    "/settings/libraries/match",
  );
  expect(screen.queryByText("Waiting for its details.")).toBeNull();
});

test("a work not yet tried with the provider is on its way, even to an administrator; one that can't play doesn't say it plays", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...tenet, origin: "unidentified", ids: [], available: false },
    }),
    "GET /api/v1/libraries/needs-match": () => ({ status: 200, body: { total: 0, items: [] } }),
  });
  start("/works/w1");
  expect(await screen.findByText("Waiting for its details.")).toBeTruthy();
  expect(screen.getByText("Bosh is fetching this movie's poster and summary.")).toBeTruthy();
  expect(screen.queryByText("Not matched yet.")).toBeNull();
  expect(screen.queryByText("Named from its file")).toBeNull();
});

test("a placeholder's More offers administrators Choose the match while it waits, and Scan its folder", async () => {
  const user = userEvent.setup();
  const fixes = async (waits: boolean, work: object = { origin: "unidentified", ids: [] }, list: object = {}) => {
    signedIn({
      "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, ...work } }),
      "GET /api/v1/libraries/needs-match": () => ({
        status: 200,
        body: { total: Number(waits), items: waits ? [waitingTenet] : [], ...list },
      }),
    });
    const { client } = start("/works/w1");
    await user.click(await screen.findByRole("button", { name: "More" }));
    await settled(client);
    const names = itemNames(screen.getByRole("dialog", { name: /More/ }));
    cleanup();
    return names.filter((name) => /match|details|artwork|folder/.test(name));
  };
  expect(await fixes(true)).toEqual(["Choose the match", "Scan its folder"]);
  expect(await fixes(false)).toEqual(["Scan its folder"]);
  // More wait than are read: it may be one of them.
  expect(await fixes(false, undefined, { total: 201, next: "more" })).toEqual(["Choose the match", "Scan its folder"]);
  expect(await fixes(false, {})).toEqual(["Fix the match", "Edit details", "Choose artwork", "Scan its folder"]);
});

test("when Needs a match can't be had, an administrator is told the work's details are on the way", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, origin: "unidentified", ids: [] } }),
    "GET /api/v1/libraries/needs-match": () => ({ status: 500, body: { code: "internal", message: "Not today." } }),
  });
  start("/works/w1");
  expect(await screen.findByText("Waiting for its details.")).toBeTruthy();
  expect(screen.queryByText("Not matched yet.")).toBeNull();
});

test("to a watcher, a work waiting for a match is one whose details are on the way", async () => {
  signedIn(
    { "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, origin: "unidentified", ids: [] } }) },
    member,
  );
  start("/works/w1");
  expect(await screen.findByRole("heading", { level: 1, name: "Tenet" })).toBeTruthy();
  expect(screen.getByText("Waiting for its details.")).toBeTruthy();
  expect(screen.getByText("Bosh is fetching this movie's poster and summary. It plays already.")).toBeTruthy();
  expect(screen.queryByText("Not matched yet.")).toBeNull();
  expect(screen.queryByText("Named from its file")).toBeNull();
  expect(screen.queryByRole("link", { name: "See it in Needs a match" })).toBeNull();
});

/** Tenet with its only copy in a folder that's offline. */
const [tenetCopy] = tenet.copies;
const offlineTenet = {
  ...tenet,
  available: false,
  copies: [
    {
      ...tenetCopy,
      available: false,
      files: tenetCopy!.files.map((f) => ({ ...f, path: "/media/Movies 4K/Tenet (2020)/Tenet.mkv", available: false })),
    },
  ],
};
const location = (id: string, root: string, more: Record<string, unknown> = {}) => ({
  id,
  root,
  connection: "c",
  reachable: true,
  files: 1,
  watched: true,
  walk_every_hours: 24,
  missing: 0,
  holding: false,
  last_scanned: null,
  offline_since: null,
  ...more,
});
const libraryWith = (locations: unknown[]) => ({
  status: 200,
  body: { ...movies, language: "en", country: "US", language_follows: true, country_follows: true, locations },
});

test("an unavailable work tells an administrator which folder can't be reached, and since when", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: offlineTenet }),
    "GET /api/v1/libraries/l1": () =>
      libraryWith([
        location("o1", "/media/Movies"),
        location("o2", "/media/Movies 4K", { reachable: false, offline_since: "2025-11-20T08:00:00Z" }),
      ]),
  });
  start("/works/w1");
  expect(await screen.findByText("Can't play right now.")).toBeTruthy();
  const why = screen.getByText(/Nothing has been removed/);
  await waitFor(() => expect(why.textContent).toMatch(/^Its files are in \/media/));
  expect(why.textContent).toBe(
    "Its files are in /media/Movies 4K, which the server hasn't been able to reach since Nov 20, 2025. Nothing has been removed: it plays again when the folder is back.",
  );
  expect(screen.getByRole("link", { name: "See the location in Settings" }).getAttribute("href")).toBe(
    "/settings/libraries",
  );
  // The note comes after every button of the row, not between Play and the next.
  const buttons = [...document.querySelectorAll(".sheet-actions button:not(.below-actions *)")];
  expect(buttons.length).toBeGreaterThan(1);
  for (const button of buttons)
    expect(button.compareDocumentPosition(why) & Node.DOCUMENT_POSITION_FOLLOWING, button.textContent!).toBeTruthy();
});

test("a folder gone offline since the folders were last asked for is named, not a minute late", async () => {
  let gone = false;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: gone ? offlineTenet : tenet }),
    "GET /api/v1/libraries/l1": () =>
      libraryWith([
        location("o2", "/media/Movies 4K", gone ? { reachable: false, offline_since: "2025-11-20T08:00:00Z" } : {}),
      ]),
  });
  const { client } = start("/works/w1");
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/libraries/l1")).toBe(true));
  gone = true;
  await act(() => client.invalidateQueries({ queryKey: ["work", "w1"] }));
  const why = await screen.findByText(/Nothing has been removed/);
  await waitFor(() =>
    expect(why.textContent).toMatch(
      /^Its files are in \/media\/Movies 4K, which the server hasn't been able to reach since Nov 20, 2025\./,
    ),
  );
});

test("copies in several offline folders name each, and since when", async () => {
  const second = {
    ...tenetCopy!,
    id: "c2",
    available: false,
    files: tenetCopy!.files.map((f) => ({ ...f, path: "/media/Old/Tenet.mkv", available: false })),
  };
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...offlineTenet, copies: [...offlineTenet.copies, second] },
    }),
    "GET /api/v1/libraries/l1": () =>
      libraryWith([
        location("o2", "/media/Movies 4K", { reachable: false, offline_since: "2025-11-20T08:00:00Z" }),
        location("o3", "/media/Old", { reachable: false }),
      ]),
  });
  start("/works/w1");
  const why = await screen.findByText(/Nothing has been removed/);
  await waitFor(() => expect(why.textContent).toMatch(/^Its files are in folders/));
  expect(why.textContent).toBe(
    "Its files are in folders the server can't reach: /media/Movies 4K since Nov 20, 2025 and /media/Old. Nothing has been removed: it plays again when the folders are back.",
  );
  expect(screen.getByRole("link", { name: "See the locations in Settings" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("Still can't play: the folders are still out of reach.")).toBeTruthy();
});

test("a watcher isn't told which folder, nor offered Settings, but who can bring it back", async () => {
  signedIn(
    {
      "GET /api/v1/works/w1": () => ({
        status: 200,
        body: { ...offlineTenet, copies: [{ ...offlineTenet.copies[0], files: [] }] },
      }),
    },
    member,
  );
  start("/works/w1");
  const said = await screen.findByText(
    "Its files are in a folder the server can't reach right now. The person who runs this server can bring it back. Nothing has been removed: it plays again when the folder is back.",
  );
  expect(screen.queryByRole("link", { name: /See the location/ })).toBeNull();
  // Trouble, not a problem: neutral, with the offline icon.
  const notice = said.closest(".bg-well");
  expect(notice).toBeTruthy();
  expect(notice?.querySelector("path")?.getAttribute("d")).toContain("M3 3l18 18");
});

test("a watcher is told who runs the server by name, where the server says", async () => {
  signedIn(
    {
      "GET /api/v1/works/w1": () => ({
        status: 200,
        body: { ...offlineTenet, copies: [{ ...offlineTenet.copies[0], files: [] }] },
      }),
    },
    { ...member, server: { owner: "Simon" } },
  );
  start("/works/w1");
  expect(
    await screen.findByText(
      "Its files are in a folder the server can't reach right now. Simon, who runs this server, can bring it back. Nothing has been removed: it plays again when the folder is back.",
    ),
  ).toBeTruthy();
});

/** Tenet with its only copy's file missing from a folder that's there, holding what's missing. */
const missingTenet = {
  ...tenet,
  available: false,
  copies: [
    {
      ...tenetCopy,
      available: false,
      unavailable: "missing",
      files: tenetCopy!.files.map((f) => ({
        ...f,
        path: "/media/Movies/Tenet (2020)/Tenet.mkv",
        available: false,
        unavailable: "missing",
      })),
    },
  ],
};

test("a work whose files are missing says so, not that a folder is out of reach, and an administrator can forget them", async () => {
  let forgotten = false;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: forgotten ? { ...tenet, available: false, copies: [] } : missingTenet,
    }),
    "GET /api/v1/libraries/l1": () => libraryWith([location("o1", "/media/Movies", { missing: 1, holding: true })]),
    "GET /api/v1/works/w1/unplayable": () => ({ status: 200, body: { missing: 1, offline: 0, playable: 0 } }),
    "POST /api/v1/works/w1/forget": () => {
      forgotten = true;
      return { status: 200, body: { files: 1 } };
    },
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  // A show's season read a moment ago, whose episodes' files may go too.
  client.setQueryData(["season", "s1", 1], {});
  const why = await screen.findByText(/Nothing has been removed/);
  await waitFor(() => expect(why.textContent).toMatch(/^Its files are missing from \/media\/Movies\./));
  expect(why.textContent).toBe(
    "Its files are missing from /media/Movies. Nothing has been removed: it plays again if they're put back.",
  );
  expect(why.textContent).not.toMatch(/folder is back|can't reach/);
  // The playback line says the copy is missing, not offline.
  expect(screen.getByText("(missing)")).toBeTruthy();
  expect(screen.queryByText("(offline)")).toBeNull();

  await user.click(screen.getByRole("button", { name: "Forget files…" }));
  const dialog = await screen.findByRole("dialog", { name: "Forget the missing file?" });
  expect(within(dialog).getByText("Nothing on disk is touched: Bosh only reads.")).toBeTruthy();
  expect(
    within(dialog).getByText("Tenet leaves its library. If its files come back, they're scanned as new."),
  ).toBeTruthy();
  expect(within(dialog).queryByText(/gone for good/)).toBeNull();
  expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
  await user.click(within(dialog).getByRole("button", { name: "Forget 1 file" }));
  await waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/works/w1/forget")).toHaveLength(1));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(client.getQueryState(["season", "s1", 1])?.isInvalidated).toBe(true);
});

test.each([
  ["brings it into sight", false],
  ["leaves the page where they scrolled it", true],
])("Forget confirmed leaves focus on the control nearest the button, once it goes, and %s", async (_, scrolls) => {
  let forgotten = false;
  let answer = () => {};
  const again = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: missingTenet }),
    "GET /api/v1/libraries/l1": () => libraryWith([location("o1", "/media/Movies", { missing: 1, holding: true })]),
    "GET /api/v1/works/w1/unplayable": async () => {
      if (!forgotten) return { status: 200, body: { missing: 1, offline: 0, playable: 0 } };
      await again;
      return { status: 200, body: { missing: 0, offline: 0, playable: 0 } };
    },
    "POST /api/v1/works/w1/forget": () => {
      forgotten = true;
      return { status: 200, body: { files: 1 } };
    },
  });
  const user = userEvent.setup();
  start("/works/w1");
  const ask = await screen.findByRole("button", { name: "Forget files…" });
  await user.click(ask);
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Forget 1 file" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  // Still there until the page is read again: it has focus back.
  await waitFor(() => expect(document.activeElement).toBe(ask));
  await nextFrame();
  if (scrolls) fireEvent.wheel(document.body);
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  answer();
  await waitFor(() => expect(ask.isConnected).toBe(false));
  await waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole("link", { name: "See the location in Settings" })),
  );
  expect(focus).toHaveBeenLastCalledWith({ preventScroll: scrolls });
});

test("a watcher is told a work's files are missing, with no Forget", async () => {
  const sent = signedIn(
    {
      "GET /api/v1/works/w1": () => ({
        status: 200,
        body: { ...missingTenet, copies: [{ ...missingTenet.copies[0], files: [] }] },
      }),
    },
    member,
  );
  start("/works/w1");
  expect(
    await screen.findByText(
      "Its files are missing. The person who runs this server can bring it back. Nothing has been removed: it plays again if they're put back.",
    ),
  ).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Forget files…" })).toBeNull();
  expect(sent.some((s) => s.route.endsWith("/unplayable"))).toBe(false);
});

test("a work with some files missing and others offline says the folder's, and its Forget warns of the offline ones", async () => {
  const offline = {
    ...tenetCopy!,
    id: "c2",
    available: false,
    unavailable: "offline",
    files: tenetCopy!.files.map((f) => ({
      ...f,
      path: "/media/Old/Tenet.mkv",
      available: false,
      unavailable: "offline",
    })),
  };
  signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...missingTenet, copies: [...missingTenet.copies, offline] },
    }),
    "GET /api/v1/libraries/l1": () =>
      libraryWith([
        location("o1", "/media/Movies", { missing: 1, holding: true }),
        location("o3", "/media/Old", { reachable: false }),
      ]),
    "GET /api/v1/works/w1/unplayable": () => ({ status: 200, body: { missing: 1, offline: 1, playable: 0 } }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  const why = await screen.findByText(/Nothing has been removed/);
  await waitFor(() => expect(why.textContent).toMatch(/^Its files are in \/media\/Old/));
  expect(why.textContent).toBe(
    "Its files are in /media/Old, which the server can't reach right now. Its other files are missing. Nothing has been removed: it plays again when the folder is back.",
  );
  expect(screen.getByText("(no copy plays)")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Forget files…" }));
  const dialog = await screen.findByRole("dialog", { name: "Forget 2 files that can't play?" });
  expect(
    within(dialog).getByText("Tenet leaves its library. If its files come back, they're scanned as new."),
  ).toBeTruthy();
  expect(
    within(dialog).getByText("1 file is in a folder the server can't reach: forget it only if it's gone for good."),
  ).toBeTruthy();
});

test("More offers an administrator Forget for a work that plays with a copy missing", async () => {
  const second = { ...missingTenet.copies[0]!, id: "c2", width: 1920, height: 800 };
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, copies: [...tenet.copies, second] } }),
    "GET /api/v1/works/w1/unplayable": () => ({ status: 200, body: { missing: 1, offline: 0, playable: 1 } }),
    "POST /api/v1/works/w1/forget": () => ({ status: 200, body: { files: 1 } }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  // Tenet plays: no notice, and its line names the copy missing.
  await screen.findByRole("heading", { level: 1, name: "Tenet" });
  expect(screen.queryByText("Can't play right now.")).toBeNull();
  expect(await screen.findByText("(1080p missing)")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("button", { name: /Forget files…/ }));
  const dialog = await screen.findByRole("dialog", { name: "Forget the missing file?" });
  expect(within(dialog).getByText("The files that play stay, and Tenet with them.")).toBeTruthy();
  await user.click(within(dialog).getByRole("button", { name: "Forget 1 file" }));
  expect(await screen.findByText("Forgot 1 file.")).toBeTruthy();
  expect(sent.filter((s) => s.route === "POST /api/v1/works/w1/forget")).toHaveLength(1);
  // Its item went with the menu: focus is on More.
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "More" })));
});

test("a member's More has no Forget, and nothing is asked of what can't play", async () => {
  const sent = signedIn({}, member);
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  expect(screen.queryByRole("button", { name: /Forget files/ })).toBeNull();
  expect(sent.some((s) => s.route.endsWith("/unplayable"))).toBe(false);
});

test("a screen reader reads a film's title and story before its details", async () => {
  signedIn();
  start("/works/w1");
  const title = await screen.findByRole("heading", { level: 1, name: "Tenet" });
  const released = screen.getByText("Released", { selector: "dt" });
  // In the page's order, as it's read: the title first.
  expect(title.compareDocumentPosition(released) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const story = screen.getByText(/Armed with only one word/);
  expect(story.compareDocumentPosition(released) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

test("Forget on a work whose files are in a folder that's offline names them unreachable", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: offlineTenet }),
    "GET /api/v1/libraries/l1": () =>
      libraryWith([location("o2", "/media/Movies 4K", { reachable: false, offline_since: "2025-11-20T08:00:00Z" })]),
    "GET /api/v1/works/w1/unplayable": () => ({ status: 200, body: { missing: 0, offline: 3, playable: 0 } }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Forget files…" }));
  const dialog = await screen.findByRole("dialog", { name: "Forget 3 unreachable files?" });
  expect(
    within(dialog).getByText("Tenet leaves its library. If its files come back, they're scanned as new."),
  ).toBeTruthy();
  expect(within(dialog).getByRole("button", { name: "Forget 3 files" })).toBeTruthy();
});

test("Forget's dialog says nothing is left when the files are back while it's open", async () => {
  let back = false;
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: missingTenet }),
    "GET /api/v1/libraries/l1": () => libraryWith([location("o1", "/media/Movies", { missing: 1, holding: true })]),
    "GET /api/v1/works/w1/unplayable": () => ({
      status: 200,
      body: back ? { missing: 0, offline: 0, playable: 1 } : { missing: 1, offline: 0, playable: 0 },
    }),
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Forget files…" }));
  await screen.findByRole("dialog", { name: "Forget the missing file?" });
  back = true;
  await client.refetchQueries({ queryKey: ["work", "w1", "unplayable"] });
  const dialog = await screen.findByRole("dialog", { name: "Nothing is left to forget." });
  expect(within(dialog).getByText("Tenet has no files left that can't play.")).toBeTruthy();
  expect(within(dialog).queryByRole("button", { name: /^Forget/ })).toBeNull();
});

test("Forget's dialog stays until its answer when the event comes first, and the page is read again then", async () => {
  const stream = events();
  let gone = false;
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  const sent = signedIn({
    // Forgotten, there's nothing on its page the dialog could hang from.
    "GET /api/v1/works/w1": () => ({ status: 200, body: gone ? { ...missingTenet, copies: [] } : missingTenet }),
    "GET /api/v1/libraries/l1": () => libraryWith([location("o1", "/media/Movies", { missing: 1, holding: true })]),
    "GET /api/v1/works/w1/unplayable": () => ({
      status: 200,
      body: { missing: gone ? 0 : 1, offline: 0, playable: 0 },
    }),
    "POST /api/v1/works/w1/forget": async () => {
      gone = true;
      await waits;
      return { status: 200, body: { files: 1 } };
    },
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Forget files…" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Forget 1 file" }));
  await waitFor(() => expect(gone).toBe(true));
  sent.length = 0;
  stream.send("library_changed", { library: "l1", files: true });
  stream.send("works_changed", { libraries: ["l1"] });
  expect(client.isFetching()).toBe(0);
  expect(screen.getByRole("dialog", { name: "Forget the missing file?" })).toBeTruthy();
  answer();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await settled(client);
  expect(sent.some((s) => s.route === "GET /api/v1/works/w1")).toBe(true);
});

test("a film's open page shows its copies as they are once its library's works changed", async () => {
  const stream = events();
  let gone = false;
  signedIn(
    {
      "GET /api/v1/works/w1": () => ({ status: 200, body: gone ? { ...tenet, available: false, copies: [] } : tenet }),
    },
    member,
  );
  start("/works/w1");
  await screen.findByRole("button", { name: /^Play/ });
  expect(screen.queryByText("Can't play right now.")).toBeNull();
  gone = true;
  stream.send("works_changed", { libraries: ["l1"] });
  expect(await screen.findByText("Can't play right now.")).toBeTruthy();
});

test("a match being saved keeps the title's page until its answer, though it's merged away by then", async () => {
  const stream = events();
  let merged = false;
  let answer = () => {};
  const waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/metadata/candidates": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/works/w1": () =>
      merged
        ? { status: 404, body: { code: "not_found", message: "There's nothing here." } }
        : { status: 200, body: tenet },
    "GET /api/v1/works/w2": () => ({ status: 200, body: { ...tenet, id: "w2" } }),
    "POST /api/v1/works/w1/match": async () => {
      merged = true;
      await waits;
      return { status: 200, body: { work: "w2", merged: true } };
    },
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Fix the match/ }));
  const dialog = screen.getByRole("dialog", { name: "Fix the match" });
  await within(dialog).findByText(/No candidates/);
  await user.type(within(dialog).getByRole("textbox", { name: "Id" }), "577922");
  await user.click(within(dialog).getByRole("button", { name: "Look up" }));
  await waitFor(() => expect(merged).toBe(true));
  // The server says so before it answers, and a scan ends meanwhile.
  stream.send("works_changed", { libraries: ["l1"], library: "l1" });
  stream.send("scan_finished", { library: "l2", location: "o2", scan: 2 });
  stream.send("works_changed", { libraries: ["l2"], library: "l2" });
  expect(client.isFetching()).toBe(0);
  expect(screen.queryByText("Nothing here")).toBeNull();
  answer();
  expect(await screen.findByText(/this copy joined it/)).toBeTruthy();
  expect(at.current).toBe("/works/w2");
  expect(screen.queryByText("Nothing here")).toBeNull();
});

test("labels stay in the dialog until Save and use the server's spelling", async () => {
  const put = vi.fn(() => ({ status: 200, body: { items: ["Family", "Winter"] } }));
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels: ["Scary"] } }),
    "GET /api/v1/labels": () => ({ status: 200, body: { items: ["Family", "Scary"] } }),
    "PUT /api/v1/works/w1/labels": put,
  });
  const user = userEvent.setup();
  start("/works/w1");
  const edit = await screen.findByRole("button", { name: "Edit labels" });
  await user.click(edit);
  const box = await screen.findByRole("checkbox", { name: "Family" });
  expect(screen.getByRole("button", { name: "Save" }).getAttribute("aria-disabled")).toBe("true");
  await user.click(box);
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(put).not.toHaveBeenCalled();
  await user.click(edit);
  const dialog = within(screen.getByRole("dialog", { name: "Labels for Tenet" }));
  expect(((await dialog.findByRole("checkbox", { name: "Family" })) as HTMLInputElement).checked).toBe(false);
  await user.click(dialog.getByRole("checkbox", { name: "Scary" }));
  await user.click(dialog.getByRole("checkbox", { name: "Family" }));
  await user.type(dialog.getByRole("textbox", { name: "New label" }), " Winter ");
  await user.click(dialog.getByRole("button", { name: "Save" }));
  expect((await screen.findByText("Winter")).parentElement!.textContent).toBe("Family · Winter");
  expect(put).toHaveBeenCalledWith({ labels: ["Family", "Winter"] }, expect.anything());
  expect(document.activeElement).toBe(edit);
});

test("saving labels keeps another administrator's change, made since the page was opened", async () => {
  const put = vi.fn((body: unknown) => ({ status: 200, body: { items: (body as { labels: string[] }).labels } }));
  let labels = ["Scary"];
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels } }),
    "GET /api/v1/labels": () => ({ status: 200, body: { items: ["Family", "Scary", "Winter"] } }),
    "PUT /api/v1/works/w1/labels": put,
  });
  const user = userEvent.setup();
  start("/works/w1");
  const edit = await screen.findByRole("button", { name: "Edit labels" });
  labels = ["Scary", "Winter"];
  await user.click(edit);
  // Saved at once, whether or not the dialog has caught up.
  await user.click(await screen.findByRole("checkbox", { name: "Family" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(put).toHaveBeenCalled());
  expect((put.mock.calls[0]![0] as { labels: string[] }).labels.sort()).toEqual(["Family", "Scary", "Winter"]);
});

test("a label typed before the server's list comes takes its spelling, and a refusal gives focus back", async () => {
  let refuse = true;
  const listed: (() => void)[] = [];
  const put = vi.fn((body: unknown) =>
    refuse
      ? { status: 500, body: { code: "internal", message: "Something went wrong." } }
      : { status: 200, body: { items: (body as { labels: string[] }).labels } },
  );
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels: [] } }),
    "GET /api/v1/labels": async () => {
      await new Promise<void>((done) => listed.push(done));
      return { status: 200, body: { items: ["Family"] } };
    },
    "PUT /api/v1/works/w1/labels": put,
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Add labels" }));
  const input = screen.getByRole("textbox", { name: "New label" });
  await user.type(input, "family{Enter}");
  expect(put).not.toHaveBeenCalled();
  for (const answer of listed) answer();
  expect(await screen.findByText("Something went wrong.")).toBeTruthy();
  expect(put).toHaveBeenCalledWith({ labels: ["Family"] }, expect.anything());
  await waitFor(() => expect(document.activeElement).toBe(input));
  refuse = false;
  await user.keyboard("{Enter}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

test("a label holds 255 characters, and shows whole on the page and in the dialog", async () => {
  const most = "é".repeat(255);
  const put = vi.fn(() => ({ status: 200, body: { items: [most] } }));
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels: [most] } }),
    "GET /api/v1/labels": () => ({ status: 200, body: { items: [most] } }),
    "PUT /api/v1/works/w1/labels": put,
  });
  const user = userEvent.setup();
  start("/works/w1");
  expect((await screen.findByText(most)).textContent).toBe(most);
  await user.click(screen.getByRole("button", { name: "Edit labels" }));
  const dialog = within(screen.getByRole("dialog", { name: "Labels for Tenet" }));
  expect(await dialog.findByRole("checkbox", { name: most })).toBeTruthy();
  const field = dialog.getByRole("textbox", { name: "New label" });
  fireEvent.change(field, { target: { value: "x".repeat(256) } });
  expect(dialog.getByText("Use 255 characters or fewer.")).toBeTruthy();
  await user.click(dialog.getByRole("button", { name: "Save" }));
  expect(put).not.toHaveBeenCalled();
  fireEvent.change(field, { target: { value: "x".repeat(255) } });
  await user.click(dialog.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(put).toHaveBeenCalledWith({ labels: [most, "x".repeat(255)] }, expect.anything()));
});

test.each([true, false])("only main member profiles see labels, read only (main %s)", async (main) => {
  signedIn(
    { "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels: ["Scary"] } }) },
    { ...member, profile: { ...member.profile, main } },
  );
  start("/works/w1");
  const details = within(await screen.findByRole("region", { name: "Details" }));
  expect(!!details.queryByText("Scary")).toBe(main);
  expect(details.queryByRole("button", { name: "Edit labels" })).toBeNull();
});

test("a merged title over the limit can lose labels but cannot gain one", async () => {
  const labels = Array.from({ length: 52 }, (_, i) => String(i));
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels } }),
    "GET /api/v1/labels": () => ({ status: 200, body: { items: [] } }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Edit labels" }));
  const input = screen.getByRole("textbox", { name: "New label" });
  await user.type(input, "Winter");
  expect(screen.getByText(/Keep at most 50/)).toBeTruthy();
  await user.clear(input);
  await user.click(screen.getByRole("checkbox", { name: "0" }));
  expect(screen.getByRole("button", { name: "Save" }).getAttribute("aria-disabled")).toBe("false");
});

test("Choose the match marks a local candidate only when both provider and ID match", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, ids: [{ provider: "local", value: "5" }] } }),
    "GET /api/v1/metadata/candidates": () => ({
      status: 200,
      body: {
        items: ["local", "tmdb"].map((provider) => ({
          provider,
          id: "5",
          title: "Tenet",
          kind: "movie",
          score: 100,
          same_title: true,
        })),
      },
    }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "More" }));
  await user.click(screen.getByRole("button", { name: /Choose the match/ }));
  const list = await screen.findByRole("list", { name: "Candidates, best first" });
  const [local, other] = within(list)
    .getAllByRole("listitem")
    .filter((li) => li.classList.contains("cand"));
  expect(within(local!).getByText("Current match")).toBeTruthy();
  expect(within(local!).queryByRole("button")).toBeNull();
  expect(within(other!).queryByText("Current match")).toBeNull();
});

test("labels saved as another tab switches profile, read but not sent yet, say they weren't", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels: ["Scary"] } }),
    "GET /api/v1/labels": () => ({ status: 200, body: { items: ["Family", "Scary"] } }),
    "PUT /api/v1/works/w1/labels": () => ({ status: 200, body: { items: ["Family", "Scary"] } }),
  });
  const { done, switchAfter } = twoTabs();
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Edit labels" }));
  await user.click(await screen.findByRole("checkbox", { name: "Family" }));
  switchAfter("GET /api/v1/works/w1", client);
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done.filter((change) => change.endsWith("/labels"))).toEqual([]);
});

test("with no connection, saving labels says so in the dialog, and isn't sent later", async () => {
  const put = vi.fn(() => ({ status: 200, body: { items: ["Family"] } }));
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, labels: [] } }),
    "GET /api/v1/labels": () => ({ status: 200, body: { items: ["Family"] } }),
    "PUT /api/v1/works/w1/labels": put,
  });
  const { client } = start("/works/w1");
  await userEvent.click(await screen.findByRole("button", { name: "Add labels" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Labels for Tenet" }));
  await userEvent.click(await dialog.findByRole("checkbox", { name: "Family" }));
  const { back } = noConnection(client);
  await userEvent.click(dialog.getByRole("button", { name: "Save" }));
  expect(await dialog.findByText(UNREACHABLE)).toBeTruthy();
  await back();
  expect(put).not.toHaveBeenCalled();
});

test("a face's name and who they play, written right to left, each have their own direction", async () => {
  const credits = [
    { person: "p1", name: HEBREW, role: "cast", character: ARABIC },
    { person: "p2", name: "Robert Pattinson", role: "cast", character: HEBREW },
    { person: "p3", name: ARABIC, role: "director" },
  ];
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, credits } }) });
  start("/works/w1");
  const faces = await screen.findByRole("region", { name: "Cast & crew" });
  expect(within(faces).getByRole("link", { name: `${HEBREW} ${ARABIC}` })).toBeTruthy();
  expect(leftToRight(faces)).toEqual([]);
  expect(leftToRight(within(screen.getByRole("region", { name: "Details" })).getByText(/Starring/))).toEqual([]);
});
