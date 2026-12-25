// What starts playing by itself over a dialog with changes not saved
// (specs/web.md#dialogs-that-edit): Autoplay's next title, Play from another
// device and the system's Next play in the small player, and the dialog
// stays as it is. One open over Live TV's player stays over what plays next.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { at, me, playsStreams, remoteSockets, serve, start, type FakeSocket, type Route } from "../testing";
import { held } from "../forms/testing";
import { closeLive, closePlayer, forgetSession } from "./store";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.live(), pages.player(), import("../live/player/LivePlayer")]);

vi.mock("hls.js", () => ({
  default: class {
    static Events = { ERROR: "hlsError" };
    on() {}
    loadSource() {}
    attachMedia() {}
    destroy() {}
  },
}));

// Live TV's picture: jsdom plays nothing, so the readers are stood in for.
vi.mock("../live/player/stream", async (original) => {
  const real = await original<typeof import("../live/player/stream")>();
  const stream = () => ({ close: vi.fn(), behind: () => 0, seekBehind: vi.fn() });
  return { ...real, playTs: vi.fn(stream), playHls: vi.fn(stream) };
});

const HOUR = 3_600_000;
const film = (id: string, title: string) => ({
  id,
  kind: "movie",
  title,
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
      audio_tracks: [{ id: 1, codec: "aac", language: "eng", channels: 2, default: true }],
      subtitle_tracks: [],
      subtitles: null,
    },
  ],
});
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
const thing = { id: "e1", work: "w2", kind: "film", title: "The Thing", duration_ms: 6_540_000 };
const queue = {
  session: "s1",
  version: 1,
  kind: "video",
  now: { id: "e0", work: "w1", kind: "film", title: "Heat", duration_ms: 6_000_000 },
  next: [thing],
  held_by: "server",
  autoplay: true,
};

const channel = {
  id: "ch101",
  name: "Seven",
  number: "101",
  logo: false,
  offline: false,
  favorite: false,
  group: "g1",
  quality: "hd",
};
const news = {
  title: "News",
  start: Date.now() - HOUR / 6,
  stop: Date.now() + HOUR,
  categories: [],
  movie: false,
  live: true,
  new: false,
};
const rule = {
  id: "r1",
  profile: "p",
  profile_name: "Sam",
  library: "lib-tv",
  kind: "series",
  title: "Silo",
  channel: null,
  channel_name: "Seven",
  padding_before: 0,
  padding_after: 0,
  keep: "all",
  keep_latest: null,
  priority: "normal",
  created: 0,
  next: null,
};
const live = { session: "l1", channel: { id: "ch101", name: "Seven", number: "101" }, delivery: "hls" };
const liveState = { ...live, state: "playing", behind_ms: 0, held_ms: 0, failing_over: false, connected: true };

function signedIn(more: Record<string, Route> = {}) {
  const next = { entry: thing, from_source: false, autoplay: true, count_s: 10, still_watching: false };
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: "lib-tv", name: "TV Shows", kind: "shows", hidden: false }] },
    }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: film("w1", "Heat") }),
    "GET /api/v1/works/w2": () => ({ status: 200, body: film("w2", "The Thing") }),
    "POST /api/v1/play": () => ({ status: 200, body: decision }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { next } }),
    "GET /api/v1/playback/s1/queue": () => ({ status: 200, body: queue }),
    "GET /api/v1/live/groups": () => ({
      status: 200,
      body: { favorites: 0, recent: 0, items: [{ id: "g1", name: "News", channels: 1, pinned: false, region: null }] },
    }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: [], pinned: false },
    }),
    "GET /api/v1/live/guide": () => ({
      status: 200,
      body: { rows: [{ channel, programs: [news] }], total: 1, next: null },
    }),
    "GET /api/v1/live/channels": () => ({ status: 200, body: { items: [channel], total: 1 } }),
    "GET /api/v1/live/channels/ch101": () => ({ status: 200, body: channel }),
    "GET /api/v1/live/channels/place": () => ({ status: 200, body: { place: 0 } }),
    "POST /api/v1/live/channels/ch101/watch": () => ({
      status: 200,
      body: { ...live, hls: "/api/v1/live/sessions/l1/index.m3u8", state: { ...liveState, now: news } },
    }),
    "POST /api/v1/live/sessions/l1/report": () => ({ status: 200, body: { ...liveState, now: news } }),
    "DELETE /api/v1/live/sessions/l1": () => ({ status: 204 }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/recordings": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [rule] } }),
    "PATCH /api/v1/live/rules/r1": (body) => ({ status: 200, body: { ...rule, ...(body as object) } }),
    "POST /api/v1/live/rules": () => ({ status: 201, body: { ...rule, id: "r2", title: "News" } }),
    ...more,
  });
}

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal("scrollTo", vi.fn());
  playsStreams();
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.resolve());
});

afterEach(() => {
  act(() => {
    closeLive();
    closePlayer();
  });
  cleanup();
  forgetSession("s1");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const plays = (sent: { route: string; body: unknown }[]) =>
  sent.filter((s) => s.route === "POST /api/v1/play").map((s) => (s.body as { work: string }).work);
const video = () => screen.getByLabelText("Video") as HTMLVideoElement;

async function connected(sockets: FakeSocket[]) {
  await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  act(() => {
    socket.accept();
    socket.say({ type: "targets", targets: [] });
    socket.say({ type: "announced", id: "t-self" });
  });
  return socket;
}

/** Another device plays Heat here. */
const playHere = (socket: FakeSocket) =>
  act(() => socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0 } }));

/** Opens the rule on the rules' page, and gives it High priority. */
async function changedRule() {
  await userEvent.click(await screen.findByRole("button", { name: /^Silo/ }));
  const editor = await screen.findByRole("dialog", { name: "Recording rule" });
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  return editor;
}

const high = (editor: HTMLElement) => (within(editor).getByRole("radio", { name: "High" }) as HTMLInputElement).checked;

/** Heat, small over the rules' page, with The Thing next. */
async function smallOverRules(sent: { route: string; body: unknown }[]) {
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  video().dispatchEvent(new Event("playing"));
  await screen.findByRole("region", { name: "The Thing" });
  act(() => at.navigate("/live/recordings/rules"));
  expect(plays(sent)).toEqual(["w1"]);
}

test("Play from another device starts small under a rule being changed, which stays and saves", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/live/recordings/rules");
  const socket = await connected(sockets);
  const editor = await changedRule();
  const focused = document.activeElement;
  playHere(socket);
  await vi.waitFor(() => expect(plays(sent)).toEqual(["w1"]));
  expect(at.current).toBe("/live/recordings/rules");
  expect(editor.isConnected && high(editor)).toBe(true);
  expect(document.activeElement).toBe(focused);
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();
  await userEvent.click(within(editor).getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/live/rules/r1")?.body).toMatchObject({ priority: "high" }),
  );
  await waitFor(() => expect(editor.isConnected).toBe(false));
  expect(screen.getByRole("button", { name: "Open the player", hidden: true })).toBeTruthy();
});

test("a dialog with nothing changed, or its changes put back, doesn't keep a film small", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/live/recordings/rules");
  const socket = await connected(sockets);
  const editor = await changedRule();
  await userEvent.click(within(editor).getByRole("radio", { name: "Normal" }));
  playHere(socket);
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
});

test("a rule still being saved is left to it", async () => {
  const sockets = remoteSockets();
  const save = held();
  const sent = signedIn({ "PATCH /api/v1/live/rules/r1": save.route });
  start("/live/recordings/rules");
  const socket = await connected(sockets);
  const editor = await changedRule();
  await userEvent.click(within(editor).getByRole("button", { name: "Save" }));
  playHere(socket);
  await vi.waitFor(() => expect(plays(sent)).toEqual(["w1"]));
  expect(at.current).toBe("/live/recordings/rules");
  expect(editor.isConnected).toBe(true);
  await save.answer({ status: 200, body: { ...rule, priority: "high" } });
  await waitFor(() => expect(editor.isConnected).toBe(false));
});

test("Autoplay's next title plays small under a rule being changed, which stays", async () => {
  const sent = signedIn();
  await smallOverRules(sent);
  const editor = await changedRule();
  video().dispatchEvent(new Event("ended"));
  await vi.waitFor(() => expect(plays(sent)).toEqual(["w1", "w2"]));
  expect(at.current).toBe("/live/recordings/rules");
  expect(editor.isConnected && high(editor)).toBe(true);
});

test("the system's Next plays small under a rule being changed, and with none open whole", async () => {
  const handlers = new Map<string, (() => void) | null>();
  const session = { setActionHandler: (name: string, act: (() => void) | null) => handlers.set(name, act) };
  vi.stubGlobal("navigator", { ...navigator, mediaSession: session });
  const sent = signedIn();
  await smallOverRules(sent);
  const editor = await changedRule();
  act(() => handlers.get("nexttrack")?.());
  await vi.waitFor(() => expect(plays(sent)).toEqual(["w1", "w2"]));
  expect(at.current).toBe("/live/recordings/rules");
  expect(high(editor)).toBe(true);
  await userEvent.click(within(editor).getByRole("radio", { name: "Normal" }));
  act(() => handlers.get("nexttrack")?.());
  await vi.waitFor(() => expect(at.current).toBe("/play/w2"));
});

/** Live TV over the whole window, with a recording's options open over it. */
async function optionsOverLive() {
  const { client } = start("/live/watch/ch101");
  await userEvent.click(await screen.findByRole("button", { name: "Record" }));
  await userEvent.click(await screen.findByRole("button", { name: /^Options/ }));
  return { editor: await screen.findByRole("dialog", { name: "Record" }), client };
}

test("a recording's options stay as the program ends with none after it", async () => {
  let programs = [news];
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true });
  signedIn({
    "GET /api/v1/live/guide": () => ({ status: 200, body: { rows: [{ channel, programs }], total: 1, next: null } }),
  });
  const { editor, client } = await optionsOverLive();
  programs = [];
  await act(() => client.invalidateQueries());
  await waitFor(() => expect(document.querySelector(".lv-recbtn")).toBeNull());
  expect(editor.isConnected).toBe(true);
  // The player's controls stay under it, which nothing else keeps there.
  act(() => void vi.advanceTimersByTime(60_000));
  expect(document.querySelector("section.player")!.classList.contains("p-idle")).toBe(false);
  await userEvent.click(within(editor).getByRole("button", { name: "Cancel" }));
  act(() => void vi.advanceTimersByTime(60_000));
  expect(document.querySelector("section.player")!.classList.contains("p-idle")).toBe(true);
  vi.useRealTimers();
});

test("Play from another device over Live TV takes a recording's options with nothing changed with it", async () => {
  const sockets = remoteSockets();
  signedIn();
  const opening = optionsOverLive();
  const socket = await connected(sockets);
  const { editor } = await opening;
  playHere(socket);
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
  await waitFor(() => expect(editor.isConnected).toBe(false));
});

test("Play from another device over Live TV keeps the recording's options over the film, which has no key from them", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  const opening = optionsOverLive();
  const socket = await connected(sockets);
  const { editor } = await opening;
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  playHere(socket);
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  expect(editor.isConnected && high(editor)).toBe(true);
  // Neither Escape nor a letter of the player's is the film's, with focus nowhere (the dialog's plain text pressed) too.
  act(() => (document.activeElement as HTMLElement).blur());
  await userEvent.keyboard("?{Escape}");
  expect(screen.queryByText("Keyboard shortcuts")).toBeNull();
  expect(at.current).toBe("/play/w1");
  act(() => within(editor).getByRole("radio", { name: "High" }).focus());
  await userEvent.keyboard("{Escape}");
  await userEvent.click(await screen.findByRole("button", { name: "Keep editing" }));
  expect(at.current).toBe("/play/w1");
  await userEvent.click(within(editor).getByRole("button", { name: "Record" }));
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/live/rules")?.body).toMatchObject({ priority: "high" }),
  );
  await waitFor(() => expect(editor.isConnected).toBe(false));
  await waitFor(() => expect(document.activeElement?.classList.contains("p-play")).toBe(true));
  expect(at.current).toBe("/play/w1");
});

const newsRule = { ...rule, id: "r3", kind: "program", title: "News", channel: "ch101" };
const newsRecording = {
  id: "rec1",
  profile: "p",
  profile_name: "Sam",
  library: "lib-tv",
  channel: "ch101",
  channel_name: "Seven",
  program_start: news.start,
  program_stop: news.stop,
  start: news.start,
  stop: news.stop,
  title: "News",
  state: "recording",
  conflicts: [],
  incomplete: false,
  rule: "r3",
};

/** Live TV as it records News, asked whether to stop. What's on, and what records, are the test's to change. */
async function stopOverLive(more: Record<string, Route> = {}) {
  const server = { programs: [news], schedule: [newsRecording] };
  const sent = signedIn({
    "GET /api/v1/live/guide": () => ({
      status: 200,
      body: { rows: [{ channel, programs: server.programs }], total: 1, next: null },
    }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: server.schedule } }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [newsRule] } }),
    ...more,
  });
  const { client } = start("/live/watch/ch101");
  const ask = async () => {
    await userEvent.click(await screen.findByRole("button", { name: /^Recording/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Stop" }));
    return screen.findByRole("dialog", { name: "Stop recording News?" });
  };
  return { server, sent, ask, again: () => act(() => client.invalidateQueries()) };
}

test("Stop recording? stays as the program ends with none after it, and stops the recording it asked about", async () => {
  const { server, sent, ask, again } = await stopOverLive({
    "DELETE /api/v1/live/rules/r3": () => ({ status: 204 }),
    "DELETE /api/v1/live/recordings/rec1": () => {
      server.schedule = [];
      return { status: 204 };
    },
  });
  const question = await ask();
  server.programs = [];
  await again();
  await waitFor(() => expect(document.querySelector(".lv-recbtn")).toBeNull());
  expect(question.isConnected).toBe(true);
  await userEvent.click(within(question).getByRole("button", { name: "Stop recording" }));
  await waitFor(() => expect(question.isConnected).toBe(false));
  expect(sent.map((s) => s.route).filter((r) => r.startsWith("DELETE"))).toEqual([
    "DELETE /api/v1/live/rules/r3",
    "DELETE /api/v1/live/recordings/rec1",
  ]);
  await waitFor(() => expect(document.activeElement?.classList.contains("p-play")).toBe(true));
});

test("Stop recording? says so once the recording has ended, with only the way out", async () => {
  const { server, ask, again } = await stopOverLive();
  const question = await ask();
  act(() => within(question).getByRole("button", { name: "Stop recording" }).focus());
  server.schedule = [];
  await again();
  expect(await within(question).findByText(/^This recording has already ended/)).toBeTruthy();
  expect(within(question).queryByRole("button", { name: "Stop recording" })).toBeNull();
  const close = within(question).getByRole("button", { name: "Close" });
  expect(document.activeElement).toBe(close);
  await userEvent.click(close);
  await waitFor(() => expect(question.isConnected).toBe(false));
  await waitFor(() => expect(document.activeElement?.classList.contains("lv-recbtn")).toBe(true));
});

test("Stop recording? leaves alone a recording that ended without the page hearing of it", async () => {
  const { server, sent, ask } = await stopOverLive();
  const question = await ask();
  // Asleep past its end, say: what's kept still has it recording.
  server.schedule = [];
  await userEvent.click(within(question).getByRole("button", { name: "Stop recording" }));
  expect(await within(question).findByText(/^This recording has already ended/)).toBeTruthy();
  expect(document.activeElement).toBe(within(question).getByRole("button", { name: "Close" }));
  expect(sent.map((s) => s.route).filter((r) => r.startsWith("DELETE"))).toEqual([]);
});

test("Stop recording? stays over the film another device plays in Live TV's place", async () => {
  const sockets = remoteSockets();
  const { ask } = await stopOverLive();
  const socket = await connected(sockets);
  const question = await ask();
  playHere(socket);
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
  await vi.waitFor(() => expect(video().src).not.toBe(""));
  expect(question.isConnected).toBe(true);
  await userEvent.click(within(question).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(question.isConnected).toBe(false));
  expect(at.current).toBe("/play/w1");
});
