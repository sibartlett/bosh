// The player and Play with no connection (specs/web.md#the-player,
// #when-things-go-wrong): opened at its own address, the player says the
// server can't be reached rather than wait, and plays a download kept here;
// and Try again on a title that can't play says the same.
import { onlineManager } from "@tanstack/react-query";
import { act, cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetCollecting } from "../downloads/collector";
import { forgetStored, keptDownload, storeKept } from "../downloads/testing";
import { ok } from "../forms/testing";
import { noteLost } from "../shell/serverReach";
import { at, me, noConnection, serve, settled, start, type Answer, type Route, UNREACHABLE, noFacts } from "../testing";
import { noteListening, streaming } from "./testing";

// What's kept here: IndexedDB and the private storage, stood in for (downloads/testing.ts).
vi.mock("../downloads/kept", async (actual) =>
  (await import("../downloads/testing")).keptInMemory(await actual<typeof import("../downloads/kept")>()),
);

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.player(), import("../downloads/OfflinePlayer")]);

beforeEach(() => {
  localStorage.clear();
  noteListening();
});
afterEach(() => {
  cleanup();
  forgetStored();
  forgetCollecting();
  noteLost(false);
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
  copies: [{ id: "c1", available: true, audio_tracks: [], subtitle_tracks: [], audio: null, subtitles: null }],
  resume: null as { position_ms: number; duration_ms: number } | null,
  ...noFacts,
};
const decision = {
  session: "s1",
  copy: "c1",
  method: "direct",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 0,
  duration_ms: 6_000_000,
  audio: null,
  quality: { chosen: "auto", playing: "original", offered: [], server_choice: "original" },
  adaptive: false,
  original_only: false,
  reasons: [],
  subtitles: null,
  subtitle_tracks: [],
  parts: [],
};

function server(work: Route, more: Record<string, Route> = {}) {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/server/setup": () => ({
      status: 200,
      body: { at: "playback", done: [], skipped: [], finished: true },
    }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/works/w1": work,
    "POST /api/v1/play": () => ({ status: 200, body: decision }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    ...more,
  });
  const asked = (route: string) => sent.filter((s) => s.route === route);
  return {
    plays: () => asked("POST /api/v1/play").map((s) => s.body),
    reads: () => asked("GET /api/v1/works/w1").length,
  };
}

describe("the player opened at its own address with no connection", () => {
  /** At Home, with everything it asks for answered. */
  async function home() {
    const { client } = start("/");
    await screen.findByRole("button", { name: /user menu/i });
    await settled(client);
    return client;
  }
  /** At Home, then at the player's address once the connection has gone, as Back or a link of its own leads there. */
  async function open() {
    const client = await home();
    const { back } = noConnection(client);
    act(() => at.navigate("/play/w1"));
    return { client, back };
  }
  const card = async () => within(await screen.findByRole("alert"));

  test("says so on its card at once; Try again, still with none, says it again, and once there's one asks where to start", async () => {
    const answers = server(ok({ ...heat, resume: { position_ms: 3_734_000, duration_ms: 6_000_000 } }));
    const { client, back } = await open();
    expect((await card()).getByText(UNREACHABLE)).toBeTruthy();
    expect((await card()).getByRole("heading", { name: "This can't play now" })).toBeTruthy();
    const said = screen.getByRole("alert");
    await userEvent.click((await card()).getByRole("button", { name: "Try again" }));
    // Said afresh, so it's read out again.
    await vi.waitFor(() => expect(screen.getByRole("alert")).not.toBe(said));
    expect((await card()).getByText(UNREACHABLE)).toBeTruthy();
    await back();
    // The connection back, nothing goes on without a press.
    await settled(client);
    expect((await card()).getByText(UNREACHABLE)).toBeTruthy();
    expect(answers.plays()).toEqual([]);
    await userEvent.click((await card()).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Resume Heat?" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Resume from 1:02:14" }));
    await streaming();
    expect(answers.plays()).toEqual([expect.objectContaining({ start_ms: 3_734_000 })]);
  });

  test("back, then gone again before Try again: it says so again, not going by what was read meanwhile", async () => {
    const answers = server(ok({ ...heat, resume: { position_ms: 60_000, duration_ms: 6_000_000 } }));
    const { client, back } = await open();
    const again = (await card()).getByRole("button", { name: "Try again" });
    await back();
    await settled(client);
    expect(answers.reads()).toBe(1);
    noConnection(client);
    const said = screen.getByRole("alert");
    await userEvent.click(again);
    await vi.waitFor(() => expect(screen.getByRole("alert")).not.toBe(said));
    expect((await card()).getByText(UNREACHABLE)).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Resume Heat?" })).toBeNull();
  });

  test("with nothing to resume, Try again plays it once there's a connection, by its title", async () => {
    const answers = server(ok(heat));
    const { back } = await open();
    const again = (await card()).getByRole("button", { name: "Try again" });
    await back();
    await userEvent.click(again);
    await streaming();
    expect(answers.plays()).toHaveLength(1);
    expect(screen.getByRole("heading", { name: "Heat" })).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  test("a download of it kept here plays, from the later place the page had for it", async () => {
    storeKept(keptDownload());
    const answers = server(ok({ ...heat, resume: { position_ms: 60_000, duration_ms: 6_000_000 } }));
    const { client } = start("/works/w1");
    await screen.findByRole("heading", { name: "Heat" });
    await settled(client);
    noConnection(client);
    act(() => at.navigate("/play/w1"));
    await vi.waitFor(() => expect(at.current).toBe("/play/w1/downloaded"));
    expect(at.state).toMatchObject({ fromMs: 60_000 });
    expect(screen.queryByText(UNREACHABLE)).toBeNull();
    expect(answers.plays()).toEqual([]);
  });

  test.each([
    ["says so, and Try again finds out where to start once it's back", false],
    ["plays a download of it kept here", true],
  ])("with the server stopped, %s", async (_, kept) => {
    if (kept) storeKept(keptDownload());
    let stopped = false;
    const answers = server(() => {
      if (stopped) throw new TypeError("Failed to fetch");
      return { status: 200, body: { ...heat, resume: { position_ms: 60_000, duration_ms: 6_000_000 } } };
    });
    await home();
    stopped = true;
    act(() => at.navigate("/play/w1"));
    if (kept) return vi.waitFor(() => expect(at.current).toBe("/play/w1/downloaded"));
    expect((await card()).getByText(UNREACHABLE)).toBeTruthy();
    stopped = false;
    await userEvent.click((await card()).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Resume Heat?" })).toBeTruthy();
    expect(answers.plays()).toEqual([]);
  });

  test("the browser offline with the server on this computer, it asks and plays as ever", async () => {
    const answers = server(ok(heat));
    await home();
    onTestFinished(() => onlineManager.setOnline(true));
    act(() => onlineManager.setOnline(false));
    act(() => at.navigate("/play/w1"));
    await streaming();
    expect(answers.plays()).toHaveLength(1);
  });

  test("a refusal found with the browser offline is the server's to word", async () => {
    server(() => ({ status: 404, body: { code: "not_found", message: "There's nothing here." } }), {
      "POST /api/v1/play": () => ({ status: 404, body: { code: "not_found", message: "There's nothing here." } }),
    });
    await home();
    onTestFinished(() => onlineManager.setOnline(true));
    act(() => onlineManager.setOnline(false));
    act(() => at.navigate("/play/w1"));
    expect(await screen.findByRole("heading", { name: "Nothing here" })).toBeTruthy();
  });
});

describe("Try again on a title that can't play", () => {
  const away = { ...heat, available: false, copies: heat.copies.map((c) => ({ ...c, available: false })) };
  const STILL = "Still can't play: the folder is still out of reach.";

  test("with no connection, says the server is out of reach; with one, asks, and says how it is", async () => {
    let now: typeof heat = away;
    const answers = server(() => ({ status: 200, body: now }));
    const { client } = start("/works/w1");
    await screen.findByText("Can't play right now.");
    await settled(client);
    const { back } = noConnection(client);
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
    expect(screen.queryByText(STILL)).toBeNull();
    await back();
    const before = answers.reads();
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(STILL)).toBeTruthy();
    expect(screen.queryByText(UNREACHABLE)).toBeNull();
    expect(answers.reads()).toBe(before + 1);
    now = heat;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    await vi.waitFor(() => expect(screen.queryByText("Can't play right now.")).toBeNull());
  });

  test("with the server stopped, says so at once", async () => {
    let stopped = false;
    server(() => {
      if (stopped) throw new TypeError("Failed to fetch");
      return { status: 200, body: away };
    });
    const { client } = start("/works/w1");
    await screen.findByText("Can't play right now.");
    await settled(client);
    stopped = true;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
    expect(screen.queryByText(STILL)).toBeNull();
  });

  test("gone meanwhile, the page says so; refused, the refusal's words are said, not the folder's", async () => {
    let now: Answer = { status: 200, body: away };
    server(() => now);
    const { client } = start("/works/w1");
    await screen.findByText("Can't play right now.");
    await settled(client);
    now = { status: 403, body: { code: "forbidden", message: "Not here." } };
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    await vi.waitFor(() => expect(screen.getAllByRole("status").map((el) => el.textContent)).toContain("Not here."));
    expect(screen.queryByText(STILL)).toBeNull();
    now = { status: 404, body: { code: "not_found", message: "There's nothing here." } };
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Nothing here" })).toBeTruthy();
    expect(screen.queryByText("Can't play right now.")).toBeNull();
  });
});
