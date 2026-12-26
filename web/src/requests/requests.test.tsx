import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import {
  ARABIC,
  at,
  HEBREW,
  leftToRight,
  me,
  noConnection,
  serve,
  settled,
  start,
  UNREACHABLE,
  type Route,
  noFacts,
} from "../testing";
import { forgetAnnounced } from "../ui/backOut";
import type { Me } from "../api";
import { askedFor, goingOfWants, stateWords, whatAsked, type RequestView } from "./data";
import { missingSeasons } from "./WorkRequest";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.settings(), pages.player()]);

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
const member = { ...me, profile: { id: "m", name: "Alex", role: "member" } };

const heat = {
  id: "w1",
  kind: "movie",
  title: "Heat",
  year: 1995,
  genres: [],
  origin: "provider",
  available: false,
  watched: false,
  library: movies,
  ids: [],
  credits: [],
  copies: [],
  in_my_list: false,
  listable: true,
  rating: null,
  ...noFacts,
};

const options = {
  may: true,
  not_here: "on",
  libraries: [{ library: "l1", name: "Movies", kind: "movies" }],
  requests: false,
};

/** A request of Heat, as the server lists it. */
const asked = (state: string, more: Record<string, unknown> = {}) => ({
  id: "r1",
  work: "w1",
  kind: "movie",
  title: "Heat",
  year: 1995,
  library: "l1",
  episodes: "all",
  seasons: [],
  profile: "p",
  by: ["p"],
  names: ["Sam"],
  made: Date.now() - 60_000,
  state,
  wanted: 1,
  here: 0,
  gone: [],
  ...more,
});

function signedIn(routes: Record<string, Route> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/requests/options": () => ({ status: 200, body: options }),
    ...routes,
  });
}

test("a request's state reads in the design's words", () => {
  const now = Date.parse("2026-12-17T12:00:00Z");
  const base = { episodes: "all", library: "l1" };
  expect(stateWords({ ...base, state: "requested" }, { admin: false, now }).sub).toBe("Waiting for a copy");
  expect(stateWords({ ...base, state: "requested" }, { admin: false, now, date: "2027-03-01" }).sub).toBe(
    "Out March 1, 2027",
  );
  // A whole show, its coming episodes, and seasons asked for beside them or alone: until what's out of them is here.
  for (const episodes of ["all", "coming", "seasons"]) {
    const asked = { ...base, kind: "show", episodes, state: "requested" };
    expect(stateWords({ ...asked, seasons_waiting: false }, { admin: false, now }).sub).toBe("As each one airs");
    expect(stateWords({ ...asked, seasons_waiting: true }, { admin: false, now }).sub).toBe("Waiting for a copy");
  }
  const none = { ...base, episodes: "seasons", state: "requested", seasons_waiting: false, wanted: 0 };
  expect(stateWords(none, { admin: false, now }).sub).toBe("Waiting for a copy");
  const going = stateWords(
    { ...base, state: "downloading", progress: 0.42, done_at: now + 25 * 60_000 },
    { admin: false, now },
  );
  expect([going.head, going.sub, going.tone]).toEqual(["On its way · 42\u00a0%", "About 25 min left", "go"]);
  expect(stateWords({ ...base, state: "importing" }, { admin: false, library: "Movies", now }).head).toBe(
    "Adding to Movies",
  );
  // A file Bosh hasn't found: an administrator is told where to look.
  const lost = { ...base, state: "importing", note: "not_found" };
  expect(stateWords(lost, { admin: true, now }).sub).toMatch(/root folder/);
  expect(stateWords(lost, { admin: false, now }).sub).toBe("Taking longer than it should.");
  const failed = { ...base, state: "failed", failure: "import_blocked" };
  expect(stateWords(failed, { admin: true, now }).sub).toMatch(/queue says why/);
  expect(stateWords(failed, { admin: false, now }).sub).toBe("The copy found couldn’t be added.");
  expect(whatAsked({ kind: "show", episodes: "seasons", seasons: [2, 3] })).toBe("Seasons 2 and 3");
  expect(whatAsked({ kind: "show", episodes: "seasons", seasons: [0] })).toBe("Specials");
  expect(whatAsked({ kind: "show", episodes: "seasons", seasons: [0, 3] })).toBe("Season 3, with specials");
  expect(whatAsked({ kind: "show", episodes: "all", seasons: [0] })).toBe("Every season, with specials");
  expect(whatAsked({ kind: "show", episodes: "coming", seasons: [] })).toBe("Coming episodes");
  expect(whatAsked({ kind: "show", episodes: "coming", seasons: [2] })).toBe("Coming episodes and season 2");
  expect(whatAsked({ kind: "show", episodes: "coming", seasons: [0, 1, 2] })).toBe(
    "Coming episodes and seasons 1 and 2, with specials",
  );
  expect(whatAsked({ kind: "movie", episodes: "all", seasons: [] })).toBeNull();
});

test("a work's wants read as a request only where someone asked", () => {
  const want = { reason: "request", state: "searching", progress: null, done_at: null, failure: null, note: null };
  const wants = (w: Partial<typeof want>[]) => w.map((x) => ({ ...want, ...x })) as Parameters<typeof goingOfWants>[0];
  expect(goingOfWants(wants([{}]))?.state).toBe("searching");
  // Radarr's own monitoring, or a recording, isn't a request: Request stays.
  expect(goingOfWants(wants([{ reason: "fulfiller" }, { reason: "recording" }]))).toBeNull();
  // Importing with no library named says "Almost ready" once.
  expect(stateWords({ episodes: "all", library: "l1", state: "importing" }, { admin: false }).sub).toBe("");
});

test("a season with nothing here is whole, though episodes are still to air", () => {
  const season = (number: number, copied: number, missing: number) => ({ number, copied, missing, episodes: 8 });
  const show = { seasons: [season(1, 8, 0), season(2, 2, 3), season(3, 0, 3)] } as Parameters<typeof missingSeasons>[0];
  expect(missingSeasons(show)).toEqual([
    { number: 2, missing: 3, all: false },
    { number: 3, missing: 3, all: true },
  ]);
});

test("a film that isn't here is requested from its page, and the request removed", async () => {
  let requests: unknown[] = [];
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "GET /api/v1/wanted": () => ({ status: 200, body: { wants: [], more: false } }),
    "POST /api/v1/requests": () => {
      requests = [asked("requested")];
      return { status: 201, body: requests[0] };
    },
    "DELETE /api/v1/requests/r1": () => {
      requests = [];
      return { status: 204 };
    },
  });
  start("/works/w1");
  await userEvent.click(await screen.findByRole("button", { name: "Request" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({ work: "w1", library: "l1" }),
  );
  // Its state in Request's place, and Remove request beside My List.
  expect(await screen.findByText("Requested")).toBeTruthy();
  expect(screen.getByText(/Waiting for a copy/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Request" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Remove request" }));
  expect(await screen.findByRole("button", { name: "Request" })).toBeTruthy();
  expect(sent.some((s) => s.route === "DELETE /api/v1/requests/r1")).toBe(true);
});

test("a film that has gone since it was ready is requested again, on the request there is", async () => {
  let requests = [asked("gone", { gone: [{ season: null, waiting: false }] })];
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "GET /api/v1/wanted": () => ({ status: 200, body: { wants: [], more: false } }),
    "POST /api/v1/requests": () => {
      requests = [asked("requested")];
      return { status: 201, body: requests[0] };
    },
  });
  start("/works/w1");
  await userEvent.click(await screen.findByRole("button", { name: "Request" }));
  expect(await screen.findByText("Requested")).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({ work: "w1", library: "l1" });
});

test("a film that has gone goes back to the library it was requested for", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "GET /api/v1/requests/options": () => ({
      status: 200,
      body: { ...options, libraries: [...options.libraries, { library: "l2", name: "4K Movies", kind: "movies" }] },
    }),
    "GET /api/v1/requests": () => ({
      status: 200,
      body: { requests: [asked("available", { library: "l2", gone: [{ season: null, waiting: false }] })] },
    }),
    "GET /api/v1/wanted": () => ({ status: 200, body: { wants: [], more: false } }),
    "POST /api/v1/requests": () => ({ status: 201, body: asked("requested", { library: "l2" }) }),
  });
  start("/works/w1");
  await waitFor(() => expect(screen.getByRole("button", { name: "Request" }).getAttribute("aria-haspopup")).toBeNull());
  await userEvent.click(screen.getByRole("button", { name: "Request" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({ work: "w1", library: "l2" }),
  );
});

test("a film whose file is only missing for now isn't offered to its asker again", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked("available")] } }),
    "GET /api/v1/wanted": () => ({ status: 200, body: { wants: [], more: false } }),
  });
  const { client } = start("/works/w1");
  await screen.findByRole("button", { name: "My List" });
  await waitFor(() => expect(client.getQueryData(["requests", "list", true])).toBeTruthy());
  await waitFor(() => expect(screen.queryByRole("button", { name: "Request" })).toBeNull());
});

test("what's asked for is offered again by what has gone of it", () => {
  const own = (state: string, more = {}) =>
    asked(state, { kind: "show", episodes: "seasons", ...more }) as unknown as RequestView;
  const gone = (waiting: boolean) => ({ gone: [{ season: 2, waiting }] });
  const who = me as unknown as Me;
  const told = (requests: RequestView[], season: number | null = 2) => {
    const { asked, offered } = askedFor(requests, season, who);
    return [asked?.id, offered];
  };
  expect(told([])).toEqual([undefined, true]);
  expect(told([own("requested", { seasons: [1] })])).toEqual([undefined, true]);
  // On its way, here, or gone: all of the season, or some with the rest on its way.
  expect(told([own("requested", { seasons: [2] })])).toEqual(["r1", false]);
  expect(told([own("available", { seasons: [2] })])).toEqual([undefined, false]);
  expect(told([own("available", { seasons: [2], ...gone(false) })])).toEqual([undefined, true]);
  expect(told([own("gone", { seasons: [2], ...gone(false) })])).toEqual([undefined, true]);
  expect(told([own("requested", { episodes: "all", ...gone(false) })])).toEqual([undefined, true]);
  expect(told([own("requested", { episodes: "all", ...gone(true) })])).toEqual(["r1", true]);
  expect(told([own("requested", { episodes: "all", ...gone(true) })], 1)).toEqual(["r1", false]);
  // Request again brings what has gone too; another season's failure doesn't stand in its way.
  expect(told([own("failed", { seasons: [2], ...gone(true) })])).toEqual(["r1", false]);
  expect(told([own("failed", { seasons: [1, 2], ...gone(false) })])).toEqual([undefined, true]);
  // But of the seasons asked for beside it, only what failed: they're offered too.
  expect(told([own("failed", { episodes: "all", seasons: [2], ...gone(true) })])).toEqual(["r1", true]);
  expect(told([own("failed", { episodes: "coming", seasons: [2], ...gone(true) })])).toEqual(["r1", true]);
  // The whole show's never asked for its specials.
  expect(told([own("available", { episodes: "all" })], 0)).toEqual([undefined, true]);
  // Someone else's, for an administrator: its state while it's on its way, and nothing said of theirs.
  const alexs = { id: "r9", profile: "m", by: ["m"], seasons: [2] };
  expect(told([own("requested", alexs)])).toEqual(["r9", false]);
  expect(told([own("available", alexs)])).toEqual([undefined, true]);
  expect(told([own("requested", { ...alexs, ...gone(true) })])).toEqual(["r9", false]);
  expect(told([own("requested", { ...alexs }), own("available", { seasons: [2], ...gone(false) })])).toEqual([
    "r9",
    false,
  ]);
});

test("Request keeps focus while it's asked, and the page keeps the keyboard's place as it goes", async () => {
  let requests: unknown[] = [];
  let answer = () => {};
  let waits = new Promise<void>((resolve) => (answer = resolve));
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "GET /api/v1/wanted": () => ({ status: 200, body: { wants: [], more: false } }),
    "POST /api/v1/requests": async () => {
      await waits;
      requests = [asked("requested")];
      return { status: 201, body: requests[0] };
    },
    "DELETE /api/v1/requests/r1": async () => {
      await waits;
      requests = [];
      return { status: 204 };
    },
  });
  start("/works/w1");
  const request = await screen.findByRole<HTMLButtonElement>("button", { name: "Request" });
  await userEvent.click(request);
  await waitFor(() => expect(request.getAttribute("aria-busy")).toBe("true"));
  expect(request.disabled).toBe(false);
  expect(document.activeElement).toBe(request);
  answer();
  const remove = await screen.findByRole("button", { name: "Remove request" });
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "My List" })));
  waits = new Promise<void>((resolve) => (answer = resolve));
  await userEvent.click(remove);
  await waitFor(() => expect(remove.getAttribute("aria-busy")).toBe("true"));
  expect(document.activeElement).toBe(remove);
  answer();
  await screen.findByRole("button", { name: "Request" });
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Rate/ })));
});

test("a profile that may not request sees no Request, and no Requests page", async () => {
  signedIn(
    {
      "GET /api/v1/requests/options": () => ({
        status: 200,
        body: { may: false, not_here: "off", libraries: [], requests: false },
      }),
      "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    },
    member,
  );
  start("/works/w1");
  expect(await screen.findByRole("heading", { level: 1, name: "Heat" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Request" })).toBeNull();
  expect(screen.queryByRole("link", { name: "Requests" })).toBeNull();
  cleanup();
  start("/requests");
  expect(await screen.findByText("Nothing here")).toBeTruthy();
});

test("a member who may make no more requests keeps the Requests page while it has some", async () => {
  const sent = signedIn(
    {
      "GET /api/v1/requests/options": () => ({
        status: 200,
        body: { may: false, not_here: "off", libraries: [], requests: true },
      }),
      "GET /api/v1/requests": () => ({
        status: 200,
        body: {
          requests: [
            asked("downloading", { profile: "m", by: ["m"], names: ["Alex"] }),
            asked("failed", { id: "r2", work: "w2", title: "Tron", profile: "m", by: ["m"], names: ["Alex"] }),
            asked("available", { id: "r3", work: "w3", title: "Ronin", profile: "m", by: ["m"], names: ["Alex"] }),
          ],
        },
      }),
      "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    },
    member,
  );
  start("/requests");
  expect(await screen.findByRole("heading", { level: 1, name: "Requests" })).toBeTruthy();
  // The row and its link only: no rows of titles to request.
  const yours = (await screen.findByRole("heading", { level: 2, name: "Your requests" })).closest("section")!;
  expect(within(yours).getByRole("link", { name: "All requests" }).getAttribute("href")).toBe("/requests/all");
  expect(screen.queryByRole("region", { name: "To request" })).toBeNull();
  expect(sent.some((s) => s.route === "GET /api/v1/requests/rows")).toBe(false);
  expect(screen.getAllByRole("link", { name: "Requests" }).length).toBeGreaterThan(0);
  cleanup();
  start("/requests/all");
  expect(await screen.findByRole("heading", { level: 1, name: "All requests" })).toBeTruthy();
  // Asking again would be refused; what's ready can go, so the page can be emptied.
  expect(await screen.findByText("Tron")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Request Tron again" })).toBeNull();
  expect(screen.getByRole("button", { name: "Remove the request for Ronin" })).toBeTruthy();
});

test("Your requests leads with what couldn't be got, then what's on its way, then what's ready, and leaves out Following and watched", async () => {
  signedIn({
    "GET /api/v1/requests": () => ({
      status: 200,
      body: {
        requests: [
          asked("available", { id: "r1", title: "Heat", made: 5 }),
          asked("downloading", { id: "r2", work: "w2", title: "Tron", progress: 0.42, made: 4 }),
          asked("failed", { id: "r3", work: "w3", title: "Ronin", made: 3 }),
          asked("requested", { id: "r4", work: "w4", title: "Silo", kind: "show", episodes: "coming", made: 2 }),
          asked("available", { id: "r5", work: "w5", title: "Dune", watched: true, watched_by: ["p"], made: 1 }),
          asked("failed", { id: "r6", work: "w6", title: "Severance", kind: "show", episodes: "all", made: 0 }),
        ],
      },
    }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/requests");
  const yours = (await screen.findByRole("heading", { level: 2, name: "Your requests" })).closest("section")!;
  const titles = [...yours.querySelectorAll(".rq-card strong")].map((title) => title.textContent);
  expect(titles).toEqual(["Ronin", "Severance", "Tron", "Heat"]);
  expect(within(yours).getByRole("link", { name: "Play Heat" })).toBeTruthy();
  expect(within(yours).getByText(/On its way · 42/, { selector: ".rq-line *" })).toBeTruthy();
  // Couldn't get it leads to its line on All requests, where why and Request again are.
  await userEvent.click(within(yours).getByRole("link", { name: "Ronin: couldn’t get it. See why" }));
  const title = await screen.findByRole("link", { name: /^Ronin/ });
  await waitFor(() => expect(document.activeElement).toBe(title));
  expect(title.closest(".rq-row")!.classList.contains("rq-arrived")).toBe(true);
  expect(at.current).toMatch(/^\/requests\/all\/r/);
});

test("All requests groups every request, Following too; a watched one leaves Yours and says so on Everyone's", async () => {
  const others = asked("available", {
    id: "r3",
    work: "w3",
    title: "Ronin",
    profile: "m",
    by: ["m"],
    names: ["Alex"],
    watched_by: ["m"],
    ready_at: Date.now() - 4 * 86_400_000,
  });
  signedIn({
    "GET /api/v1/requests": () => ({
      status: 200,
      body: {
        requests: [
          asked("downloading", { progress: 0.5, watched_by: [] }),
          asked("failed", { id: "r2", work: "w2", title: "Tron", failure: "download_failed", watched_by: [] }),
          asked("requested", { id: "r4", work: "w4", title: "Silo", kind: "show", episodes: "coming", watched_by: [] }),
          // Followed, with every episode out so far here: it stays while the show runs, so it can be removed.
          asked("available", {
            id: "r6",
            work: "w6",
            title: "Severance",
            kind: "show",
            episodes: "all",
            watched_by: [],
          }),
          asked("available", { id: "r5", work: "w5", title: "Dune", watched_by: ["p"] }),
          others,
        ],
      },
    }),
  });
  start("/requests/all");
  expect(await screen.findByRole("heading", { level: 1, name: "All requests" })).toBeTruthy();
  await screen.findByRole("heading", { level: 2, name: /Couldn’t get/ });
  const groups = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
  expect(groups).toEqual(["Couldn’t get1", "On the way1", "Following2"]);
  expect(screen.queryByText("Dune")).toBeNull();
  expect(screen.getByRole("link", { name: /Yours/ }).textContent).toBe("Yours4");
  expect(screen.getByRole("button", { name: /Severance/ }).textContent).toBe("Remove");
  expect(screen.getByText("The download failed.")).toBeTruthy();
  expect(screen.getByText("As each one airs")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Request Tron again" })).toBeTruthy();
  await userEvent.click(screen.getByRole("link", { name: /Everyone’s/ }));
  const ready = await screen.findByRole("heading", { level: 2, name: /Ready to watch/ });
  const rows = within(ready.closest("section")!);
  // Since when, as its heading says the rest; and who has watched it.
  expect(rows.getByText("Since 4 days ago · Watched")).toBeTruthy();
  expect(rows.getByText(/Alex,/)).toBeTruthy();
  expect(rows.getAllByRole("link", { name: "Play" }).length).toBe(2);
});

/** A film's request that came, and was deleted since. */
const gone = (more: Record<string, unknown> = {}) =>
  asked("gone", { gone: [{ season: null, waiting: false }], watched_by: [], ...more });

test("a request whose title has gone isn't ready: Your requests and All requests offer Request", async () => {
  let requests = [
    gone(),
    asked("available", { id: "r2", work: "w2", title: "Tron", plays: true, watched_by: [], here: 1 }),
  ];
  const sent = signedIn({
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
    "POST /api/v1/requests": () => {
      requests = [asked("requested", { watched_by: [] }), requests[1]!];
      return { status: 201, body: requests[0] };
    },
  });
  start("/requests");
  const yours = (await screen.findByRole("heading", { level: 2, name: "Your requests" })).closest("section")!;
  // After what's ready; its caption says it once, as other cards that aren't here do.
  expect([...yours.querySelectorAll(".rq-card strong")].map((title) => title.textContent)).toEqual(["Tron", "Heat"]);
  expect(within(yours).getByRole("link", { name: /^Heat/ }).textContent).toBe("Heat 1995 · Not here");
  expect(within(yours).queryByRole("link", { name: "Play Heat" })).toBeNull();
  expect(await within(yours).findByRole("button", { name: "Request Heat" })).toBeTruthy();

  await userEvent.click(within(yours).getByRole("link", { name: "All requests" }));
  const group = (await screen.findByRole("heading", { level: 2, name: "Not here1" })).closest("section")!;
  expect(screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent)).toEqual([
    "Ready to watch1",
    "Not here1",
  ]);
  expect(within(group).queryByRole("link", { name: "Play" })).toBeNull();
  expect(within(group).getByRole("button", { name: "Remove the request for Heat" })).toBeTruthy();
  await userEvent.click(within(group).getByRole("button", { name: "Request Heat" }));
  expect(await screen.findByRole("heading", { level: 2, name: "On the way1" })).toBeTruthy();
  expect(screen.queryByRole("heading", { level: 2, name: /Not here/ })).toBeNull();
  expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({ work: "w1", library: "l1" });
});

test("a show with a season gone is ready for the rest, and offers Request for that season", async () => {
  const show = { kind: "show", episodes: "seasons", seasons: [1, 2], wanted: 4, here: 2, plays: true };
  const sent = signedIn({
    "GET /api/v1/requests": () => ({
      status: 200,
      body: {
        requests: [
          asked("available", {
            ...show,
            gone: [{ season: 2, waiting: false }],
            ready_at: Date.now() - 4 * 86_400_000,
            watched_by: [],
          }),
        ],
      },
    }),
    "GET /api/v1/requests/options": () => ({
      status: 200,
      body: { ...options, libraries: [{ library: "l1", name: "Shows", kind: "shows" }] },
    }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
    "POST /api/v1/requests": () => ({ status: 201, body: asked("requested", show) }),
  });
  start("/requests");
  expect((await screen.findByRole("link", { name: /^Heat/ })).textContent).toBe(
    "Heat 1995 · Seasons 1 and 2 · Partly here",
  );
  expect(screen.getByRole("link", { name: "Play Heat" })).toBeTruthy();
  cleanup();
  start("/requests/all");
  const ready = (await screen.findByRole("heading", { level: 2, name: "Ready to watch1" })).closest("section")!;
  expect(within(ready).getByText("Partly here · Since 4 days ago")).toBeTruthy();
  expect(within(ready).getByRole("link", { name: "Play" })).toBeTruthy();
  await userEvent.click(within(ready).getByRole("button", { name: "Request Heat" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({
      work: "w1",
      seasons: [2],
      library: "l1",
    }),
  );
});

test("a request whose files can't be reached for now says so, without Play or Request", async () => {
  signedIn({
    "GET /api/v1/requests": () => ({
      status: 200,
      body: { requests: [asked("available", { plays: false, ready_at: Date.now(), watched_by: [] })] },
    }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
  });
  for (const page of ["/requests", "/requests/all"]) {
    start(page);
    expect(await screen.findByText("Can’t play right now", { selector: ".rq-line *" })).toBeTruthy();
    expect(screen.queryByRole("link", { name: /^Play( Heat)?$/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Request Heat" })).toBeNull();
    cleanup();
  }
});

test("an administrator asks for what someone else's request lost as their own", async () => {
  const alexs = { id: "r9", profile: "m", by: ["m"], names: ["Alex"] };
  let requests = [gone(alexs)];
  signedIn({ "GET /api/v1/requests": () => ({ status: 200, body: { requests } }) });
  start("/requests/all/everyone");
  expect(await screen.findByRole("button", { name: "Request Heat" })).toBeTruthy();
  cleanup();
  // Once theirs is on its way, Alex's has nothing more to offer.
  requests = [asked("requested", { watched_by: [] }), gone(alexs)];
  start("/requests/all/everyone");
  await screen.findByRole("heading", { level: 2, name: "Not here1" });
  expect(screen.queryByRole("button", { name: "Request Heat" })).toBeNull();
  cleanup();
  // Nor does a member's page, once they may make no more.
  requests = [gone(alexs)];
  signedIn(
    {
      "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
      "GET /api/v1/requests/options": () => ({
        status: 200,
        body: { may: false, not_here: "off", libraries: [], requests: true },
      }),
      "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
    },
    member,
  );
  start("/requests");
  expect(await screen.findByText("Not here", { selector: ".rq-line *" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Request Heat" })).toBeNull();
});

test.each([
  ["sees everything", "on", 0],
  ["sees everything, with no TMDB key", "no_tmdb", 0],
  ["has limits", "off", 1],
])("a ready request's row, for a profile that %s", async (_, notHere, removes) => {
  signedIn({
    "GET /api/v1/requests/options": () => ({ status: 200, body: { ...options, not_here: notHere } }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked("available")] } }),
  });
  start("/requests/all");
  await screen.findByRole("link", { name: "Play" });
  expect(screen.queryAllByRole("button", { name: "Remove the request for Heat" })).toHaveLength(removes);
});

test("Requests' rows hold titles to request, and one requested keeps its card", async () => {
  const card = (tmdb: string, title: string, out?: string) => ({ kind: "movie", tmdb, title, year: 2026, out });
  let requests: unknown[] = [];
  const sent = signedIn({
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "GET /api/v1/requests/rows": () => ({
      status: 200,
      body: {
        rows: [
          // Trending's list holds more than its row; Coming to cinemas' doesn't.
          {
            kind: "trending",
            title: "Trending this week",
            more: true,
            titles: [card("1", "Arrival"), card("2", "Contact")],
          },
          {
            kind: "cinemas",
            title: "Coming to cinemas",
            more: false,
            titles: [card("3", "Paper Moons", "2026-12-04")],
          },
          { kind: "unknown", title: "Something new", more: true, titles: [card("4", "Unknown")] },
        ],
      },
    }),
    "POST /api/v1/requests": () => {
      requests = [asked("requested", { work: "w9", title: "Arrival", tmdb: "1" })];
      return { status: 201, body: requests[0] };
    },
  });
  const { client } = start("/requests");
  const region = await screen.findByRole("region", { name: "To request" });
  expect(
    within(region)
      .getAllByRole("heading", { level: 2 })
      .map((h) => h.textContent),
  ).toEqual(["Trending this week", "Coming to cinemas"]);
  // See all only where the list holds more than the row, its name saying whose.
  const all = within(region).getAllByRole("link", { name: /See all/ });
  expect(all.map((a) => a.getAttribute("href"))).toEqual(["/requests/list/trending"]);
  expect(all[0]!.textContent).toBe("See all");
  within(region).getByRole("link", { name: "See all Trending this week" });
  // No "Not here", which every card there would say; Coming to cinemas says when it's out.
  expect(within(region).getByRole("link", { name: "Arrival 2026" })).toBeTruthy();
  expect(within(region).getByText("2026 · Out December 4")).toBeTruthy();
  expect(within(region).queryByText(/Not here/)).toBeNull();
  // Nothing in progress: the page leads with the rows.
  expect(screen.queryByRole("heading", { level: 2, name: "Your requests" })).toBeNull();
  await userEvent.click(within(region).getByRole("button", { name: "Request Arrival" }));
  // The request joins Your requests above at once; its card stays, its state where Request was.
  const yours = (await screen.findByRole("heading", { level: 2, name: "Your requests" })).closest("section")!;
  expect(within(yours).getByText("Arrival")).toBeTruthy();
  expect(within(region).getByRole("link", { name: "Arrival 2026 Requested" })).toBeTruthy();
  expect(sent.filter((s) => s.route === "GET /api/v1/requests/rows").length).toBe(1);
  // Come and deleted since, or removed elsewhere: the card offers Request again.
  requests = [
    asked("gone", {
      work: "w9",
      title: "Arrival",
      tmdb: "1",
      gone: [{ season: null, waiting: false }],
      watched_by: [],
    }),
  ];
  await client.invalidateQueries({ queryKey: ["requests", "list"] });
  expect(await within(region).findByRole("button", { name: "Request Arrival" })).toBeTruthy();
  requests = [asked("requested", { work: "w9", title: "Arrival", tmdb: "1" })];
  await client.invalidateQueries({ queryKey: ["requests", "list"] });
  expect(await within(region).findByRole("link", { name: "Arrival 2026 Requested" })).toBeTruthy();
  requests = [];
  await client.invalidateQueries({ queryKey: ["requests", "list"] });
  expect(await within(region).findByRole("button", { name: "Request Arrival" })).toBeTruthy();
  expect(within(region).getByRole("link", { name: "Arrival 2026" })).toBeTruthy();
});

test("a show's card asks into the library its request went to, once it has gone", async () => {
  const titles = [{ kind: "show", tmdb: "1", title: "Silo", year: 2023 }];
  const gone = [1, 2].map((season) => ({ season, waiting: false }));
  const silo = asked("available", { work: "s1", kind: "show", title: "Silo", tmdb: "1", library: "l9", gone });
  const sent = signedIn({
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [silo] } }),
    "GET /api/v1/requests/options": () => ({
      status: 200,
      body: { ...options, libraries: ["l8", "l9"].map((library) => ({ library, name: library, kind: "shows" })) },
    }),
    "GET /api/v1/requests/rows": () => ({
      status: 200,
      body: { rows: [{ kind: "trending", title: "Trending this week", more: false, titles }] },
    }),
    "POST /api/v1/requests": () => ({ status: 201, body: silo }),
  });
  start("/requests");
  await userEvent.click(await screen.findByRole("button", { name: "Request Silo" }));
  const choice = await screen.findByRole("dialog", { name: "Request Silo" });
  await userEvent.click(within(choice).getByRole("button", { name: "Request" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({
      tmdb: "1",
      kind: "show",
      library: "l9",
      episodes: "all",
    }),
  );
});

test("each row's See all opens its whole list as a grid, and one requested there keeps its card", async () => {
  const card = (tmdb: string, title: string, out?: string) => ({ kind: "movie", tmdb, title, year: 2026, out });
  const sent = signedIn({
    // Asked for before the list was drawn (a cache shown again on Back): its state, not Request.
    "GET /api/v1/requests": () => ({
      status: 200,
      body: { requests: [asked("requested", { id: "r7", work: "w7", title: "Old Ask", tmdb: "7" })] },
    }),
    "GET /api/v1/requests/rows": () => ({
      status: 200,
      body: {
        rows: [
          { kind: "cinemas", title: "Coming to cinemas", more: true, titles: [card("3", "Paper Moons", "2026-12-04")] },
        ],
      },
    }),
    "GET /api/v1/requests/rows/cinemas": () => ({
      status: 200,
      body: {
        kind: "cinemas",
        title: "Coming to cinemas",
        titles: [
          card("3", "Paper Moons", "2026-12-04"),
          card("5", "Low Tide", "2027-01-08"),
          card("7", "Old Ask", "2027-02-01"),
        ],
      },
    }),
    "POST /api/v1/requests": () => ({
      status: 201,
      body: asked("requested", { work: "w9", title: "Low Tide", tmdb: "5" }),
    }),
  });
  const { client } = start("/requests");
  const region = await screen.findByRole("region", { name: "To request" });
  await userEvent.click(within(region).getByRole("link", { name: /^See all / }));
  await waitFor(() => expect(at.current).toBe("/requests/list/cinemas"));
  expect(await screen.findByRole("heading", { level: 1, name: "Coming to cinemas" })).toBeTruthy();
  const grid = screen.getByRole("list");
  expect(within(grid).getAllByRole("listitem").length).toBe(3);
  expect(await within(grid).findByRole("link", { name: /^Old Ask 2026 .*Requested$/ })).toBeTruthy();
  expect(within(grid).queryByRole("button", { name: "Request Old Ask" })).toBeNull();
  // Its date in another year says the year.
  expect(within(grid).getByText("2026 · Out January 8, 2027")).toBeTruthy();
  forgetAnnounced();
  await userEvent.click(within(grid).getByRole("button", { name: "Request Low Tide" }));
  const requested = await within(grid).findByRole("link", { name: /^Low Tide 2026 .*Requested$/ });
  // Request gave way to its state: the poster has focus, so a remote stays on the card.
  expect(document.activeElement).toBe(requested);
  await settled(client);
  // Its label says it's requested: it isn't announced as well. The region
  // would be there again as soon as anything was, its words a moment after.
  expect(document.getElementById("announce")).toBeNull();
  expect(sent.filter((s) => s.route === "GET /api/v1/requests/rows/cinemas").length).toBe(1);
  // The way back is to Requests.
  const back = screen.getByRole("heading", { level: 1 }).closest(".library")!.querySelector("a.back");
  expect(back?.getAttribute("href")).toBe("/requests");
});

test("a See all with nothing left says so, and without TMDB an administrator is sent to Connections", async () => {
  let tmdb = true;
  signedIn({
    "GET /api/v1/requests/options": () => ({ status: 200, body: { ...options, not_here: tmdb ? "on" : "no_tmdb" } }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [] } }),
    "GET /api/v1/requests/rows/trending": () => ({
      status: 200,
      body: { kind: "trending", title: "Trending this week", titles: [] },
    }),
  });
  start("/requests/list/trending");
  expect(await screen.findByText("Nothing to request")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Search" }).getAttribute("href")).toBe("/search");
  cleanup();
  tmdb = false;
  start("/requests/list/trending");
  expect(await screen.findByText("Films and shows to request come from TMDB, which needs a key.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Connections" }).getAttribute("href")).toBe("/settings/connections");
  // A kind this client doesn't draw goes to Requests.
  cleanup();
  start("/requests/list/genres");
  await waitFor(() => expect(at.current).toBe("/requests"));
});

test("a See all is Nothing here for a profile that may not request titles that aren't here", async () => {
  const sent = signedIn(
    {
      "GET /api/v1/requests/options": () => ({ status: 200, body: { ...options, not_here: "off" } }),
      "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked("requested")] } }),
    },
    member,
  );
  start("/requests/list/trending");
  expect(await screen.findByText("Nothing here")).toBeTruthy();
  expect(sent.some((s) => s.route === "GET /api/v1/requests/rows/trending")).toBe(false);
});

test("with nothing in progress, All requests is a button in Requests' head", async () => {
  signedIn({
    "GET /api/v1/requests": () => ({
      status: 200,
      body: { requests: [asked("available", { watched: true, watched_by: ["p"] })] },
    }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/requests");
  // Watched by the profile, but still anyone's for an administrator to list.
  expect(await screen.findByText("Nothing on its way")).toBeTruthy();
  expect(screen.getByRole("link", { name: "All requests" }).getAttribute("href")).toBe("/requests/all");
});

test("an empty Requests page points to Search, or with no TMDB, an administrator to Connections", async () => {
  let tmdb = true;
  let requests: unknown[] = [];
  const sent = signedIn({
    "GET /api/v1/requests/options": () => ({ status: 200, body: { ...options, not_here: tmdb ? "on" : "no_tmdb" } }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/requests");
  expect(await screen.findByText("Nothing requested yet")).toBeTruthy();
  expect(await screen.findByRole("link", { name: "Search" })).toBeTruthy();
  cleanup();
  tmdb = false;
  const before = sent.filter((s) => s.route === "GET /api/v1/requests/rows").length;
  start("/requests");
  expect(await screen.findByText("Films and shows to request come from TMDB, which needs a key.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Go to Connections" }).getAttribute("href")).toBe("/settings/connections");
  expect(sent.filter((s) => s.route === "GET /api/v1/requests/rows").length, "no rows asked for").toBe(before);
  // Others' requests to list don't hide it; All requests goes in the head.
  cleanup();
  requests = [asked("requested", { profile: "m", by: ["m"], names: ["Alex"] })];
  start("/requests");
  expect(await screen.findByText("Films and shows to request come from TMDB, which needs a key.")).toBeTruthy();
  expect(screen.getByText("Nothing on its way")).toBeTruthy();
  expect(screen.getByRole("link", { name: "All requests" }).getAttribute("href")).toBe("/requests/all");
});

test("with nothing requested, rows that couldn't be had say so in place of the empty page", async () => {
  signedIn({
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [] } }),
    "GET /api/v1/requests/rows": () => ({ status: 500, body: { code: "internal", message: "no" } }),
  });
  start("/requests");
  expect(await screen.findByRole("button", { name: /Try again/ }, { timeout: 5000 })).toBeTruthy();
  expect(screen.queryByText("Nothing requested yet")).toBeNull();
});

test("what may be requested not had: Requests says so, an administrator's All requests lists anyway", async () => {
  signedIn({
    "GET /api/v1/requests/options": () => ({ status: 500, body: { code: "internal", message: "no" } }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked("failed")] } }),
  });
  start("/requests");
  expect(await screen.findByRole("button", { name: /Try again/ }, { timeout: 5000 })).toBeTruthy();
  cleanup();
  start("/requests/everyone");
  expect(await screen.findByRole("link", { name: /^Heat/ }, { timeout: 5000 })).toBeTruthy();
  expect(at.current).toBe("/requests/all/everyone");
  expect(await screen.findByRole("button", { name: "Retry" }, { timeout: 5000 })).toBeTruthy();
});

test("Requests' rows that couldn't be had say so, not that there's nothing", async () => {
  // A show followed, off Your requests: All requests stays in reach.
  const followed = asked("requested", { kind: "show", episodes: "coming" });
  signedIn({
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [followed] } }),
    "GET /api/v1/requests/rows": () => ({ status: 500, body: { code: "internal", message: "no" } }),
  });
  start("/requests");
  expect(await screen.findByRole("button", { name: /Try again/ }, { timeout: 5000 })).toBeTruthy();
  expect(screen.queryByText("Nothing on its way")).toBeNull();
  expect(screen.getByRole("link", { name: "All requests" }).getAttribute("href")).toBe("/requests/all");
});

test("Everyone's old address opens All requests", async () => {
  signedIn({ "GET /api/v1/requests": () => ({ status: 200, body: { requests: [] } }) });
  start("/requests/everyone");
  expect(await screen.findByText("Nobody has requested anything")).toBeTruthy();
  expect(at.current).toBe("/requests/all/everyone");
});

test("every page of requests is read", async () => {
  const sent = signedIn({
    "GET /api/v1/requests": (_, url) =>
      url.searchParams.get("after") === "p2"
        ? { status: 200, body: { requests: [asked("failed", { id: "r2", work: "w2", title: "Tron" })] } }
        : { status: 200, body: { requests: [asked("downloading", { progress: 0.5 })], next: "p2" } },
  });
  start("/requests/all");
  expect(await screen.findByRole("button", { name: "Request Tron again" })).toBeTruthy();
  expect(screen.getByText("Heat")).toBeTruthy();
  const pages = sent.filter((s) => s.route === "GET /api/v1/requests").map((s) => s.url.searchParams.get("limit"));
  expect(pages.slice(0, 2)).toEqual(["200", "200"]);
});

test("the bell lists other people's requests that couldn't be got, each opening its line", async () => {
  const failed = [
    asked("failed", { id: "r2", work: "w2", title: "Past Lives", profile: "m", by: ["m"], names: ["Alex"] }),
    asked("failed", { id: "r3", work: "w3", title: "Tron" }),
  ];
  // Alex's on its way too, which the indicator, asking for those that couldn't be got only, leaves out.
  const going = asked("requested", { id: "r4", work: "w4", title: "Heat", profile: "m", by: ["m"], names: ["Alex"] });
  const sent = signedIn({
    "GET /api/v1/requests": (_, url) => ({
      status: 200,
      body: { requests: url.searchParams.get("state") === "failed" ? failed : [...failed, going] },
    }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/requests");
  const indicator = await screen.findByRole("button", { name: "Notifications, 1 thing needs an administrator" });
  expect(sent.some((s) => s.route === "GET /api/v1/requests" && s.url.searchParams.get("state") === "failed")).toBe(
    true,
  );
  await userEvent.click(indicator);
  await userEvent.click(await screen.findByRole("link", { name: /Couldn’t get Past Lives/ }));
  const title = await screen.findByRole("link", { name: /^Past Lives/ });
  await waitFor(() => expect(document.activeElement).toBe(title));
  expect(at.current).toBe("/requests/all/everyone/r2");
});

test("clearing the last task keeps the bell open and moves focus to history", async () => {
  let failed = [
    asked("failed", { id: "r2", work: "w2", title: "Past Lives", profile: "m", by: ["m"], names: ["Alex"] }),
  ];
  signedIn({
    "GET /api/v1/requests": (_, url) => ({
      status: 200,
      body: { requests: url.searchParams.get("state") === "failed" ? failed : [] },
    }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
  });
  const { client } = start("/requests");
  await userEvent.click(await screen.findByRole("button", { name: "Notifications, 1 thing needs an administrator" }));
  const line = await screen.findByRole("link", { name: /Couldn’t get Past Lives/ });
  line.focus();
  expect(document.activeElement).toBe(line);
  // Alex's request was tried again elsewhere: nothing left to list.
  failed = [];
  await client.invalidateQueries({ queryKey: ["requests", "failed"] });
  await waitFor(() => expect(screen.queryByRole("button", { name: /needs? an administrator/ })).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("link", { name: "View all notifications" }));
});

test("Discover's old address opens Requests with rows to request, else Home", async () => {
  let rows: unknown[] = [];
  signedIn({
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [] } }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/discover");
  await waitFor(() => expect(at.current).toBe("/"));
  cleanup();
  rows = [
    {
      kind: "trending",
      title: "Trending this week",
      more: false,
      titles: [{ kind: "movie", tmdb: "1", title: "Arrival" }],
    },
  ];
  start("/discover");
  await waitFor(() => expect(at.current).toBe("/requests"));
});

test("Search everywhere leads when nothing here matches, and a title found is requested by its TMDB id", async () => {
  const sent = signedIn({
    "GET /api/v1/search": () => ({ status: 200, body: { titles: [], people: [] } }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/libraries/l1/collections": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [] } }),
    "GET /api/v1/search/everywhere": () => ({
      status: 200,
      body: { items: [{ kind: "movie", tmdb: "501", title: "Ronin", year: 1998 }] },
    }),
    "POST /api/v1/requests": () => ({
      status: 201,
      body: asked("requested", { work: "w5", title: "Ronin" }),
    }),
  });
  start("/search?q=ronin");
  const everywhere = await screen.findByRole("link", { name: "Search everywhere" });
  expect(sent.some((s) => s.route === "GET /api/v1/search/everywhere")).toBe(false);
  await userEvent.click(everywhere);
  expect(await screen.findByRole("heading", { level: 2, name: /Not here/ })).toBeTruthy();
  expect(screen.getByText("None here · 1 elsewhere")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Ronin 1998 · Not here" }).getAttribute("href")).toBe("/not-here/movie/501");
  await userEvent.click(screen.getByRole("button", { name: "Request Ronin" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/requests")?.body).toEqual({
      tmdb: "501",
      kind: "movie",
      library: "l1",
    }),
  );
  // Once asked, the card opens its work, and says so.
  expect(await screen.findByRole("link", { name: "Ronin 1998 Requested" })).toBeTruthy();
});

test("adding Radarr tests it first, and says why a test failed", async () => {
  let attempt = 0;
  signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/connections/fulfiller/test": () => {
      attempt += 1;
      if (attempt === 1)
        return {
          status: 422,
          body: {
            code: "invalid",
            message: "It didn't open.",
            details: { reason: "fulfiller.key_refused" },
          },
        };
      return {
        status: 200,
        body: {
          choices: {
            root_folders: [{ path: "/movies", accessible: true, free_bytes: 4_200_000_000_000 }],
            quality_profiles: [
              { id: 1, name: "Any" },
              { id: 4, name: "HD-1080p" },
            ],
          },
          facts: [
            { key: "fulfiller.found", values: { service: "Radarr", version: "5.14" } },
            { key: "fulfiller.root_folder", values: { path: "/movies" } },
            { key: "fulfiller.quality_profile", values: { name: "HD-1080p" } },
          ],
        },
      };
    },
  });
  start("/settings/automation/new/radarr");
  await userEvent.type(await screen.findByLabelText("Address"), "http://radarr:7878");
  await userEvent.type(screen.getByLabelText("API key"), "0123456789abcdef");
  expect((screen.getByRole("button", { name: "Add Radarr" }) as HTMLButtonElement).disabled).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Test" }));
  expect(await screen.findByText(/refused the key/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Test" }));
  expect(await screen.findByText("Radarr 5.14 answered.")).toBeTruthy();
  const quality = (await screen.findByLabelText("Quality")) as HTMLSelectElement;
  await waitFor(() => expect(quality.value).toBe("4"));
  expect((screen.getByLabelText("Root folder") as HTMLSelectElement).value).toBe("/movies");
  expect(screen.getByRole("option", { name: /^\/movies · 4\.2.TB free$/ })).toBeTruthy();
});

test("a test that reaches another service names it, and one that can't tell says to check the address", async () => {
  const failures = [
    { reason: "fulfiller.not_the_service", reason_values: { found: "Sonarr" } },
    { reason: "fulfiller.not_as_the_service" },
  ];
  let attempt = 0;
  signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/connections/fulfiller/test": () => ({
      status: 422,
      body: { code: "invalid", message: "It didn't open.", details: failures[attempt++] },
    }),
  });
  start("/settings/automation/new/radarr");
  await userEvent.type(await screen.findByLabelText("Address"), "http://radarr:7878");
  await userEvent.type(screen.getByLabelText("API key"), "0123456789abcdef");
  await userEvent.click(screen.getByRole("button", { name: "Test" }));
  expect(await screen.findByText("Something answered, but it’s Sonarr, not Radarr.")).toBeTruthy();
  const unnamed =
    "Something answered at that address, but not as Radarr would. Check the address, including any URL base.";
  await userEvent.click(screen.getByRole("button", { name: "Test" }));
  expect(await screen.findByText(unnamed)).toBeTruthy();
});

test("a new connection is named apart from those there, and a refused key is said in its own words", async () => {
  const radarr = {
    id: "c0",
    integration: "radarr",
    name: "Radarr",
    config: { address: "http://radarr:7878" },
    roles: ["fulfiller"],
    secret_endings: {},
    secrets_set: ["api_key"],
    health: { state: "offline", reason: "fulfiller.key_refused" },
  };
  signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [radarr] } }),
  });
  start("/settings/automation/new/radarr");
  await waitFor(() => expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Radarr 2"));
  await userEvent.click(screen.getAllByRole("link", { name: "Automation" })[0]!);
  // A refused key in its own words.
  expect(await screen.findByText("Key refused")).toBeTruthy();
  expect(screen.queryByText("Can’t reach it")).toBeNull();
});

const radarr = (id: string, name: string) => ({
  id,
  integration: "radarr",
  name,
  roles: ["fulfiller"],
  config: { address: "http://radarr.example.invalid", root_folder: "/movies" },
  secrets_set: ["api_key"],
  secret_endings: {},
  health: { state: "online" },
});

test.each([
  [
    "fulfiller.failing",
    "Needs a look",
    "Radarr answered, but it’s having trouble. Requests for films wait until it’s working.",
  ],
  ["cant_connect", "Can’t reach it", /Nothing answered at that address.* Requests for films wait until it answers\.$/],
  [
    "secrets_unreadable",
    "Can’t reach it",
    /^Bosh can't read the key or password it saved for Radarr\. Enter it again\. Requests for films wait/,
  ],
])("a Radarr that's %s says so in its row", async (reason, pill, why) => {
  const down = { ...radarr("c0", "Radarr"), health: { state: "offline", reason } };
  signedIn({ "GET /api/v1/connections": () => ({ status: 200, body: { items: [down] } }) });
  start("/settings/automation");
  expect(await screen.findByText(why)).toBeTruthy();
  expect(screen.getByText(pill)).toBeTruthy();
});

test("a connection's page gives its webhook's address to copy, and makes a new one", async () => {
  const radarr = {
    id: "c1",
    integration: "radarr",
    name: "Radarr",
    config: { address: "http://radarr:7878", root_folder: "/movies", quality_profile: 4 },
    roles: ["fulfiller"],
    secret_endings: {},
    secrets_set: ["api_key"],
  };
  const writeText = vi.fn(() => Promise.resolve());
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  const sent = signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [radarr] } }),
    "GET /api/v1/connections/c1/fulfiller": () => ({
      status: 200,
      body: { root_folders: [{ path: "/movies", accessible: true }], quality_profiles: [{ id: 4, name: "HD-1080p" }] },
    }),
    "GET /api/v1/connections/c1/webhook": () => ({
      status: 200,
      body: { path: "/api/v1/automation/hooks/c1/old" },
    }),
    "POST /api/v1/connections/c1/webhook": () => ({
      status: 200,
      body: {
        path: "/api/v1/automation/hooks/c1/new",
        address: "http://192.168.1.5:2674/api/v1/automation/hooks/c1/new",
      },
    }),
  });
  start("/settings/automation/c1");
  expect(await screen.findByText(/\/api\/v1\/automation\/hooks\/c1\/old$/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Copy" }));
  expect(writeText).toHaveBeenCalledWith(`${window.location.origin}/api/v1/automation/hooks/c1/old`);
  await userEvent.click(screen.getByRole("button", { name: "Make a new address" }));
  expect(sent.some((s) => s.route === "POST /api/v1/connections/c1/webhook")).toBe(false);
  const ask = await screen.findByRole("dialog", { name: "Make a new webhook address?" });
  await userEvent.click(within(ask).getByRole("button", { name: "Make a new address" }));
  // By the server's own address, where it gives one.
  expect(await screen.findByText("http://192.168.1.5:2674/api/v1/automation/hooks/c1/new")).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/connections/c1/webhook")).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Copy" }));
  expect(writeText).toHaveBeenLastCalledWith("http://192.168.1.5:2674/api/v1/automation/hooks/c1/new");
});

test("choosing where a library's requests go sets the folder too, so another connection's own folder can be saved", async () => {
  const sent = signedIn({
    "GET /api/v1/connections": () => ({
      status: 200,
      body: { items: [radarr("c1", "Radarr"), radarr("c2", "Radarr 4K")] },
    }),
    "GET /api/v1/libraries/l1/import-target": () => ({
      status: 200,
      body: { import_target: { connection: "c1", root_folder: "/kept" } },
    }),
    "GET /api/v1/connections/c1/fulfiller": () => ({
      status: 200,
      body: { root_folders: [{ path: "/kept", accessible: true }], quality_profiles: [] },
    }),
    "GET /api/v1/connections/c2/fulfiller": () => ({ status: 200, body: { root_folders: [], quality_profiles: [] } }),
    "PUT /api/v1/libraries/l1/import-target": () => ({ status: 200, body: { connection: "c1" } }),
  });
  start("/settings/automation");
  await userEvent.click(await screen.findByRole("button", { name: /Movies/ }));
  const dialog = await screen.findByRole("dialog");
  const [connection, folder] = within(dialog).getAllByRole<HTMLSelectElement>("combobox");
  await waitFor(() => expect(folder!.value).toBe("/kept"));
  const save = within(dialog).getByRole("button", { name: "Save" });
  expect(save.getAttribute("aria-disabled")).toBe("true");
  await userEvent.selectOptions(connection!, "c2");
  await userEvent.selectOptions(connection!, "c1");
  // The same connection, now with its own folder.
  expect(save.getAttribute("aria-disabled")).toBe("false");
  await userEvent.click(save);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent.filter((s) => s.route.startsWith("PUT")).map((s) => s.body)).toEqual([{ connection: "c1" }]);
});

test("where requests go shows once it's known, and can be set to nowhere when it can't be had", async () => {
  let answer: () => void = () => undefined;
  let known = true;
  const sent = signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [radarr("c1", "Radarr")] } }),
    "GET /api/v1/libraries/l1/import-target": async () => {
      if (!known) return { status: 400, body: { error: { code: "bad", message: "It couldn't be read." } } };
      await new Promise<void>((done) => (answer = done));
      return { status: 200, body: { import_target: { connection: "c1", root_folder: null } } };
    },
    "GET /api/v1/connections/c1/fulfiller": () => ({ status: 200, body: { root_folders: [], quality_profiles: [] } }),
    "DELETE /api/v1/libraries/l1/import-target": () => ({ status: 204, body: undefined }),
  });
  const save = () => screen.getByRole("button", { name: "Save" });
  start("/settings/automation");
  await userEvent.click(await screen.findByRole("button", { name: /Movies/ }));
  await screen.findByRole("dialog");
  expect(save().getAttribute("aria-disabled")).toBe("true");
  answer();
  await waitFor(() => expect(screen.getAllByRole<HTMLSelectElement>("combobox")[0]!.value).toBe("c1"));
  expect(save().getAttribute("aria-disabled")).toBe("true");
  await userEvent.selectOptions(screen.getAllByRole("combobox")[0]!, "");
  expect(save().getAttribute("aria-disabled")).toBe("false");
  cleanup();

  known = false;
  start("/settings/automation");
  await userEvent.click(await screen.findByRole("button", { name: /Movies/ }));
  await waitFor(() => expect(save().getAttribute("aria-disabled")).toBe("false"));
  await userEvent.click(save());
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent.filter((s) => !s.route.startsWith("GET")).map((s) => s.route)).toEqual([
    "DELETE /api/v1/libraries/l1/import-target",
  ]);
});

test("a dialog of where requests go keeps its library as a scan adds to it, and a folder chosen its connection", async () => {
  let works = 1;
  let connection = "c1";
  const folders = { root_folders: [{ path: "/films", accessible: true }], quality_profiles: [] };
  const sent = signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ ...movies, works }] } }),
    "GET /api/v1/connections": () => ({
      status: 200,
      body: { items: [radarr("c1", "Radarr"), radarr("c2", "Radarr 4K")] },
    }),
    "GET /api/v1/libraries/l1/import-target": () => ({
      status: 200,
      body: { import_target: { connection, root_folder: null } },
    }),
    "GET /api/v1/connections/c1/fulfiller": () => ({ status: 200, body: folders }),
    "GET /api/v1/connections/c2/fulfiller": () => ({ status: 200, body: folders }),
    "PUT /api/v1/libraries/l1/import-target": () => ({ status: 200, body: { connection: "c1" } }),
  });
  const { client } = start("/settings/automation");
  await userEvent.click(await screen.findByRole("button", { name: /Movies/ }));
  await waitFor(() => expect(screen.getAllByRole<HTMLSelectElement>("combobox")[0]!.value).toBe("c1"));
  const [to, folder] = screen.getAllByRole<HTMLSelectElement>("combobox");
  works = 2;
  await act(() => client.refetchQueries({ queryKey: ["libraries"] }));
  expect(to!.value).toBe("c1");
  expect(screen.getByRole("button", { name: "Save" }).getAttribute("aria-disabled")).toBe("true");
  await within(folder!).findByRole("option", { name: "/films" });
  await userEvent.selectOptions(folder!, "/films");
  connection = "c2";
  await act(() => client.refetchQueries({ queryKey: ["settings", "import-target"] }));
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent.filter((s) => s.route.startsWith("PUT")).map((s) => s.body)).toEqual([
    { connection: "c1", root_folder: "/films" },
  ]);
});

test("with no connection, Request again and Remove say so under them, and nothing's sent later", async () => {
  const sent = signedIn({
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [asked("failed")] } }),
  });
  const { client } = start("/requests/all");
  const again = await screen.findByRole("button", { name: "Request Heat again" });
  const actions = within(again.closest<HTMLElement>(".rq-row-actions")!);
  const { back } = noConnection(client);
  await userEvent.click(again);
  await waitFor(() => expect(actions.getAllByRole("alert").map((a) => a.textContent)).toEqual([UNREACHABLE]));
  expect(document.activeElement).toBe(again);
  await userEvent.click(actions.getByRole("button", { name: /^Remove/ }));
  await waitFor(() => expect(actions.getAllByRole("alert")).toHaveLength(2));
  await back();
  expect(sent.filter((s) => /^(POST|DELETE) /.test(s.route))).toEqual([]);
});

test("with no connection, My List on the page of a title that isn't here says so, and isn't sent later", async () => {
  const page = { tmdb: 501, kind: "movie", title: "Ronin", year: 1998, my_list: false, cast: [], genres: [] };
  const sent = signedIn({ "GET /api/v1/not-here/movie/501": () => ({ status: 200, body: page }) });
  const { client } = start("/not-here/movie/501");
  const list = await screen.findByRole("button", { name: "My List" });
  const { back } = noConnection(client);
  await userEvent.click(list);
  expect((await within(list.parentElement!).findByRole("alert")).textContent).toBe(UNREACHABLE);
  expect(list.getAttribute("aria-pressed")).toBe("false");
  await back();
  expect(sent.some((s) => s.route.startsWith("PUT"))).toBe(false);
});

test("in All requests, each name written right to left has its own direction, and the line keeps its order", async () => {
  const libraries = [{ library: "l1", name: ARABIC, kind: "movies" }];
  const failed = asked("failed", { title: HEBREW, by: ["p", "m"], names: ["Sam", ARABIC], failure: "import_blocked" });
  const adding = asked("importing", { id: "r2", work: "w2", title: ARABIC, by: ["m"], names: [HEBREW], profile: "m" });
  signedIn({
    "GET /api/v1/requests/options": () => ({ status: 200, body: { ...options, libraries } }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests: [failed, adding] } }),
  });
  start("/requests/all/everyone");
  await screen.findByRole("link", { name: new RegExp(`^${HEBREW}`) });
  const main = screen.getByRole("main");
  await waitFor(() => expect(main.textContent).toContain(`Adding to ${ARABIC}`));
  expect(leftToRight(main)).toEqual([]);
});

test("what has gone, partly or for now, keeps each name written right to left in its own direction", async () => {
  const day = 86_400_000;
  const came = { by: ["p", "m"], names: ["Sam", ARABIC], watched_by: ["m"], plays: true, ready_at: Date.now() - day };
  const requests = [
    gone({ ...came, title: HEBREW }),
    asked("available", {
      ...came,
      id: "r2",
      work: "w2",
      kind: "show",
      title: ARABIC,
      episodes: "seasons",
      seasons: [1, 2],
      gone: [{ season: 2, waiting: false }],
    }),
    asked("available", { ...came, id: "r3", work: "w3", title: HEBREW, plays: false }),
  ];
  const libraries = ["movies", "shows"].map((kind) => ({
    library: kind === "movies" ? "l1" : "l2",
    name: HEBREW,
    kind,
  }));
  signedIn({
    "GET /api/v1/requests/options": () => ({ status: 200, body: { ...options, libraries } }),
    "GET /api/v1/requests": () => ({ status: 200, body: { requests } }),
    "GET /api/v1/requests/rows": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/requests");
  await screen.findByText(/Partly here/);
  const main = screen.getByRole("main");
  await waitFor(() => expect(main.textContent).toContain("Not here"));
  expect(leftToRight(main)).toEqual([]);

  act(() => at.navigate("/requests/all/everyone"));
  await screen.findByRole("heading", { level: 2, name: "Not here1" });
  await waitFor(() => expect(main.textContent).toContain(`For ${HEBREW}`));
  expect(main.textContent).toContain(`Partly here · Since yesterday · Watched by ${ARABIC}`);
  expect(leftToRight(main)).toEqual([]);
});
