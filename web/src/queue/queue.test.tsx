// The playback queue (specs/web.md#the-queue): the player's Queue and its
// panel, each change with Undo, Up next at the end, the queue kept from
// earlier, Play next and Add to queue in a title's More, the cast menu's
// queue, Autoplay in Account, and Clear the queue in Activity.
import { act, cleanup, render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { workQuery } from "../api";
import { SWITCHED } from "../askedAs";
import {
  ARABIC,
  at,
  HEBREW,
  leftToRight,
  me,
  remoteSockets,
  serve,
  start,
  type FakeSocket,
  type Handler,
  noFacts,
} from "../testing";
import { forgetCollecting, seeHere } from "../downloads/collector";
import { forgetStored, keptDownload, storeKept } from "../downloads/testing";
import { closePlayer, forgetSession, noteSession } from "../player/store";
import { forgetPageVersion, noteLost } from "../shell/serverReach";
import { queueQuery, type Entry, type Queue } from "./data";
import { QueueView } from "./QueueView";
import type { components } from "../schema";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.player(), pages.account(), import("../downloads/OfflinePlayer")]);

vi.mock("hls.js", () => ({
  default: class {
    static Events = { ERROR: "hlsError" };
    on() {}
    loadSource() {}
    attachMedia() {}
    destroy() {}
  },
}));

// The player for downloads isn't tested here: only what it was opened with.
const downloaded = vi.hoisted(() => ({ opened: [] as unknown[] }));
vi.mock("../downloads/OfflinePlayer", async () => {
  const { useLocation } = await import("react-router");
  return { OfflinePlayer: () => (downloaded.opened.push(useLocation().state), null) };
});

vi.mock("../downloads/kept", async (actual) =>
  (await import("../downloads/testing")).keptInMemory(await actual<typeof import("../downloads/kept")>()),
);

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  forgetSession("s1");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const heat = {
  id: "w1",
  kind: "movie",
  title: "Heat",
  year: 1995,
  origin: "provider",
  available: true,
  watched: false,
  duration_ms: 6_000_000,
  library: { id: "l1", name: "Movies", kind: "movies" },
  ids: [],
  genres: [],
  credits: [],
  copies: [
    {
      id: "c1",
      available: true,
      width: 1920,
      height: 1080,
      dynamic_range: "sdr",
      audio: 1,
      audio_tracks: [{ id: 1, codec: "aac", language: "eng", channels: 2, default: true, label_marks: [] }],
      subtitle_tracks: [],
      subtitles: null,
    },
  ],
  ...noFacts,
};
const tenet = { ...heat, id: "w9", title: "Tenet", year: 2020 };

const decision = {
  session: "s1",
  copy: "c1",
  method: "direct",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 0,
  duration_ms: 6_000_000,
  audio: 1,
  quality: { chosen: "auto", playing: "original", offered: [], server_choice: "original" },
  adaptive: false,
  original_only: false,
  reasons: [],
  subtitles: null,
  subtitle_tracks: [],
  parts: [],
};

const nowHeat: Entry = { id: "e0", work: "w1", kind: "film", title: "Heat", duration_ms: 6_000_000 };
const thing: Entry = { id: "e1", work: "w2", kind: "film", title: "The Thing", duration_ms: 6_540_000 };
const alien: Entry = { id: "e2", work: "w3", kind: "film", title: "Alien", duration_ms: 7_020_000 };
const missiles: Entry = {
  id: "e3",
  work: "w4",
  kind: "episode",
  title: "Missiles",
  show: "Slow Horses",
  season: 5,
  episode: 4,
  added_by: { profile: "p", device: "Kitchen TV" },
};

/**
 * A session's queue as the server keeps it: each change answered with the
 * queue as it is, its version moved on; `sent` has what was asked.
 */
function queueServer(next: Entry[] = [thing, alien, missiles], more: Partial<Queue> = {}) {
  let entries = [...next];
  let version = 1;
  let made = 100;
  const queue = (): Queue => ({
    session: "s1",
    version,
    kind: "video",
    now: nowHeat,
    next: entries,
    held_by: "server",
    autoplay: true,
    ...more,
  });
  const changed = () => {
    version += 1;
    return { status: 200, body: queue() };
  };
  const works: Record<string, Entry> = Object.fromEntries([thing, alien, missiles].map((e) => [e.work, e]));
  const routes: Record<string, Handler> = {
    "GET /api/v1/playback/s1/queue": () => ({ status: 200, body: queue() }),
    "POST /api/v1/playback/s1/queue": (body) => {
      const { works: added, at, place } = body as components["schemas"]["AddBody"];
      const fresh = added.map((work) => ({
        ...(works[work] ?? { work, kind: "film" as const, title: work }),
        id: `e${made++}`,
        work,
      }));
      const after = entries.findIndex((e) => e.id === place?.after);
      const before = entries.findIndex((e) => e.id === place?.before);
      const last = after >= 0 ? after + 1 : before >= 0 ? before : entries.length;
      const put = at === "next" || (place && place.after === null) ? 0 : last;
      entries = [...entries.slice(0, put), ...fresh, ...entries.slice(put)];
      return changed();
    },
    "DELETE /api/v1/playback/s1/queue": () => {
      entries = [];
      return changed();
    },
    "POST /api/v1/playback/s1/queue/shuffle": () => {
      entries = [...entries].reverse();
      return changed();
    },
  };
  for (const id of ["e1", "e2", "e3", ...Array.from({ length: 20 }, (_, n) => `e${100 + n}`)]) {
    routes[`DELETE /api/v1/playback/s1/queue/${id}`] = () => {
      if (!entries.some((e) => e.id === id))
        return { status: 409, body: { code: "conflict", message: "That's not in the queue any more." } };
      entries = entries.filter((e) => e.id !== id);
      return changed();
    };
    routes[`POST /api/v1/playback/s1/queue/${id}/move`] = (body) => {
      const { after } = body as { after: string | null };
      const entry = entries.find((e) => e.id === id);
      if (!entry) return { status: 409, body: { code: "conflict", message: "That's not in the queue any more." } };
      const rest = entries.filter((e) => e.id !== id);
      rest.splice(after === null ? 0 : rest.findIndex((e) => e.id === after) + 1, 0, entry);
      entries = rest;
      return changed();
    };
  }
  return {
    routes,
    get titles() {
      return entries.map((e) => e.title);
    },
    set entries(to: Entry[]) {
      entries = to;
    },
    get version() {
      return version;
    },
  };
}

function signedIn(more: Record<string, Handler> = {}, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "GET /api/v1/works/w9": () => ({ status: 200, body: tenet }),
    "POST /api/v1/play": () => ({ status: 200, body: decision }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    ...more,
  });
}

/** The view alone, on `server`'s queue, as the player's panel draws it. */
async function view(server: ReturnType<typeof queueServer>, onPlay = vi.fn(), say = vi.fn()) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  const sent = serve(server.routes);
  function Shown() {
    const queue = useQuery(queueQuery("s1")).data;
    return queue ? <QueueView queue={queue} id="pq" onPlay={onPlay} say={say} /> : null;
  }
  render(
    <QueryClientProvider client={client}>
      <Shown />
    </QueryClientProvider>,
  );
  await screen.findByRole("heading", { name: /Up next/ });
  sent.length = 0;
  return { sent, client, onPlay, say };
}

const rowNames = () =>
  [...document.querySelectorAll(".q-list:not(.is-source) .q-row strong")].map((n) => n.textContent);

test("a row is removed, and Undo puts it back where it was", async () => {
  const server = queueServer();
  const { sent } = await view(server);
  const user = userEvent.setup();
  expect(rowNames()).toEqual(["The Thing", "Alien", "Slow Horses"]);
  // Added on another device, it says so.
  expect(screen.getByText("Added on Kitchen TV")).toBeTruthy();

  await user.click(screen.getByRole("button", { name: "Remove Alien from the queue" }));
  await vi.waitFor(() => expect(rowNames()).toEqual(["The Thing", "Slow Horses"]));
  expect(screen.getByRole("status").textContent).toContain("Removed Alien.");
  // Focus goes to the row that took its place.
  expect(document.activeElement?.closest("[data-entry]")?.getAttribute("data-entry")).toBe("e3");

  await user.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["The Thing", "Alien", "Missiles"]));
  expect(sent.map((s) => s.route)).toEqual(["DELETE /api/v1/playback/s1/queue/e2", "POST /api/v1/playback/s1/queue"]);
  expect(sent[1]!.body).toEqual({ works: ["w3"], at: "last", place: { after: "e1", before: "e3" } });
  await vi.waitFor(() => expect(screen.queryByRole("button", { name: "Undo" })).toBeNull());
});

test("a change refused as the session switched and came back doesn't say the queue changed", async () => {
  const server = queueServer();
  server.routes["DELETE /api/v1/playback/s1/queue/e2"] = () => ({
    status: 409,
    body: { code: SWITCHED, message: "The server can't answer that now. Try again." },
  });
  await view(server);
  await userEvent.setup().click(screen.getByRole("button", { name: "Remove Alien from the queue" }));
  await vi.waitFor(() => expect(screen.getByRole("status").textContent).toContain("Try again."));
});

test("Move up and Move down put a row after the one before, and can't go past the ends", async () => {
  const server = queueServer();
  const { sent, say } = await view(server);
  const user = userEvent.setup();
  const up = screen.getByRole("button", { name: "Move The Thing up" });
  expect(up.getAttribute("aria-disabled")).toBe("true");
  await user.click(up);
  expect(sent).toHaveLength(0);
  expect(
    screen.getByRole("button", { name: "Move Slow Horses · S5 E4 · Missiles down" }).getAttribute("aria-disabled"),
  ).toBe("true");

  await user.click(screen.getByRole("button", { name: "Move The Thing down" }));
  await vi.waitFor(() => expect(rowNames()).toEqual(["Alien", "The Thing", "Slow Horses"]));
  expect(sent.at(-1)).toMatchObject({ route: "POST /api/v1/playback/s1/queue/e1/move", body: { after: "e2" } });
  expect(say).toHaveBeenCalledWith("Moved down.");
  // Focus stays on the button pressed, in the row's new place.
  expect(document.activeElement?.getAttribute("aria-label")).toBe("Move The Thing down");

  await user.click(screen.getByRole("button", { name: "Move Slow Horses · S5 E4 · Missiles up" }));
  await vi.waitFor(() => expect(rowNames()).toEqual(["Alien", "Slow Horses", "The Thing"]));
  expect(sent.at(-1)).toMatchObject({ route: "POST /api/v1/playback/s1/queue/e3/move", body: { after: "e2" } });
  expect(say).toHaveBeenCalledWith("Moved up.");
});

test("Shuffle and Clear say what they did, and Undo puts the order and the titles back", async () => {
  const server = queueServer();
  const { sent } = await view(server);
  const user = userEvent.setup();
  // The line is there before anything's said in it, so it's heard when something is.
  const said = screen.getByRole("status");
  expect(said.textContent).toBe("");
  await user.click(screen.getByRole("button", { name: "Shuffle" }));
  await vi.waitFor(() => expect(rowNames()).toEqual(["Slow Horses", "Alien", "The Thing"]));
  expect(screen.getByRole("status")).toBe(said);
  expect(said.textContent).toContain("Up next is shuffled.");
  await user.click(screen.getByRole("button", { name: "Undo" }));
  // The last move leaves the order as the one before it made it: it's waited for by itself.
  await vi.waitFor(() =>
    expect(
      sent
        .filter((s) => s.route.endsWith("/move"))
        .map((s) => [s.route.split("/").at(-2), (s.body as { after: string | null }).after]),
    ).toEqual([
      ["e1", null],
      ["e2", "e1"],
      ["e3", "e2"],
    ]),
  );
  expect(server.titles).toEqual(["The Thing", "Alien", "Missiles"]);
  await vi.waitFor(() => expect(rowNames()).toEqual(["The Thing", "Alien", "Slow Horses"]));

  await user.click(screen.getByRole("button", { name: "Clear" }));
  await vi.waitFor(() => expect(screen.getByText("Nothing's next")).toBeTruthy());
  expect(screen.getByRole("status").textContent).toContain("Up next is clear.");
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["The Thing", "Alien", "Missiles"]));
  expect(sent.at(-1)).toMatchObject({
    route: "POST /api/v1/playback/s1/queue",
    body: { works: ["w2", "w3", "w4"], at: "last" },
  });
});

test("Undo puts a list's titles back as the list's, and one added by hand too as both", async () => {
  const listed = (entry: Entry, id = entry.id) => ({ ...entry, id, from_list: true });
  const server = queueServer([listed(thing), alien, listed(missiles), listed(alien, "e4")]);
  const { sent } = await view(server);
  const user = userEvent.setup();
  const added = () => sent.filter((s) => s.route === "POST /api/v1/playback/s1/queue").map((s) => s.body);
  await user.click(screen.getByRole("button", { name: "Remove The Thing from the queue" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await vi.waitFor(() =>
    expect(added()).toEqual([
      { works: ["w2"], at: "last", from_list: [0], version: 1, place: { after: null, before: "e2" } },
    ]),
  );
  await vi.waitFor(() => expect(screen.queryByRole("button", { name: "Undo" })).toBeNull());

  server.entries = [listed(thing), alien, listed(missiles), listed(alien, "e4")];
  cleanup();
  const again = await view(server);
  const before = server.version;
  await user.click(screen.getByRole("button", { name: "Clear" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await vi.waitFor(() =>
    expect(again.sent.at(-1)).toMatchObject({
      route: "POST /api/v1/playback/s1/queue",
      body: { works: ["w2", "w3", "w4", "w3"], at: "last", from_list: [0, 2, 3], version: before },
    }),
  );
});

test("Undo once another list was played says the queue changed, and still puts back what was added by hand", async () => {
  // What the server answers when every title was a list's whose place another took.
  const late = { status: 409, body: { code: "conflict", message: "The queue changed meanwhile." } };
  const listed = Array.from({ length: 100 }, (_, n) => ({ ...thing, id: `l${n}`, from_list: true }));
  const server = queueServer([{ ...thing, from_list: true }, alien]);
  const add = server.routes["POST /api/v1/playback/s1/queue"]!;
  server.routes["POST /api/v1/playback/s1/queue"] = (body, url) =>
    (body as { from_list?: number[]; works: string[] }).from_list?.length === (body as { works: string[] }).works.length
      ? late
      : add(body, url);
  await view(server);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Remove The Thing from the queue" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("The queue changed on another device, so it's shown as it is now.")).toBeTruthy();
  expect(server.titles).toEqual(["Alien"]);

  // More than one request's worth: the first is refused, and what's in the second goes back.
  server.entries = [...listed, alien];
  cleanup();
  await view(server);
  await user.click(screen.getByRole("button", { name: "Clear" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["Alien"]));
  await vi.waitFor(() => expect(rowNames()).toEqual(["Alien"]));
  expect(screen.queryByText("The queue changed on another device, so it's shown as it is now.")).toBeNull();
});

test("a row gone on another device says the queue changed, and shows it as it is", async () => {
  const server = queueServer();
  const { sent } = await view(server);
  const user = userEvent.setup();
  server.entries = [thing, missiles];
  await user.click(screen.getByRole("button", { name: "Remove Alien from the queue" }));
  expect(await screen.findByText("The queue changed on another device, so it's shown as it is now.")).toBeTruthy();
  await vi.waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/playback/s1/queue")).toBe(true));
});

test("the queue held by an app is shown, not changed; an empty one says how it fills", async () => {
  const server = queueServer([thing], { held_by: "app" });
  await view(server);
  expect(screen.queryByRole("button", { name: /Remove/ })).toBeNull();
  expect(screen.queryByRole("button", { name: "Shuffle" })).toBeNull();
  expect(screen.queryByRole("button", { name: /Play now/ })).toBeNull();
  cleanup();

  await view(queueServer([]));
  expect(screen.getByText("Nothing's next")).toBeTruthy();
  expect(screen.getByText(/When Heat ends, playing stops\. To add a film or episode/)).toBeTruthy();
});

// ---- In the player ----

const reported = (sent: { route: string; body: unknown }[]) =>
  sent.filter((s) => s.route === "POST /api/v1/playback/s1/report").map((s) => s.body);
const plays = (sent: { route: string; body: unknown }[]) =>
  sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body as Record<string, unknown>);
const video = () => screen.getByLabelText("Video") as HTMLVideoElement;

test("the player's Queue says how many are next, opens with Q, and a row plays now in this one's place", async () => {
  const server = queueServer();
  const sent = signedIn(server.routes);
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const button = await screen.findByRole("button", { name: "Queue, 3 up next" });
  // The Next button names what's next.
  expect(screen.getByRole("button", { name: "Next: The Thing" })).toBeTruthy();

  await user.keyboard("q");
  const panel = screen.getByRole("complementary", { name: "Queue" });
  expect(button.getAttribute("aria-expanded")).toBe("true");
  expect(within(panel).getByText("Now playing")).toBeTruthy();
  expect(within(panel).getByRole("switch", { name: "Autoplay" }).getAttribute("aria-checked")).toBe("true");
  // Focus goes to Up next's first row; Escape closes it, back to Queue.
  expect(document.activeElement?.getAttribute("aria-label")).toBe("Play now: The Thing");
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("complementary", { name: "Queue" })).toBeNull();
  expect(document.activeElement).toBe(button);

  await user.click(button);
  await user.click(screen.getByRole("button", { name: "Play now: Alien" }));
  expect(at.current).toBe("/play/w3");
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(plays(sent)[1]).toMatchObject({ work: "w3", entry: "e2", replaces: "s1" });
  expect(plays(sent)[1]).not.toHaveProperty("autoplayed");
});

test("autoplay plays the next episode's download kept here when Bosh can't be reached, else streams it", async () => {
  // Kept here: the next title's download.
  seeHere([keptDownload({ work: "w2" })]);
  const server = queueServer([thing]);
  const next = { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false };
  onTestFinished(forgetCollecting);
  for (const answers of [false, true]) {
    const sent = signedIn({
      ...server.routes,
      "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }),
      ...(answers ? { "GET /api/v1/server": () => ({ status: 200, body: { version: "1", name: null } }) } : {}),
    });
    start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
    await vi.waitFor(() => expect(video().src).not.toBe(""));
    video().dispatchEvent(new Event("playing"));
    await screen.findByRole("region", { name: "The Thing" });
    video().dispatchEvent(new Event("ended"));
    await vi.waitFor(() => expect(at.visited).toContain(answers ? "/play/w2" : "/play/w2/downloaded"));
    if (answers) {
      await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
      expect(at.visited).not.toContain("/play/w2/downloaded");
    }
    cleanup();
  }
});

/** Heat played to its end, once `known` of what the page has been told, The Thing next: where autoplay went. */
async function playedOn(routes: Record<string, Handler>, known = (_client: QueryClient) => {}) {
  const server = queueServer([thing]);
  const next = { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false };
  onTestFinished(() => {
    forgetCollecting();
    forgetStored();
  });
  signedIn({
    ...server.routes,
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }),
    ...routes,
  });
  const { client } = start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  await screen.findByRole("region", { name: "The Thing" });
  await vi.waitFor(() => known(client));
  video().dispatchEvent(new Event("ended"));
  await vi.waitFor(() => expect(at.visited.some((path) => path.startsWith("/play/w2"))).toBe(true));
  return at.visited.find((path) => path.startsWith("/play/w2"));
}

test("autoplay plays the next's download kept here away from home, not asking Bosh first", async () => {
  storeKept(keptDownload({ work: "w2" }));
  seeHere([keptDownload({ work: "w2" })]);
  const askedAt: string[] = [];
  const to = await playedOn({
    "GET /api/v1/me": () => ({ status: 200, body: { ...me, server: { home: false } } }),
    "GET /api/v1/server": () => {
      askedAt.push(at.current);
      return { status: 200, body: { version: "1", name: null } };
    },
  });
  expect(to).toBe("/play/w2/downloaded");
  expect(askedAt).not.toContain("/play/w1");
});

test("autoplay's download starts from where the server says it got to elsewhere, asked before its turn", async () => {
  storeKept(keptDownload({ work: "w2", resumeMs: 1000 }));
  const place = { position_ms: 1_500_000, duration_ms: 6_000_000 };
  // Asked as it's named, half a minute before its turn: answered by then, which a busy computer's test must wait for.
  await playedOn(
    {
      "GET /api/v1/me": () => ({ status: 200, body: { ...me, server: { home: false } } }),
      "GET /api/v1/works/w2": () => ({ status: 200, body: { ...heat, id: "w2", title: "The Thing", resume: place } }),
    },
    (client) => expect(client.getQueryData(workQuery("w2").queryKey)).toBeTruthy(),
  );
  await vi.waitFor(() => expect(downloaded.opened.at(-1)).toMatchObject({ fromMs: 1_500_000 }));
});

test("autoplay's download doesn't go by what the server said of it before it was named", async () => {
  storeKept(keptDownload({ work: "w2", resumeMs: 1000 }));
  const before = { ...heat, id: "w2", title: "The Thing", watched: false, begins_in_turn: false };
  await playedOn(
    {
      "GET /api/v1/me": () => ({ status: 200, body: { ...me, server: { home: false } } }),
      "GET /api/v1/works/w2": () => ({ status: 404, body: { code: "not_found", message: "" } }),
    },
    (client) => void client.setQueryData(workQuery("w2").queryKey, before as never),
  );
  await vi.waitFor(() => expect(downloaded.opened.at(-1)).toEqual({ turn: { finished: false } }));
});

test("autoplay's download of an episode is told whether the one before it was of its show, and what the server says", async () => {
  storeKept(keptDownload({ work: "w4" }));
  const fourth = { ...missiles, id: "e4", show_id: "s", episode: 4 };
  const place = { position_ms: 1_500_000, duration_ms: 6_000_000 };
  for (const show of [{ id: "s", title: "Slow Horses", season: missiles.season, number: 3 }, undefined]) {
    const server = queueServer([fourth]);
    const next = { entry: fourth, from_source: false, autoplay: true, count_s: 10, still_watching: false };
    signedIn({
      ...server.routes,
      "GET /api/v1/me": () => ({ status: 200, body: { ...me, server: { home: false } } }),
      "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }),
      "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heat, show } }),
      "GET /api/v1/works/w4": () => ({
        status: 200,
        body: { ...heat, id: "w4", watched: true, begins_in_turn: false, resume: place },
      }),
    });
    onTestFinished(() => {
      forgetCollecting();
      forgetStored();
    });
    const { client } = start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
    await vi.waitFor(() => expect(video().src).not.toBe(""));
    video().dispatchEvent(new Event("playing"));
    await vi.waitFor(() => expect(client.getQueryData(workQuery("w4").queryKey)).toBeTruthy());
    video().dispatchEvent(new Event("ended"));
    await vi.waitFor(() =>
      expect(downloaded.opened.at(-1)).toEqual({
        fromMs: 1_500_000,
        turn: { finished: !!show, told: { watched: true, begins: false } },
      }),
    );
    cleanup();
  }
});

test("autoplay streams at home though the pages behind the player last found Bosh lost", async () => {
  storeKept(keptDownload({ work: "w2" }));
  onTestFinished(forgetPageVersion);
  noteLost(true);
  const to = await playedOn({ "GET /api/v1/server": () => ({ status: 200, body: { version: "1", name: null } }) });
  expect(to).toBe("/play/w2");
});

test("a player opened at its address knows what's kept here: autoplay plays it with Bosh out of reach", async () => {
  // In the browser's storage, and read by no page yet.
  storeKept(keptDownload({ work: "w2" }));
  expect(await playedOn({})).toBe("/play/w2/downloaded");
});

/** Heat small over a page, with The Thing next: what was asked of the server. */
async function smallOver(path: string) {
  const server = queueServer([thing]);
  const next = { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false };
  const sent = signedIn({
    ...server.routes,
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }),
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  await screen.findByRole("region", { name: "The Thing" });
  act(() => at.navigate(path));
  return sent;
}

test("Autoplay's next plays small over an editor with unsaved changes, which stay; opened whole, it asks", async () => {
  const sent = await smallOver("/playlists/new");
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Name"), "Picks");
  // Asked before Heat ended, and answered after: what plays then is what opens.
  await user.click(screen.getByRole("button", { name: "Open the player" }));
  const question = await screen.findByRole("dialog", { name: "Leave without saving?" });
  video().dispatchEvent(new Event("ended"));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(plays(sent)[1]).toMatchObject({ work: "w2", entry: "e1", replaces: "s1", autoplayed: true });
  expect(at.current).toBe("/playlists/new");
  expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Picks");
  await user.click(within(question).getByRole("button", { name: "Leave without saving" }));
  await vi.waitFor(() => expect(at.current).toBe("/play/w2"));
  expect(at.visited.filter((path) => path.startsWith("/play/"))).toEqual(["/play/w1", "/play/w2"]);
});

test("the system's Next, asked over an editor as Autoplay moves on by itself, opens what plays then", async () => {
  const handlers = new Map<string, (() => void) | null>();
  const session = { setActionHandler: (name: string, act: (() => void) | null) => handlers.set(name, act) };
  vi.stubGlobal("navigator", { ...navigator, mediaSession: session });
  const sent = await smallOver("/playlists/new");
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Name"), "Picks");
  act(() => handlers.get("nexttrack")?.());
  await screen.findByRole("dialog", { name: "Leave without saving?" });
  video().dispatchEvent(new Event("ended"));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  await user.click(screen.getByRole("button", { name: "Leave without saving" }));
  await vi.waitFor(() => expect(at.current).toBe("/play/w2"));
  // The Thing plays on: it isn't started again.
  await act(async () => {});
  expect(plays(sent)).toHaveLength(2);
});

test("the system's Next, asked over an editor as the player is closed, opens what was next", async () => {
  const handlers = new Map<string, (() => void) | null>();
  const session = { setActionHandler: (name: string, act: (() => void) | null) => handlers.set(name, act) };
  vi.stubGlobal("navigator", { ...navigator, mediaSession: session });
  await smallOver("/playlists/new");
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Name"), "Picks");
  act(() => handlers.get("nexttrack")?.());
  await screen.findByRole("dialog", { name: "Leave without saving?" });
  act(() => closePlayer());
  await user.click(screen.getByRole("button", { name: "Leave without saving" }));
  await vi.waitFor(() => expect(at.current).toBe("/play/w2"));
});

test("Autoplay's next, small over an editor, keeps the focus the small player had, and asks nothing", async () => {
  const sent = await smallOver("/playlists/new");
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Name"), "Picks");
  const open = screen.getByRole("button", { name: "Open the player" });
  act(() => open.focus());
  video().dispatchEvent(new Event("ended"));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  await vi.waitFor(() => expect(open.isConnected).toBe(false));
  await vi.waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Open the player:\s*The Thing/ })),
  );
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(at.current).toBe("/playlists/new");
});

test("Autoplay's next, small over an editor with nothing to save, opens as ever", async () => {
  await smallOver("/playlists/new");
  await screen.findByLabelText("Name");
  video().dispatchEvent(new Event("ended"));
  await vi.waitFor(() => expect(at.current).toBe("/play/w2"));
});

test("Up next counts at the end and plays on by itself; Autoplay off waits; Still watching? asks", async () => {
  const server = queueServer([thing]);
  let next: Record<string, unknown> = {
    entry: thing,
    from_source: false,
    autoplay: true,
    count_s: 10,
    still_watching: false,
  };
  const sent = signedIn({
    ...server.routes,
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }),
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  const card = await screen.findByRole("region", { name: "The Thing" });
  // jsdom's video is paused, so the count waits.
  expect(within(card).getByText("In your queue · paused")).toBeTruthy();
  expect(within(card).getByRole("button", { name: "Play now" })).toBeTruthy();
  // A report says whether someone touched the player since the last.
  expect(reported(sent)[0]).toMatchObject({ state: "playing" });

  // Played to its end while counting: what's next plays, as autoplayed.
  video().dispatchEvent(new Event("ended"));
  await vi.waitFor(() => expect(at.current).toBe("/play/w2"));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(plays(sent)[1]).toMatchObject({ work: "w2", entry: "e1", replaces: "s1", autoplayed: true });
  cleanup();

  // The server's still-watching check: asks, doesn't count, and Keep watching plays on.
  next = { ...next, still_watching: true };
  const again = signedIn({
    ...server.routes,
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }),
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  const asking = await screen.findByRole("region", { name: "Still watching?" });
  expect(within(asking).getByText("Next: The Thing")).toBeTruthy();
  await userEvent.setup().click(within(asking).getByRole("button", { name: "Keep watching" }));
  await vi.waitFor(() => expect(plays(again)).toHaveLength(2));
  expect(plays(again)[1]).toMatchObject({ work: "w2", entry: "e1" });
  expect(plays(again)[1]).not.toHaveProperty("autoplayed");
  cleanup();

  // Autoplay off: the card waits, without a count, until Play.
  next = { ...next, still_watching: false };
  signedIn(
    { ...server.routes, "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }) },
    { ...me, profile: { ...me.profile, playing: { autoplay: false } } },
  );
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  const waiting = await screen.findByRole("region", { name: "The Thing" });
  expect(within(waiting).getByText("In your queue. Autoplay is off.")).toBeTruthy();
  expect(within(waiting).getByRole("button", { name: "Not now" })).toBeTruthy();
  video().dispatchEvent(new Event("ended"));
  const playNext = await screen.findByRole("button", { name: "Play The Thing" });
  expect(at.current).toBe("/play/w1");
  // Played from the end's card, the next one starts, and the ended player doesn't close it.
  await userEvent.setup().click(playNext);
  await vi.waitFor(() => expect(screen.getByLabelText("Video")).toBeTruthy());
  expect(at.current).toBe("/play/w2");
});

test("a queue kept from earlier is said once, with Show it and Clear it", async () => {
  const server = queueServer([thing, alien]);
  const sent = signedIn({
    ...server.routes,
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, queue_kept: 2 } }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const kept = await screen.findByText("Your queue from earlier is still here: 2 up next.");
  await user.click(within(kept.closest(".p-kept") as HTMLElement).getByRole("button", { name: "Show it" }));
  expect(screen.getByRole("complementary", { name: "Queue" })).toBeTruthy();
  expect(screen.queryByText("Your queue from earlier is still here: 2 up next.")).toBeNull();
  cleanup();

  const again = signedIn({
    ...server.routes,
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, queue_kept: 2 } }),
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const said = await screen.findByText("Your queue from earlier is still here: 2 up next.");
  await user.click(within(said.closest(".p-kept") as HTMLElement).getByRole("button", { name: "Clear it" }));
  await vi.waitFor(() => expect(again.some((s) => s.route === "DELETE /api/v1/playback/s1/queue")).toBe(true));
  expect(await screen.findByText("Cleared 2 from the queue.")).toBeTruthy();
  expect(sent.some((s) => s.route === "DELETE /api/v1/playback/s1/queue")).toBe(false);
});

// ---- A title's More ----

const laptop = {
  id: "t-laptop",
  name: "Kitchen TV",
  kind: "player",
  can: ["play", "pause", "seek", "tracks", "stop", "volume"],
  device: "another-device",
  reachable: true,
  state: { playing: "playing", work: "w1", title: "Heat", position_ms: 61_000, duration_ms: 6_000_000 },
  queue: { session: "s1", version: 1, count: 3, first: thing },
};

async function connected(sockets: FakeSocket[], targets: unknown[] = []): Promise<FakeSocket> {
  await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  socket.accept();
  socket.say({
    type: "targets",
    targets: [
      ...targets,
      { ...laptop, id: "t-self", name: "This one", device: undefined, queue: undefined, state: { playing: "idle" } },
    ],
  });
  socket.say({ type: "announced", id: "t-self" });
  return socket;
}

test("a film's More offers Play next and Add to queue while something plays here, saying where, with Undo", async () => {
  const server = queueServer();
  const sent = signedIn(server.routes);
  const user = userEvent.setup();
  // Nothing plays: Play is the same thing, so they aren't offered.
  start("/works/w9");
  await user.click(await screen.findByRole("button", { name: "More" }));
  expect(screen.queryByRole("button", { name: /Play next/ })).toBeNull();
  cleanup();

  noteSession("s1");
  start("/works/w9");
  await user.click(await screen.findByRole("button", { name: "More" }));
  const more = screen.getByRole("dialog", { name: "More for Tenet" });
  // Offered at once, and what they come after is named once the queue's read.
  expect(await within(more).findByRole("button", { name: /Play next.*After Heat here/ })).toBeTruthy();
  expect(within(more).getByRole("button", { name: /Add to queue/ }).textContent).toContain("After 3 more here");

  await user.click(within(more).getByRole("button", { name: /Play next/ }));
  await vi.waitFor(() => expect(server.titles[0]).toBe("w9"));
  expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/queue")?.body).toEqual({ works: ["w9"], at: "next" });
  expect(await screen.findByText("w9 plays next here.")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/playback/s1/queue/e100")).toBe(true));
  expect(await screen.findByText("Taken out of the queue.")).toBeTruthy();
});

test("Play next follows Play to the device it goes to, and the cast menu says what's next there", async () => {
  const server = queueServer();
  const sockets = remoteSockets();
  signedIn(server.routes);
  const user = userEvent.setup();
  start("/works/w9");
  const socket = await connected(sockets, [laptop]);
  await screen.findByRole("heading", { name: "Tenet" });

  // Choosing the TV: More now adds to its queue, and says so.
  await user.click(screen.getByRole("button", { name: "Casting and remote control" }));
  const menu = screen.getByRole("dialog", { name: "Casting and remote control" });
  await user.click(within(menu).getByRole("button", { name: /Kitchen TV/ }));
  const line = within(menu).getByRole("button", { name: /Queue on Kitchen TV/ });
  expect(line.textContent).toMatch(/Next: The Thing.*2 more/);

  // Its queue opens in the menu, Back to Casting.
  await user.click(line);
  expect(within(menu).getByRole("heading", { name: "Queue on Kitchen TV" })).toBeTruthy();
  await vi.waitFor(() =>
    expect(within(menu).getByRole("button", { name: "Remove Alien from the queue" })).toBeTruthy(),
  );
  // Rows on another device aren't played from here.
  expect(within(menu).queryByRole("button", { name: /Play now/ })).toBeNull();
  await user.click(within(menu).getByRole("button", { name: "Back to Casting" }));
  await user.keyboard("{Escape}");

  await user.click(screen.getByRole("button", { name: "More" }));
  const more = screen.getByRole("dialog", { name: "More for Tenet" });
  expect((await within(more).findByRole("button", { name: /Play next/ })).textContent).toContain(
    "After Heat on Kitchen TV",
  );
  expect(within(more).getByRole("button", { name: /Add to queue/ }).textContent).toContain(
    "After 3 more on Kitchen TV",
  );
  await user.keyboard("{Escape}");

  // The TV stops: they go.
  socket.say({ type: "target", target: { ...laptop, state: { playing: "idle" }, queue: undefined } });
  await user.click(screen.getByRole("button", { name: "More" }));
  expect(
    within(screen.getByRole("dialog", { name: "More for Tenet" })).queryByRole("button", { name: /Play next/ }),
  ).toBeNull();
});

// ---- Account and Activity ----

test("Account → Profile → Playing sets Autoplay for the profile", async () => {
  let profile = { ...me.profile, playing: { autoplay: true } };
  const sent = signedIn({
    "GET /api/v1/profiles/p": () => ({ status: 200, body: profile }),
    "PATCH /api/v1/profiles/p": (body) => {
      profile = { ...profile, ...(body as typeof profile) };
      return { status: 200, body: profile };
    },
  });
  const user = userEvent.setup();
  start("/account/profile");
  const autoplay = await screen.findByRole("switch", { name: "Autoplay" });
  expect(autoplay.getAttribute("aria-checked")).toBe("true");
  await user.click(autoplay);
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/profiles/p")?.body).toEqual({ playing: { autoplay: false } }),
  );
  expect(await screen.findByText(/Off: when one ends, the next waits for you/)).toBeTruthy();
});

test("a report answered without what's next keeps Up next near the end, and drops it once it's further back", async () => {
  const server = queueServer([thing]);
  let answer: Record<string, unknown> = {
    next: { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false },
  };
  let length = 20_000;
  let reports = 0;
  signedIn({
    ...server.routes,
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, duration_ms: length } }),
    "POST /api/v1/playback/s1/report": () => {
      reports += 1;
      return { status: 200, body: answer };
    },
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  await screen.findByRole("region", { name: "The Thing" });
  // An answer without it stands in for one too soon after the last: the card stays.
  answer = {};
  const before = reports;
  video().dispatchEvent(new Event("pause"));
  await vi.waitFor(() => expect(reports).toBe(before + 1));
  await act(async () => {});
  expect(screen.getByRole("region", { name: "The Thing" })).toBeTruthy();
  cleanup();

  // Far from the end (a seek back), a report without it takes it away.
  length = 6_000_000;
  answer = { next: { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false } };
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  await screen.findByRole("region", { name: "The Thing" });
  answer = {};
  video().dispatchEvent(new Event("pause"));
  await vi.waitFor(() => expect(screen.queryByRole("region", { name: "The Thing" })).toBeNull());
});

test("Up next named at the credits is kept there, well before the last 30 seconds", async () => {
  const server = queueServer([thing]);
  let answer: Record<string, unknown> = {
    next: { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false },
  };
  let reports = 0;
  signedIn({
    ...server.routes,
    "POST /api/v1/play": () => ({
      status: 200,
      body: {
        ...decision,
        start_ms: 5_200_000,
        markers: [{ kind: "credits", start_ms: 5_000_000, end_ms: 5_900_000 }],
        chapters: [],
      },
    }),
    "POST /api/v1/playback/s1/report": () => {
      reports += 1;
      return { status: 200, body: answer };
    },
  });
  start("/play/w1", { state: { title: "Heat" } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("loadedmetadata"));
  video().dispatchEvent(new Event("playing"));
  await screen.findByRole("region", { name: "The Thing" });
  // Past the credits, 13 minutes from the end: an answer without it keeps the card.
  answer = {};
  const before = reports;
  video().dispatchEvent(new Event("pause"));
  await vi.waitFor(() => expect(reports).toBe(before + 1));
  await act(async () => {});
  expect(screen.getByRole("region", { name: "The Thing" })).toBeTruthy();
});

test("Undo after Clear that the server refuses keeps Undo, to try again", async () => {
  const server = queueServer();
  let refuse = true;
  const add = server.routes["POST /api/v1/playback/s1/queue"]!;
  server.routes["POST /api/v1/playback/s1/queue"] = (body, url) =>
    refuse
      ? { status: 429, body: { code: "too_many_requests", message: "Too many changes at once." } }
      : add(body, url);
  await view(server);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Clear" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Too many changes at once.")).toBeTruthy();
  refuse = false;
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["The Thing", "Alien", "Missiles"]));
});

test("Undo of a title taken out of a queue filled since keeps Undo", async () => {
  const server = queueServer();
  const add = server.routes["POST /api/v1/playback/s1/queue"]!;
  let full = true;
  server.routes["POST /api/v1/playback/s1/queue"] = (body, url) =>
    full
      ? { status: 409, body: { code: "queue_full", message: "The queue holds at most 500 titles." } }
      : add(body, url);
  await view(server);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Remove Alien from the queue" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("The queue holds at most 500 titles.")).toBeTruthy();
  full = false;
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["The Thing", "Alien", "Missiles"]));
});

test("Undo of a removed title is one step: it's back where it was, or not at all and Undo stays", async () => {
  const server = queueServer();
  const add = server.routes["POST /api/v1/playback/s1/queue"]!;
  let refuse = false;
  const refused = {
    status: 503,
    body: {
      code: "unavailable",
      message: "This profile's limits can't be read.",
      details: { why: "limits_unreadable" },
    },
  };
  server.routes["POST /api/v1/playback/s1/queue"] = (body, url) => (refuse ? refused : add(body, url));
  // Each change after the title is added back is refused.
  for (const id of ["e100", "e101"]) server.routes[`POST /api/v1/playback/s1/queue/${id}/move`] = () => refused;
  await view(server);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Remove The Thing from the queue" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["The Thing", "Alien", "Missiles"]));

  await user.click(screen.getByRole("button", { name: "Remove Alien from the queue" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["The Thing", "Missiles"]));
  refuse = true;
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("This profile's limits can't be read.")).toBeTruthy();
  expect(server.titles).toEqual(["The Thing", "Missiles"]);
  refuse = false;
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toEqual(["The Thing", "Alien", "Missiles"]));
});

test("Undo after Clear of a queue filled since keeps Undo for what had no room", async () => {
  const many = Array.from({ length: 150 }, (_, n) => ({ ...thing, id: `h${n}` }));
  const server = queueServer(many);
  const add = server.routes["POST /api/v1/playback/s1/queue"]!;
  server.routes["POST /api/v1/playback/s1/queue"] = (body, url) =>
    server.titles.length >= 100
      ? { status: 409, body: { code: "queue_full", message: "The queue holds at most 500 titles." } }
      : add(body, url);
  await view(server);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Clear" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("The queue holds at most 500 titles.")).toBeTruthy();
  server.entries = [];
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await vi.waitFor(() => expect(server.titles).toHaveLength(50));
});

test("Up next follows the queue: what's first now takes the card's place, and nothing next takes it away", async () => {
  const server = queueServer([thing, alien]);
  signedIn({
    ...server.routes,
    "POST /api/v1/playback/s1/report": () => ({
      status: 200,
      body: { next: { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false } },
    }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  await screen.findByRole("region", { name: "The Thing" });
  await user.click(await screen.findByRole("button", { name: "Queue, 2 up next" }));
  await user.click(screen.getByRole("button", { name: "Remove The Thing from the queue" }));
  expect(await screen.findByRole("region", { name: "Alien" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Remove Alien from the queue" }));
  await vi.waitFor(() => expect(screen.queryByRole("region", { name: "Alien" })).toBeNull());
});

test("in the queue, each name written right to left has its own direction, and the words between keep their order", async () => {
  const film: Entry = { ...thing, title: HEBREW };
  const episode: Entry = {
    ...missiles,
    title: HEBREW,
    show: ARABIC,
    added_by: { profile: "p", device: HEBREW },
  };
  await view(queueServer([film, episode], { now: { ...nowHeat, title: ARABIC } }));
  const queue = document.body;
  expect(queue.textContent).toContain(`S5 E4 · ${HEBREW}`);
  expect(leftToRight(queue)).toEqual([]);
});

test("the cast menu's Next names a title written right to left in its own direction", async () => {
  const server = queueServer([{ ...thing, title: HEBREW }, alien]);
  const sockets = remoteSockets();
  signedIn(server.routes);
  start("/works/w9");
  await connected(sockets, [{ ...laptop, name: ARABIC }]);
  await userEvent.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  const menu = screen.getByRole("dialog", { name: "Casting and remote control" });
  await userEvent.click(within(menu).getByRole("button", { name: new RegExp(ARABIC) }));
  const line = within(menu).getByRole("button", { name: new RegExp(`Queue on ${ARABIC}`) });
  await vi.waitFor(() => expect(line.textContent).toMatch(new RegExp(`Next: ${HEBREW}.*1 more`)));
  expect(leftToRight(menu)).toEqual([]);
  await userEvent.click(line);
  await vi.waitFor(() =>
    expect(within(menu).getByRole("heading", { level: 2 }).textContent).toBe(`Queue on ${ARABIC}`),
  );
  expect(leftToRight(menu)).toEqual([]);
});
