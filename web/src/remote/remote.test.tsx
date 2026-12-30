// Remote control (specs/web.md#casting-and-remote-control): this browser
// announcing itself as a player, obeying a remote's commands and reporting
// what plays; the casting and remote control menu, its now-playing panel,
// and Play going where it says.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { closeLive, openAddress, openLive, receivingSession } from "../player/store";
import { connectPlayer } from "./synchronized";
import { noteListening, streaming, beside } from "../player/testing";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { SWITCHED, takeUp, forgetTakenUp } from "../askedAs";
import type { WorkInfo } from "../api";
import { EpisodeCard } from "../shows/cards";
import type { components } from "../schema";
import {
  at,
  DROPPED,
  inOtherWords,
  kid,
  me,
  remoteSockets,
  serve,
  settled,
  start,
  type FakeSocket,
  type Route,
  noFacts,
} from "../testing";
import { Icon } from "../ui";
import {
  browserCodes,
  chooseGroup,
  currentRemote,
  chooseTarget,
  wordedName,
  type Target,
  profileSwitched,
  answerWithin,
  startRemote,
  forgetRemote,
} from "./socket";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

vi.mock("hls.js", () => ({
  default: class {
    static Events = { ERROR: "hlsError" };
    on() {}
    loadSource() {}
    attachMedia(video: HTMLVideoElement) {
      video.src = "blob:playlist";
    }
    destroy() {}
  },
}));

beforeEach(() => {
  noteListening();
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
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

const decision = {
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

function signedIn(more: Record<string, Route> = {}) {
  let n = 0;
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/playback/groups": () => ({ status: 200, body: { can_edit: false, devices: [], groups: [] } }),
    "GET /api/v1/playback/synchronized-sessions": () => ({ status: 200, body: [] }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, session: `s${++n}` } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
    ...more,
  });
}

const laptop = {
  id: "t-laptop",
  name: "Firefox on Linux",
  kind: "player",
  can: ["play", "pause", "seek", "tracks", "stop", "volume"],
  device: "another-device",
  reachable: true,
  state: { playing: "paused", work: "w1", title: "Heat", position_ms: 61_000, duration_ms: 6_000_000 },
};
const childsTv = {
  id: "t-tv",
  name: "Chrome on Android",
  kind: "player",
  can: ["play", "pause"],
  reachable: false,
  state: { playing: "idle" },
};

/** The socket the page opened, accepted, with this browser announced as `t-self`. */
async function connected(sockets: FakeSocket[], targets: unknown[] = []): Promise<FakeSocket> {
  await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  socket.accept();
  socket.say({
    type: "targets",
    targets: [...targets, { ...laptop, id: "t-self", name: "This one", state: { playing: "idle" } }],
  });
  socket.say({ type: "announced", id: "t-self" });
  return socket;
}

const answers = (socket: FakeSocket) => socket.sent.filter((m) => m.type === "answer");
const commands = (socket: FakeSocket) => socket.sent.filter((m) => m.type === "command");
const states = (socket: FakeSocket) =>
  socket.sent.filter((m) => m.type === "state").map((m) => m.state as Record<string, unknown>);

test("a browser's name says its browser and system, as codes worded where it's shown", () => {
  const named = (agent: string) => wordedName(browserCodes(agent));
  const mac =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";
  expect(browserCodes(mac)).toEqual({ browser: "safari", system: "mac" });
  expect(named(mac)).toBe("Safari on Mac");
  expect(
    named(
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36 Edg/140.0",
    ),
  ).toBe("Edge on Windows");
  expect(named("Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0")).toBe("Firefox on Linux");
  expect(
    named(
      "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/140.0 Mobile/15E148 Safari/604.1",
    ),
  ).toBe("Chrome on iPhone");
  expect(
    named("Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36"),
  ).toBe("Chrome on Android");
  expect(browserCodes("")).toEqual({});
  expect(named("")).toBe("A browser");
});

test("signed in, the browser announces itself as a player, and connects again when it drops", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/");
  const socket = await connected(sockets);
  expect(socket.url).toBe(`ws://${location.host}/api/v1/remote`);
  expect(socket.sent[0]).toMatchObject({
    type: "hello",
    tab: expect.any(String),
    can: ["play", "pause", "seek", "tracks", "stop", "volume"],
  });
  expect(socket.sent[0]!.name).toBeUndefined();
  expect(socket.sent[0]!.device).toBe(localStorage.getItem("bosh.device"));
  const tab = socket.sent[0]!.tab;

  // The session switched profile: the socket stays, and who's signed in
  // is asked again.
  let asked = sent.filter((s) => s.route === "GET /api/v1/me").length;
  socket.say({ type: "profile", profile: "p-2" });
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "GET /api/v1/me").length).toBeGreaterThan(asked));
  expect(sockets.length).toBe(1);

  // A command refused as the session is on another profile, the switch not
  // heard of here: asked again too.
  asked = sent.filter((s) => s.route === "GET /api/v1/me").length;
  socket.say({ type: "error", id: 99, code: SWITCHED, message: "The server can't answer that now. Try again." });
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "GET /api/v1/me").length).toBeGreaterThan(asked));

  // The server closed it for the sign-in: who's signed in is asked again,
  // and it connects again after a moment.
  asked = sent.filter((s) => s.route === "GET /api/v1/me").length;
  socket.drop(4401);
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "GET /api/v1/me").length).toBeGreaterThan(asked));
  await vi.waitFor(() => expect(sockets.length).toBe(2), { timeout: 3000 });
  // The same tab, so the same player.
  const again = await connected(sockets);
  expect(again.sent[0]!.tab).toBe(tab);

  // Another socket of the tab took its place: a duplicated tab's copy,
  // which connects again as a tab of its own.
  again.drop(4409);
  await vi.waitFor(() => expect(sockets.length).toBe(3), { timeout: 3000 });
  const own = await connected(sockets);
  expect(own.sent[0]!.tab).not.toBe(tab);
});

test("another account signed in in another tab takes this one, whose connection ended with the one before", async () => {
  let who: typeof me = me;
  const sockets = remoteSockets();
  const sent = signedIn({ "GET /api/v1/me": () => ({ status: 200, body: who }) });
  start("/");
  const socket = await connected(sockets);
  const homes = () => sent.filter((s) => s.route === "GET /api/v1/home").length;
  await vi.waitFor(() => expect(homes()).toBeGreaterThan(0));
  const before = homes();
  who = { account: { id: "b", name: "Jo" }, profile: { id: "jo", name: "Jo", role: "member" } };
  socket.drop(4401);
  await screen.findByRole("button", { name: /\bJo\b/ });
  expect(screen.queryByRole("button", { name: /\bSam\b/ })).toBeNull();
  // Home is asked for again, as Jo's.
  await vi.waitFor(() => expect(homes()).toBeGreaterThan(before));
});

test("a command that came after its sender stopped waiting isn't carried out", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/");
  const socket = await connected(sockets);
  const now = performance.now();
  socket.say({ type: "announced", id: "t-self", at_ms: 10_000 });
  // Sent 1 s after the announcement, as quick: carried out.
  vi.spyOn(performance, "now").mockReturnValue(now + 1000);
  socket.say({ type: "command", id: 1, within_ms: 4000, at_ms: 11_000, command: { type: "play", work: "w1" } });
  expect(answers(socket).at(-1)).toEqual({ type: "answer", id: 1, ok: true });
  // Sent at once but come 5 s later: too late.
  vi.spyOn(performance, "now").mockReturnValue(now + 7000);
  socket.say({ type: "command", id: 2, within_ms: 4000, at_ms: 12_000, command: { type: "play", work: "w1" } });
  expect(answers(socket).at(-1)).toEqual({ type: "answer", id: 2, ok: false, reason: "too_late" });
});

test("a player named by its codes is named in this page's language", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/");
  await connected(sockets, [{ ...laptop, name: "Firefox sur Linux", browser: "firefox", system: "linux" }]);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  const menu = screen.getByRole("dialog", { name: "Casting and remote control" });
  expect(within(menu).getByRole("button", { name: /Firefox on Linux/ })).toBeTruthy();
});

test("a remote's Play opens the player here, and it reports and obeys", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  const pause = vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.resolve());
  start("/");
  const socket = await connected(sockets);

  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0, audio: 1 } });
  expect(answers(socket).at(-1)).toEqual({ type: "answer", id: 1, ok: true });
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).toMatchObject({
      work: "w1",
      start_ms: 0,
      audio: 1,
    }),
  );
  await screen.findByLabelText("Video");
  // What plays, as the remote sees it.
  await vi.waitFor(() =>
    expect(states(socket).at(-1)).toMatchObject({ work: "w1", title: "Heat", duration_ms: 6_000_000, audio: 1 }),
  );
  expect(states(socket).at(-1)!.audio_tracks).toEqual([{ id: 1, label: expect.any(String) }]);

  socket.say({ type: "command", id: 2, command: { type: "pause" } });
  expect(pause).toHaveBeenCalled();
  // Each command is answered, so the remote knows it was carried out.
  expect(answers(socket).at(-1)).toEqual({ type: "answer", id: 2, ok: true });
  socket.say({ type: "command", id: 3, command: { type: "resume" } });
  expect(play).toHaveBeenCalled();
  socket.say({ type: "command", id: 4, command: { type: "seek", position_ms: 600_000 } });
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ position_ms: 600_000 }));
  socket.say({ type: "command", id: 5, command: { type: "volume", level: 30 } });
  expect(JSON.parse(localStorage.getItem("bosh.player.volume") ?? "{}")).toMatchObject({ level: 30, muted: false });

  // Stopped from the remote: the player closes, and says nothing plays.
  socket.say({ type: "command", id: 6, command: { type: "stop" } });
  await vi.waitFor(() => expect(screen.queryByLabelText("Video")).toBeNull());
  await vi.waitFor(() => expect(states(socket).at(-1)).toEqual({ playing: "idle" }));

  // Nothing plays now: what needs a player is answered as not done.
  socket.say({ type: "command", id: 7, command: { type: "pause" } });
  expect(answers(socket).at(-1)).toEqual({ type: "answer", id: 7, ok: false, reason: "nothing_plays" });
});

test("a player played to from a remote keeps its own pause and place, and says both to the remote", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/");
  const socket = await connected(sockets);
  // Unlike a cast device on a channel, it offers both.
  expect(socket.sent.find((m) => m.type === "hello")?.can).toEqual(expect.arrayContaining(["pause", "seek"]));
  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0 } });
  const video = await screen.findByLabelText("Video");
  const told = (type: string, paused: boolean) => {
    Object.defineProperty(video, "paused", { configurable: true, value: paused });
    act(() => void video.dispatchEvent(new Event(type)));
  };
  told("playing", false);
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ playing: "playing", work: "w1" }));
  // Paused there, not from the remote.
  told("pause", true);
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ playing: "paused", work: "w1" }));
  told("playing", false);
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ playing: "playing", work: "w1" }));
});

test("a player that reached the end says nothing plays, and changes both tracks at once", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0 } });
  const video = await screen.findByLabelText("Video");
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ work: "w1" }));

  const asked = sent.filter((s) => s.route === "POST /api/v1/play").length;
  socket.say({ type: "command", id: 2, command: { type: "tracks", audio: 1, subtitles: null } });
  expect(answers(socket).at(-1)).toMatchObject({ id: 2, ok: true });
  // One change, so one new decision, with both.
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play").length).toBe(asked + 1));
  expect(sent.filter((s) => s.route === "POST /api/v1/play").at(-1)?.body).toMatchObject({ audio: 1, subtitles: null });

  act(() => {
    video.dispatchEvent(new Event("ended"));
  });
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ playing: "idle" }));
  expect(states(socket).at(-1)!.work).toBeUndefined();
});

test("a burst of changes is reported as its last, not each one", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0 } });
  await screen.findByLabelText("Video");
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ work: "w1" }));
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ playing: "paused" }));
  const before = states(socket).length;
  for (let i = 1; i <= 10; i++)
    socket.say({ type: "command", id: 1 + i, command: { type: "seek", position_ms: i * 60_000 } });
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ position_ms: 600_000 }));
  expect(states(socket).length - before).toBeLessThanOrEqual(2);

  // Dropped with a report held back: connected again, it reports.
  socket.say({ type: "command", id: 20, command: { type: "seek", position_ms: 60_000 } });
  socket.say({ type: "command", id: 21, command: { type: "seek", position_ms: 120_000 } });
  socket.drop(1006);
  await vi.waitFor(() => expect(sockets.length).toBe(2), { timeout: 3000 });
  const second = await connected(sockets);
  await vi.waitFor(() => expect(states(second).at(-1)).toMatchObject({ work: "w1", position_ms: 120_000 }));
});

test("the menu lists the account's players, and Play goes to the one chosen", async () => {
  const sockets = remoteSockets();
  signedIn();
  const user = userEvent.setup();
  start("/works/w1");
  const socket = await connected(sockets, [laptop, childsTv]);
  await screen.findByRole("heading", { name: "Heat" });

  const trigger = screen.getByRole("button", { name: "Casting and remote control" });
  await user.click(trigger);
  const menu = screen.getByRole("dialog", { name: "Casting and remote control" });
  const list = within(menu);
  expect(list.getByRole("button", { name: /This browser/ }).getAttribute("aria-pressed")).toBe("true");
  // This browser's own player isn't listed twice.
  expect(list.queryByText("This one")).toBeNull();
  expect(list.getByRole("button", { name: /Firefox on Linux/ }).textContent).toContain("Bosh player · Paused Heat");
  // Another profile's player is listed, but can't be chosen yet.
  const tv = list.getByRole("button", { name: /Chrome on Android/ });
  expect(tv.textContent).toContain("On another profile");
  await user.click(tv);
  expect(list.getByRole("status").textContent).toContain("is on another profile");
  // Worded as it's drawn: a change of language redraws it (#206).
  await inOtherWords("shell", "devices.onAnotherProfileNote", "{{name}}: another profile.", () =>
    expect(list.getByRole("status").textContent).toBe("Chrome on Android: another profile."),
  );
  expect(tv.getAttribute("aria-pressed")).toBe("false");

  // Choosing a player: the trigger names it, and the panel shows what it plays.
  await user.click(list.getByRole("button", { name: /Firefox on Linux/ }));
  expect(
    screen.getByRole("button", { name: "Casting and remote control, Play goes to Firefox on Linux" }),
  ).toBeTruthy();
  expect(within(menu).getByText("Now playing")).toBeTruthy();
  expect(menu.querySelector("#remote")?.textContent).toContain("Paused Heat · 1:01 of 1:40:00");
  await user.click(within(menu).getByRole("button", { name: "Resume Heat on Firefox on Linux" }));
  expect(commands(socket).at(-1)).toMatchObject({
    type: "command",
    target: "t-laptop",
    command: { type: "resume" },
    // Whose it is: refused, should the session be on another by the time it comes.
    profile: me.profile.id,
  });
  socket.say({ type: "done", id: commands(socket).at(-1)!.id as number });
  // Its state moves on as it reports.
  socket.say({ type: "target", target: { ...laptop, state: { ...laptop.state, playing: "playing" } } });
  await user.click(within(menu).getByRole("button", { name: "Stop Heat on Firefox on Linux" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-laptop", command: { type: "stop" } });
  // A refusal is said.
  socket.say({
    type: "error",
    id: commands(socket).at(-1)!.id as number,
    code: "gone",
    message: "That player went away.",
  });
  expect((await within(menu).findByRole("alert")).textContent).toBe("That player went away.");
  await user.keyboard("{Escape}");
  // Nothing plays there.
  const idle = { ...laptop, state: { playing: "idle" } };
  socket.say({ type: "target", target: idle });

  // Play on the work's page goes there, with what the page chose.
  await user.click(screen.getByRole("button", { name: "Play on Firefox on Linux" }));
  expect(commands(socket).at(-1)).toMatchObject({
    target: "t-laptop",
    command: { type: "play", work: "w1", title: "Heat", start_ms: 0 },
  });
  expect(at.current).toBe("/works/w1");
  socket.say({ type: "done", id: commands(socket).at(-1)!.id as number });
  expect(await screen.findByText("Playing Heat on Firefox on Linux.")).toBeTruthy();
  // Stopped before it played: no word that it failed.
  await user.click(screen.getByRole("button", { name: "Play on Firefox on Linux" }));
  expect(await screen.findByText("Starting Heat on Firefox on Linux…")).toBeTruthy();
  const { id } = commands(socket).at(-1)!;
  socket.say({ type: "error", id: id as number, code: "cast_failed", reason: "stopped", message: "It stopped." });
  await vi.waitFor(() => expect(screen.queryByText(/Starting Heat/)).toBeNull());
  expect(screen.queryByText(/Can't play on/)).toBeNull();

  // Gone (closed, or reconnecting): Play doesn't quietly play here instead.
  socket.say({ type: "target_gone", id: "t-laptop" });
  await vi.waitFor(() => expect(screen.getByRole("button", { name: "Casting and remote control" })).toBeTruthy());
  const sent = commands(socket).length;
  await user.click(screen.getByRole("button", { name: "Play on Firefox on Linux" }));
  expect(await screen.findByText(/Firefox on Linux isn't open right now/)).toBeTruthy();
  expect(commands(socket).length).toBe(sent);
  expect(at.current).toBe("/works/w1");

  // Back on the same device, with a new id: it's the one chosen again.
  socket.say({ type: "target", target: { ...idle, id: "t-laptop-2" } });
  await vi.waitFor(() =>
    expect(
      screen.getByRole("button", { name: "Casting and remote control, Play goes to Firefox on Linux" }),
    ).toBeTruthy(),
  );
  await user.click(screen.getByRole("button", { name: "Play on Firefox on Linux" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-laptop-2", command: { type: "play", work: "w1" } });

  // Another tab on that device, on another profile, doesn't take its place.
  socket.say({
    type: "target",
    target: { ...laptop, id: "t-a-tab", name: "A tab", reachable: false, state: { playing: "idle" } },
  });
  socket.say({ type: "target_gone", id: "t-laptop-2" });
  socket.say({ type: "target", target: { ...idle, id: "t-laptop-3" } });
  await user.click(await screen.findByRole("button", { name: "Play on Firefox on Linux" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-laptop-3" });
  socket.say({ type: "target_gone", id: "t-a-tab" });
  socket.say({ type: "target_gone", id: "t-laptop-3" });
  socket.say({ type: "target", target: { ...laptop, id: "t-laptop-2" } });

  // Switched to another profile: Play says so.
  socket.say({ type: "target", target: { ...laptop, id: "t-laptop-2", reachable: false, state: { playing: "idle" } } });
  await vi.waitFor(() => expect(screen.getByRole("button", { name: "Casting and remote control" })).toBeTruthy());
  await user.click(screen.getByRole("button", { name: "Play on Firefox on Linux" }));
  expect(await screen.findByText(/Firefox on Linux is on another profile/)).toBeTruthy();
  await inOtherWords("remote", "awayOnAnotherProfile", "{{name}}: another profile.", () =>
    expect(screen.getAllByRole("status").some((s) => s.textContent === "Firefox on Linux: another profile.")).toBe(
      true,
    ),
  );

  // Choosing This browser plays here again.
  await user.click(trigger);
  await user.click(
    within(screen.getByRole("dialog", { name: "Casting and remote control" })).getByRole("button", {
      name: /This browser/,
    }),
  );
  expect(screen.getByRole("button", { name: "Casting and remote control" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Play" })).toBeTruthy();
});

test.each([
  ["refused as another tab switched profile", SWITCHED, 1],
  ["refused for a reason of its own", "gone", 0],
])("the cast menu open, a command %s isn't told to the next profile", async (_, code, dropped) => {
  const sockets = remoteSockets();
  let who: typeof me = me;
  signedIn({ "GET /api/v1/me": () => ({ status: 200, body: who }) });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  const socket = await connected(sockets, [laptop]);
  await user.click(await screen.findByRole("button", { name: /^Casting and remote control/ }));
  await user.click(screen.getByRole("button", { name: /^Firefox on Linux/ }));
  await user.click(screen.getByRole("button", { name: "Resume Heat on Firefox on Linux" }));
  const { id } = commands(socket).at(-1)!;
  who = kid;
  if (code !== SWITCHED) await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  socket.say({ type: "error", id, code, message: "That player went away." });
  await screen.findByRole("button", { name: "User menu for Kid" });
  // The menu, opened by the kid now.
  if (!screen.queryByRole("dialog", { name: "Casting and remote control" }))
    await user.click(screen.getByRole("button", { name: /^Casting and remote control/ }));
  const menu = screen.getByRole("dialog", { name: "Casting and remote control" });
  await settled(client);
  expect(within(menu).queryByRole("alert")).toBeNull();
  expect(screen.queryAllByText(DROPPED)).toHaveLength(dropped);
});

/** What's under the actions of the page: where its title plays. */
const lines = () => [...document.querySelectorAll(".cast-line span")].map((line) => line.textContent);
const answer = (socket: FakeSocket, id: unknown) => act(() => socket.say({ type: "done", id: id as number }));

test("a card's Play sent to a device goes on saying so once it plays, as nothing else there does", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/works/w1");
  const kitchen = { ...laptop, id: "t-kitchen", name: "Kitchen TV", kind: "google_cast", device: undefined };
  const socket = await connected(sockets, [{ ...kitchen, state: { playing: "idle" } }]);
  act(() => chooseTarget(kitchen as unknown as Target));
  const show = {
    show: "s1",
    show_title: "Lost",
    season: 1,
    number: 2,
    next: false,
  } as unknown as components["schemas"]["EpisodeCard"];
  const work = { id: "e1", title: "Pilot", available: true } as unknown as WorkInfo;
  const card = render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <EpisodeCard work={work} show={show} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  await userEvent.click(within(card.container).getByRole("button", { name: /Lost/ }));
  answer(socket, commands(socket).at(-1)!.id);
  const said = await within(card.container).findByText(/^Playing .* on Kitchen TV\.$/);
  act(() => socket.say({ type: "target", target: { ...kitchen, state: { playing: "playing", work: "e1" } } }));
  expect(said.className).not.toContain("sr-only");
});

test("while the device Play goes to plays a title, Play on its page is its pause, with Stop under it", async () => {
  const sockets = remoteSockets();
  signedIn();
  const user = userEvent.setup();
  start("/works/w1");
  const kitchen = { ...laptop, id: "t-kitchen", name: "Kitchen TV", kind: "google_cast", device: undefined };
  const doing = (playing: string, work = "w1") => ({ ...kitchen, state: { playing, work, title: "Heat" } });
  const idle = { ...kitchen, state: { playing: "idle" } };
  const socket = await connected(sockets, [idle]);
  act(() => chooseTarget(kitchen as unknown as Target));
  // It starts it, as ever, and says so until it plays.
  await user.click(await screen.findByRole("button", { name: "Play on Kitchen TV" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-kitchen", command: { type: "play", work: "w1" } });
  act(() => socket.say({ type: "target", target: doing("starting") }));
  expect(screen.getByRole("button", { name: "Play on Kitchen TV" })).toBeTruthy();
  answer(socket, commands(socket).at(-1)!.id);
  expect((await screen.findByText("Playing Heat on Kitchen TV.")).className).not.toContain("sr-only");
  expect(lines()).toEqual([]);

  // Never a restart: it's paused, and goes on.
  act(() => socket.say({ type: "target", target: doing("playing") }));
  expect(lines()).toEqual(["Playing on Kitchen TV"]);
  expect(screen.getByText("Playing Heat on Kitchen TV.").className).toContain("sr-only");
  await user.click(screen.getByRole("button", { name: "Pause on Kitchen TV" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-kitchen", command: { type: "pause" } });
  act(() => socket.say({ type: "target", target: doing("paused") }));
  answer(socket, commands(socket).at(-1)!.id);
  expect(await screen.findByText("Paused Heat on Kitchen TV.")).toBeTruthy();
  expect(lines()).toEqual(["Paused on Kitchen TV"]);
  await user.click(screen.getByRole("button", { name: "Continue on Kitchen TV" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-kitchen", command: { type: "resume" } });
  // Refused, it says why.
  const { id } = commands(socket).at(-1)!;
  act(() => socket.say({ type: "error", id: id as number, code: "unavailable", message: "It's busy." }));
  expect((await screen.findByText("It's busy.")).className).not.toContain("sr-only");

  // The ▾ still starts it again.
  await user.click(screen.getByRole("button", { name: "More ways to play" }));
  await user.click(screen.getByRole("button", { name: /From the start/ }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-kitchen", command: { type: "play", start_ms: 0 } });
  answer(socket, commands(socket).at(-1)!.id);

  // Stop, whose button goes, leaves focus on Play.
  await user.click(screen.getByRole("button", { name: "Stop on Kitchen TV" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-kitchen", command: { type: "stop" } });
  act(() => socket.say({ type: "target", target: idle }));
  answer(socket, commands(socket).at(-1)!.id);
  expect(await screen.findByText("Stopped on Kitchen TV.")).toBeTruthy();
  expect(lines()).toEqual([]);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Play on Kitchen TV" }));
  expect(screen.queryByText("Playing Heat on Kitchen TV.")).toBeNull();

  // Another title there leaves Play as it is.
  act(() => socket.say({ type: "target", target: doing("playing", "w2") }));
  expect(screen.getByRole("button", { name: "Play on Kitchen TV" })).toBeTruthy();
  expect(lines()).toEqual([]);
});

test("a title's page says each device it plays on, with Stop, while Play goes to this browser", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/works/w1");
  const den = { ...laptop, id: "t-den", name: "Den TV", kind: "airplay", state: { playing: "playing", work: "w1" } };
  const socket = await connected(sockets, [laptop, den]);
  expect(await screen.findByRole("button", { name: "Play" })).toBeTruthy();
  expect(lines()).toEqual(["Playing on Den TV", "Paused on Firefox on Linux"]);
  await userEvent.click(screen.getByRole("button", { name: "Stop on Firefox on Linux" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-laptop", command: { type: "stop" } });
  // Nothing plays there any more: stopped all the same.
  const { id } = commands(socket).at(-1)!;
  act(() => socket.say({ type: "error", id: id as number, code: "conflict", message: "Nothing plays there now." }));
  expect(await screen.findByText("Stopped on Firefox on Linux.")).toBeTruthy();
});

test("without the server, the menu has this browser alone", async () => {
  remoteSockets();
  signedIn();
  const user = userEvent.setup();
  start("/");
  await user.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  const menu = screen.getByRole("dialog", { name: "Casting and remote control" });
  expect(
    within(menu)
      .getAllByRole("button", { pressed: true })
      .map((b) => b.textContent),
  ).toEqual(["This browserPlays here"]);
  expect(menu.textContent).toContain("Can't reach the server right now");
  act(() => undefined);
});

const kitchen = {
  id: "t-kitchen",
  name: "Kitchen TV",
  kind: "google_cast",
  can: ["play", "pause", "seek", "stop", "volume"],
  reachable: true,
  // What plays there is hidden from this profile: only that it plays.
  state: { playing: "playing" },
};
const den = {
  id: "t-den",
  name: "Living Room Apple TV",
  kind: "airplay",
  can: ["play", "pause", "seek", "stop"],
  reachable: true,
  state: { playing: "idle" },
};

test("cast devices are listed as the menu opens, and Play to one that wants a PIN pairs, then plays", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    "GET /api/v1/cast/devices": () => ({
      status: 200,
      body: { status: { casting: true, reachable: true, docker_bridge: false }, devices: [] },
    }),
    "POST /api/v1/cast/devices/t-den/pin": () => ({ status: 204 }),
    "POST /api/v1/cast/devices/t-den/pairing": (body) =>
      (body as { pin: string }).pin === "4821"
        ? { status: 204 }
        : { status: 422, body: { code: "wrong_pin", message: "That isn't the PIN the device shows." } },
  });
  const user = userEvent.setup();
  start("/works/w1");
  const socket = await connected(sockets, [kitchen, den]);
  await screen.findByRole("heading", { name: "Heat" });

  await user.click(screen.getByRole("button", { name: "Casting and remote control" }));
  // Opening the menu has the server look for devices.
  await vi.waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/cast/devices")).toBe(true));
  const menu = within(screen.getByRole("dialog", { name: "Casting and remote control" }));
  expect(menu.getByRole("button", { name: /Kitchen TV/ }).textContent).toContain("Google Cast · Playing");
  expect(menu.getByRole("button", { name: /Kitchen TV/ }).textContent).not.toContain("Heat");
  await user.click(menu.getByRole("button", { name: /Living Room Apple TV/ }));
  await user.keyboard("{Escape}");

  await user.click(screen.getByRole("button", { name: "Play on Living Room Apple TV" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-den", command: { type: "play", work: "w1" } });
  socket.say({
    type: "error",
    id: commands(socket).at(-1)!.id as number,
    code: "pairing_needed",
    message: "That device wants a PIN first: have it show one, then type it here.",
  });
  await user.click(await screen.findByRole("button", { name: "Show a PIN on the TV" }));
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/devices/t-den/pin")).toBe(true));
  await user.type(await screen.findByLabelText("PIN"), "1111");
  await user.click(screen.getByRole("button", { name: "Pair and play" }));
  expect(await screen.findByText("That isn't the PIN the device shows.")).toBeTruthy();
  await user.type(screen.getByLabelText("PIN"), "4821");
  const before = commands(socket).length;
  await user.click(screen.getByRole("button", { name: "Pair and play" }));
  // Paired: Play is sent again.
  await vi.waitFor(() => expect(commands(socket).length).toBe(before + 1));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-den", command: { type: "play", work: "w1" } });
  socket.say({ type: "done", id: commands(socket).at(-1)!.id as number });
  expect(await screen.findByText("Playing Heat on Living Room Apple TV.")).toBeTruthy();
  expect(screen.queryByRole("form", { name: "Pair with Living Room Apple TV" })).toBeNull();
});

test("Play from another device starts small over an editor with unsaved changes, which stay", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }) });
  start("/playlists/new");
  const socket = await connected(sockets);
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Name"), "Picks");
  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0 } });
  expect(answers(socket).at(-1)).toEqual({ type: "answer", id: 1, ok: true });
  const open = await screen.findByRole("button", { name: "Open the player" });
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).toMatchObject({ work: "w1", start_ms: 0 }),
  );
  expect(at.current).toBe("/playlists/new");
  expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Picks");
  expect(screen.queryByRole("dialog")).toBeNull();
  // It's playing, as the device is told, and asks once it's opened whole.
  await vi.waitFor(() => expect(states(socket).at(-1)).toMatchObject({ work: "w1", title: "Heat" }));
  await user.click(open);
  await user.click(await screen.findByRole("button", { name: "Leave without saving" }));
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
});

test("a remote's Play from a list plays here from that list, so the queue follows it", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/");
  const socket = await connected(sockets);
  const from = { kind: "playlist", id: "p1", at: 2 };
  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", from } });
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).toMatchObject({ work: "w1", from }),
  );
});

// Moved here from another player, its queue comes with it (#482).
test("a title moved here from another player asks for its queue too", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/");
  const socket = await connected(sockets);
  const command = { type: "play", work: "w1", title: "Heat", start_ms: 60_000, queue_from: "s-there" };
  socket.say({ type: "command", id: 1, command });
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/play")?.body).toMatchObject({
      work: "w1",
      start_ms: 60_000,
      queue_from: "s-there",
    }),
  );
});

test.each([
  ["the titles that follow in Up next", ["w3", "w2"]],
  ["none following it, so the list before goes", []],
])("a remote's Play of a list shuffled plays here, with %s", async (_, then) => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/");
  const socket = await connected(sockets);
  const command = { type: "play", work: "w1", title: "Heat", start_ms: 0, then };
  socket.say({ type: "command", id: 1, command });
  await vi.waitFor(() => expect(at.current).toBe("/play/w1"));
  await vi.waitFor(() =>
    expect(sent.find((s) => /^POST .*\/queue$/.test(s.route))?.body).toMatchObject({ works: then, at: "then" }),
  );
});

test("a Jellyfin app is listed by its device, with its app's name, and paused from the menu", async () => {
  const sockets = remoteSockets();
  signedIn({});
  const user = userEvent.setup();
  start("/works/w1");
  const phone = {
    id: "t-phone",
    name: "Sam's iPhone",
    kind: "jellyfin_app",
    app: "Swiftfin iOS 1.3",
    can: ["play", "pause", "seek", "next", "previous", "tracks", "stop"],
    reachable: true,
    state: { playing: "playing", work: "w1", title: "Heat" },
  };
  const socket = await connected(sockets, [phone]);
  await screen.findByRole("heading", { name: "Heat" });
  await user.click(screen.getByRole("button", { name: "Casting and remote control" }));
  const menu = within(screen.getByRole("dialog", { name: "Casting and remote control" }));
  expect(menu.getByRole("button", { name: /Sam's iPhone/ }).textContent).toContain("Swiftfin iOS 1.3 · Playing Heat");
  await user.click(menu.getByRole("button", { name: /Sam's iPhone/ }));
  await user.click(menu.getByRole("button", { name: "Pause Heat on Sam's iPhone" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-phone", command: { type: "pause" } });
});

test("a Jellyfin app's icon is a TV where the server says it's on one, whatever its device is called", async () => {
  const sockets = remoteSockets();
  signedIn({});
  const user = userEvent.setup();
  start("/works/w1");
  const app = { kind: "jellyfin_app", can: ["play"], reachable: true, state: { playing: "idle" } };
  await connected(sockets, [
    { ...app, id: "t-1", name: "Living room", app: "Swiftfin tvOS 1.3", on_tv: true },
    { ...app, id: "t-2", name: "The phone by the TV", app: "Swiftfin iOS 1.3" },
  ]);
  await screen.findByRole("heading", { name: "Heat" });
  await user.click(screen.getByRole("button", { name: "Casting and remote control" }));
  const menu = within(screen.getByRole("dialog", { name: "Casting and remote control" }));
  const icon = (name: RegExp) => menu.getByRole("button", { name }).querySelector("svg")!.innerHTML;
  const drawn = (name: "tv" | "phone") => render(<Icon name={name} />).container.querySelector("svg")!.innerHTML;
  expect(icon(/Living room/)).toBe(drawn("tv"));
  expect(icon(/The phone by the TV/)).toBe(drawn("phone"));
});

test("one row a browser: this one's other tabs aren't listed but the one playing, and idle browsers fold under More", async () => {
  const sockets = remoteSockets();
  signedIn();
  const user = userEvent.setup();
  start("/works/w1");
  const now = Date.now();
  const hours = (n: number) => new Date(now - n * 3_600_000).toISOString();
  const named = { ...laptop, id: "t-studio", name: "Studio", state: { playing: "idle" }, used_at: hours(1) };
  const recent = {
    ...laptop,
    id: "t-recent",
    name: "Safari on Mac",
    unnamed: true,
    browser: "safari",
    system: "mac",
    state: { playing: "idle" },
    used_at: hours(50),
  };
  // One whose browser and system the server doesn't know.
  const unknown = {
    ...laptop,
    id: "t-unknown",
    name: "A browser",
    unnamed: true,
    state: { playing: "idle" },
    used_at: hours(3),
  };
  const idle = { ...recent, id: "t-idle", used_at: hours(30) };
  const lately = { ...recent, id: "t-lately", used_at: hours(2) };
  const tv = {
    id: "t-cast",
    name: "Kitchen",
    kind: "airplay",
    can: ["play"],
    reachable: true,
    state: { playing: "idle" },
  };
  const socket = await connected(sockets, [named, recent, idle, lately, unknown, tv]);
  await screen.findByRole("heading", { name: "Heat" });
  expect(socket.sent.find((m) => m.type === "hello")).not.toHaveProperty("used_at");

  await user.click(screen.getByRole("button", { name: "Casting and remote control" }));
  const menu = within(screen.getByRole("dialog", { name: "Casting and remote control" }));
  const rows = () =>
    [...screen.getByRole("dialog").querySelectorAll("#device-list > button")].map((b) => b.textContent ?? "");
  // Used lately first, latest first, above the household's devices; the rest under More.
  expect(rows().map((r) => r.slice(0, 12))).toEqual([
    "This browser",
    "StudioBosh p",
    "Safari on Ma",
    "A browserUse",
    "KitchenAirPl",
    "More2 browse",
  ]);
  expect(rows()[2]).toContain("Used 2 hours ago");
  expect(rows()[3]).toBe("A browserUsed 3 hours ago");
  expect(menu.queryByText(/Another tab/)).toBeNull();
  const more = menu.getByRole("button", { name: /More/ });
  expect(more.getAttribute("aria-expanded")).toBe("false");
  await user.click(more);
  expect(rows().slice(6)).toEqual([
    expect.stringContaining("Used yesterday"),
    expect.stringContaining("Used 2 days ago"),
  ]);

  // Another tab of this browser plays: under This browser, with its controls.
  socket.say({
    type: "target",
    target: { ...laptop, id: "t-self", name: "This one", state: { playing: "playing", work: "w1", title: "Heat" } },
  });
  expect(await menu.findByText("Playing in another tab")).toBeTruthy();
  await user.click(menu.getByRole("button", { name: "Pause Heat on another tab" }));
  expect(commands(socket).at(-1)).toMatchObject({ target: "t-self", command: { type: "pause" } });
});

test("a tab in front says so as it connects, and when it comes to the front", async () => {
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const sockets = remoteSockets();
  signedIn();
  start("/works/w1");
  const socket = await connected(sockets);
  await screen.findByRole("heading", { name: "Heat" });
  expect(socket.sent.find((m) => m.type === "hello")).not.toHaveProperty("used_at");
  expect(socket.sent.filter((m) => m.type === "focus")).toHaveLength(1);
  // A focus and a show together are said once.
  act(() => void globalThis.dispatchEvent(new Event("focus")));
  expect(socket.sent.filter((m) => m.type === "focus")).toHaveLength(1);
  await act(() => vi.advanceTimersByTimeAsync(600));
  act(() => void globalThis.dispatchEvent(new Event("focus")));
  expect(socket.sent.filter((m) => m.type === "focus")).toHaveLength(2);
});

test("a tab only shown doesn't say it's in front as it connects", async () => {
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
  const sockets = remoteSockets();
  signedIn();
  start("/works/w1");
  const socket = await connected(sockets);
  await screen.findByRole("heading", { name: "Heat" });
  expect(socket.sent.filter((m) => m.type === "focus")).toHaveLength(0);
});

const plan: components["schemas"]["SyncPlan"] = {
  mode: "prepare",
  session: "group",
  ticket: "private",
  work: "w1",
  revision: 1,
  at_ms: 1000,
  position_ms: 2300,
  rate_per_mille: 1000,
  status: "waiting",
};
const groupRoute = "POST /api/v1/playback/synchronized-sessions/group";
const timing = {
  "GET /api/v1/time": () => ({ status: 200, body: { at_ms: Math.round(performance.now()) + 1000 } }),
  [groupRoute]: () => ({ status: 204 }),
};
const readings = (socket: FakeSocket) => socket.sent.filter((m) => m.type === "sync").map((m) => m.reading);
function buffered(video: HTMLVideoElement) {
  Object.defineProperty(video, "readyState", { configurable: true, value: 4 });
  act(() => {
    video.dispatchEvent(new Event("loadedmetadata"));
    video.dispatchEvent(new Event("canplay"));
  });
}

test("a plan opens only a ticketed paused stream, controls the group and keeps sound and track changes local", async () => {
  const play = vi.spyOn(HTMLMediaElement.prototype, "play");
  const sockets = remoteSockets();
  const sent = signedIn(timing);
  start("/");
  const socket = await connected(sockets);
  expect(socket.sent[0]?.synchronized).toBe(true);
  socket.say({ type: "sync", plan });
  const video = await streaming();
  expect(video.autoplay).toBe(false);
  expect(play).not.toHaveBeenCalled();
  await vi.waitFor(() => expect(at.state).toEqual({ synchronized: true }));
  const plays = () => sent.filter((s) => s.route === "POST /api/v1/play");
  expect(plays().map((s) => s.body)).toEqual([
    expect.objectContaining({
      work: "w1",
      device: socket.sent[0]?.device,
      sync_ticket: "private",
      replaces: null,
      start_ms: null,
    }),
  ]);
  buffered(video);
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(
      expect.objectContaining({ state: "ready", revision: 1, ticket: "private", playback: "s1", position_ms: 2300 }),
    ),
  );
  socket.say({ type: "sync", plan: { ...plan, revision: 2, mode: "pause", position_ms: 8000 } });
  socket.say({ type: "sync", plan });
  expect(video.currentTime).toBe(8);
  const user = userEvent.setup();
  await user.keyboard("kln");
  await vi.waitFor(() =>
    expect(sent.filter((s) => s.route === groupRoute).map((s) => s.body)).toEqual([
      { action: "resume" },
      { action: "seek", position_ms: 18000 },
      { action: "next" },
    ]),
  );
  expect(play).not.toHaveBeenCalled();
  expect(video.currentTime).toBe(8);
  socket.say({ type: "command", id: 1, command: { type: "volume", level: 28, muted: true } });
  socket.say({ type: "command", id: 2, command: { type: "tracks", audio: 1, subtitles: null } });
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
  expect(plays()[1]?.body).toMatchObject({ sync_ticket: "private", replaces: "s1", audio: 1, subtitles: null });
  const replacement = (await beside()) as HTMLVideoElement;
  buffered(replacement);
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "ready", revision: 2, playback: "s2" })),
  );
  expect(replacement.volume).toBe(0.28);
  expect(replacement.muted).toBe(true);
  expect(play).not.toHaveBeenCalled();
  socket.say({
    type: "sync",
    plan: { ...plan, revision: 3, mode: "play", at_ms: Math.round(performance.now()) + 3000 },
  });
  socket.drop();
  await vi.waitFor(() => expect(document.querySelector("video")).toBeNull());
  expect(plays()).toHaveLength(2);
  expect(sent.some((s) => s.route.endsWith("/s2/queue"))).toBe(false);
});

test("a lost play answer retries the same private ticket, a refused handoff leaves the first stream in place", async () => {
  const sockets = remoteSockets();
  let n = 0;
  const sent = signedIn({
    ...timing,
    "POST /api/v1/play": () => {
      if (++n === 1) throw new TypeError();
      if (n === 2) return { status: 200, body: { ...decision, session: "s1" } };
      return { status: 410, body: { code: "gone" } };
    },
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  const first = await streaming();
  buffered(first);
  socket.say({ type: "sync", plan: { ...plan, session: "other", ticket: "other-private" } });
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "failed", ticket: "other-private" })),
  );
  socket.say({ type: "sync", plan });
  socket.say({
    type: "sync",
    plan: { ...plan, session: "other", mode: "stop", ticket: null, work: null, revision: 2 },
  });
  expect(screen.getByLabelText("Video")).toBe(first);
  expect(sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body)).toEqual(
    ["private", "private", "other-private"].map((ticket) =>
      expect.objectContaining({ sync_ticket: ticket, replaces: null }),
    ),
  );
  socket.say({ type: "profile", profile: "p-2" });
  await vi.waitFor(() => expect(first.isConnected).toBe(false));
});

test("reloading a synchronized address cannot start an independent play", async () => {
  const sent = signedIn(timing);
  start("/play/w1", { state: { synchronized: true } });
  await vi.waitFor(() => expect(at.current).toBe("/"));
  expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(false);
});

test("a browser unable to adjust playback speed never accepts a plan", async () => {
  vi.spyOn(HTMLMediaElement.prototype, "playbackRate", "set").mockImplementation(() => {});
  const sockets = remoteSockets();
  signedIn();
  start("/");
  const socket = await connected(sockets);
  expect(socket.sent[0]?.synchronized).toBe(false);
});

test("a channel remote leaves this browser available for a visible paused join", () => {
  signedIn(timing);
  openLive("seven", null, "t-kitchen");
  const show = vi.fn();
  const link = connectPlayer("desk", vi.fn(), show, vi.fn());
  try {
    link.receive({ ...plan, mode: "pause" });
    expect(show).toHaveBeenCalledWith(plan.work, false);
    expect(receivingSession()).toBe(plan.session);
    expect(openAddress("channel")).toBe("/live/watch/seven?on=t-kitchen");
  } finally {
    link.close();
    closeLive();
  }
});

test.each(["stop", "play"])("a paused join behind an ordinary movie stays unconfirmed until %s", async (mode) => {
  const sockets = remoteSockets();
  signedIn(timing);
  start("/play/w1");
  const socket = await connected(sockets);
  const first = await streaming();
  buffered(first);
  socket.say({ type: "sync", plan: { ...plan, mode: "pause" } });
  const next = await vi.waitFor(() => {
    const element = document.querySelector<HTMLVideoElement>(".player[hidden] video");
    expect(element?.src).toBeTruthy();
    return element!;
  });
  buffered(next);
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "buffering", playback: "s2" })),
  );
  expect(readings(socket)).not.toContainEqual(expect.objectContaining({ state: "ready" }));
  expect(first.isConnected).toBe(true);
  socket.say({ type: "sync", plan: { ...plan, mode, revision: 2, at_ms: 0 } });
  if (mode === "stop") {
    await vi.waitFor(() => expect(next.isConnected).toBe(false));
    expect(screen.getByLabelText("Video")).toBe(first);
  } else {
    Object.defineProperty(next, "paused", { value: false, configurable: true });
    act(() => void next.dispatchEvent(new Event("playing")));
    await vi.waitFor(() => expect(first.isConnected).toBe(false));
    expect(screen.getByLabelText("Video")).toBe(next);
    expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "playing", playback: "s2" }));
  }
});

test("a second selection keeps the old video until playback, then Next renews the ticket even for the same work", async () => {
  const sockets = remoteSockets();
  const sent = signedIn(timing);
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  const first = await streaming();
  buffered(first);
  const another = { ...plan, session: "second", ticket: "second-private" };
  socket.say({ type: "sync", plan: another });
  const replacement = await vi.waitFor(() => {
    const element = document.querySelector<HTMLVideoElement>(".player[hidden] video");
    expect(element?.src).toBeTruthy();
    return element!;
  });
  socket.say({ type: "command", id: 2, command: { type: "volume", level: 15, muted: true } });
  buffered(replacement);
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "ready", playback: "s2" })),
  );
  expect(first.isConnected).toBe(true);
  socket.say({ type: "sync", plan: { ...another, mode: "play", revision: 2, at_ms: 0 } });
  Object.defineProperty(replacement, "paused", { value: false, configurable: true });
  act(() => void replacement.dispatchEvent(new Event("playing")));
  await vi.waitFor(() => expect(first.isConnected).toBe(false));
  expect(screen.getByLabelText("Video")).toBe(replacement);
  expect(replacement.muted).toBe(true);
  expect(replacement.volume).toBe(0.15);
  socket.say({ type: "sync", plan: { ...another, ticket: "renewed", revision: 3 } });
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(3));
  expect(sent.filter((s) => s.route === "POST /api/v1/play").at(-1)?.body).toMatchObject({
    sync_ticket: "renewed",
    replaces: null,
  });
  socket.say({ type: "sync", plan: { ...another, revision: 2 } });
  socket.say({ type: "sync", plan: { ...another, mode: "unavailable", revision: 4, work: null, ticket: null } });
  await vi.waitFor(() => expect(document.querySelector("video")).toBeNull());
  expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(3);
});

test("a new socket cannot inherit a plan or its in-flight playback answer", async () => {
  let fulfill!: () => void;
  const delayed = new Promise<void>((resolve) => {
    fulfill = resolve;
  });
  const sockets = remoteSockets();
  const sent = signedIn({
    ...timing,
    "POST /api/v1/play": async () => {
      await delayed;
      return { status: 200, body: { ...decision, session: "s1" } };
    },
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(true));
  socket.drop();
  await vi.waitFor(() => expect(sockets.length).toBe(2));
  const next = await connected(sockets);
  socket.say({ type: "sync", plan: { ...plan, mode: "play", revision: 2 } });
  await act(async () => fulfill());
  expect(document.querySelector("video")).toBeNull();
  expect(readings(next)).toHaveLength(0);
  next.say({ type: "sync", plan: { ...plan, ticket: "rejoined" } });
  await screen.findByLabelText("Video");
  expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(2);
});

test.each(["gone", "error"])("a retired stream's %s cannot interrupt the recovered replacement", async (why) => {
  const sockets = remoteSockets();
  let n = 0;
  const sent = signedIn({
    ...timing,
    "POST /api/v1/play": () => {
      if (++n === 2) throw new TypeError();
      return { status: 200, body: { ...decision, session: n === 1 ? "s1" : "s2" } };
    },
    "POST /api/v1/playback/s1/report": () => ({ status: 410, body: { code: "gone" } }),
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  const first = await streaming();
  buffered(first);
  socket.say({ type: "command", id: 1, command: { type: "tracks", audio: 1 } });
  const next = (await beside()) as HTMLVideoElement;
  act(() => void first.dispatchEvent(new Event(why === "gone" ? "pause" : "error")));
  if (why === "gone") await vi.waitFor(() => expect(sent.some((s) => s.route.endsWith("/s1/report"))).toBe(true));
  buffered(next);
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ playback: "s2", state: "ready" })),
  );
  expect(readings(socket)).not.toContainEqual(expect.objectContaining({ state: "failed" }));
  expect(sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body)).toMatchObject([
    { replaces: null },
    { replaces: "s1", audio: 1 },
    { replaces: null, audio: 1, sync_ticket: "private" },
  ]);
});

test("a plan following a profile message waits for that profile and survives its React update", async () => {
  const sockets = remoteSockets();
  let switched = false;
  let release!: () => void;
  const wait = new Promise<void>((r) => (release = r));
  const sent = signedIn({
    ...timing,
    "GET /api/v1/me": async () => {
      if (switched) await wait;
      return { status: 200, body: switched ? kid : me };
    },
  });
  start("/");
  const socket = await connected(sockets);
  switched = true;
  socket.say({ type: "profile", profile: kid.profile.id });
  socket.say({ type: "sync", plan });
  expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(false);
  release();
  buffered(await streaming());
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ playback: "s1", state: "ready" })),
  );
  expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(1);
});

test("preparing can be paused and repeated forward presses accumulate before the next plan", async () => {
  const sockets = remoteSockets();
  const sent = signedIn(timing);
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  const first = await streaming();
  buffered(first);
  expect(screen.getByRole("button", { name: "Next" })).toBeTruthy();
  await userEvent.keyboard("klll");
  const controls = () => sent.filter((s) => s.route === groupRoute).map((s) => s.body);
  await vi.waitFor(() => expect(controls().at(-1)).toEqual({ action: "seek", position_ms: 32300 }));
  expect(controls()[0]).toEqual({ action: "pause" });
  act(() => at.navigate("/"));
  await vi.waitFor(() => expect(at.current).toBe("/"));
  act(() => at.navigate("/play/w1", { state: { resume: true } }));
  await vi.waitFor(() => expect(at.state).toEqual({ synchronized: true }));
  socket.say({ type: "sync", plan: { ...plan, mode: "stop", revision: 2 } });
  await vi.waitFor(() => expect(at.current).toBe("/"));
  expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(1);
});

test("a failed group stop still closes this player", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    ...timing,
    [groupRoute]: () => ({ status: 404, body: { code: "not_found", message: "Gone" } }),
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  buffered(await streaming());
  socket.say({ type: "command", id: 1, command: { type: "stop" } });
  await vi.waitFor(() => expect(document.querySelector("video")).toBeNull());
  expect(sent.find((s) => s.route === groupRoute)?.body).toEqual({ action: "stop" });
});

test("the incoming player starts with the current mute and volume when saving them failed", async () => {
  const sockets = remoteSockets();
  signedIn(timing);
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  const first = await streaming();
  buffered(first);
  const save = Storage.prototype.setItem;
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (this: Storage, key, value) {
    if (key === "bosh.player.volume") throw new Error();
    save.call(this, key, value);
  });
  act(() => {
    socket.say({ type: "command", id: 1, command: { type: "volume", level: 9, muted: true } });
    socket.say({ type: "sync", plan: { ...plan, session: "new", ticket: "new-private" } });
  });
  await vi.waitFor(() => expect(first.muted).toBe(true));
  expect(localStorage.getItem("bosh.player.volume")).toBeNull();
  await vi.waitFor(() => {
    const incoming = document.querySelector<HTMLVideoElement>(".player[hidden] video");
    expect(incoming?.volume).toBe(0.09);
    expect(incoming?.muted).toBe(true);
  });
  socket.say({ type: "sync", plan: { ...plan, session: "new", mode: "stop", revision: 2 } });
  socket.say({ type: "sync", plan: { ...plan, ticket: "renewed", revision: 2 } });
  const renewed = await streaming(first);
  expect(renewed.volume).toBe(0.09);
  expect(renewed.muted).toBe(true);
});

test("a local hls.js gap correction does not seek the group", async () => {
  const sockets = remoteSockets();
  vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("");
  const sent = signedIn({
    ...timing,
    "POST /api/v1/play": () => ({
      status: 200,
      body: { ...decision, method: "remux", session: "s1", url: "/stream.m3u8" },
    }),
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  const video = await streaming();
  buffered(video);
  act(() => void video.dispatchEvent(new Event("seeked")));
  socket.say({ type: "sync", plan: { ...plan, mode: "play", revision: 2, at_ms: 0 } });
  Object.defineProperty(video, "paused", { value: false, configurable: true });
  act(() => {
    video.dispatchEvent(new Event("seeked"));
    video.dispatchEvent(new Event("playing"));
    video.currentTime += 0.1;
    video.dispatchEvent(new Event("seeked"));
  });
  await vi.waitFor(() => expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "playing" })));
  expect(sent.some((s) => s.route === groupRoute)).toBe(false);
});

test("a delayed plan cannot cancel a queued return to that same place", async () => {
  const sockets = remoteSockets();
  let release!: () => void;
  const held = new Promise<void>((resolve) => (release = resolve));
  let count = 0;
  const sent = signedIn({
    ...timing,
    [groupRoute]: async () => {
      if (++count === 2) await held;
      return { status: 204 };
    },
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  buffered(await streaming());
  await userEvent.keyboard("ll");
  await vi.waitFor(() => expect(count).toBe(2));
  await userEvent.keyboard("j");
  socket.say({ type: "sync", plan: { ...plan, revision: 2, position_ms: 12300 } });
  release();
  await vi.waitFor(() => expect(count).toBe(3));
  expect(sent.filter((s) => s.route === groupRoute).map((s) => s.body)).toEqual(
    [12300, 22300, 12300].map((position_ms) => ({ action: "seek", position_ms })),
  );
});

test.each([204, 409])(
  "a focused slider accumulates steps and only a successful Next cancels an unsent seek (%i)",
  async (status) => {
    const sockets = remoteSockets();
    let release!: () => void;
    const held = new Promise<void>((resolve) => (release = resolve));
    let count = 0;
    const sent = signedIn({
      ...timing,
      [groupRoute]: async () => {
        if (++count === 3) await held;
        if (count === 4 && status === 409) return { status, body: { code: "conflict", message: "Nothing follows" } };
        return { status: 204 };
      },
    });
    start("/");
    const socket = await connected(sockets);
    socket.say({ type: "sync", plan });
    buffered(await streaming());
    const controls = () => sent.filter((s) => s.route === groupRoute).map((s) => s.body);
    act(() => screen.getByRole("slider", { name: "Seek" }).focus());
    await userEvent.keyboard("{ArrowRight}{PageUp}");
    await vi.waitFor(() => expect(controls().at(-1)).toEqual({ action: "seek", position_ms: 67300 }));
    await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
    await userEvent.click(screen.getByRole("button", { name: "Next" }));
    await vi.waitFor(() => expect(controls().at(-1)).toEqual({ action: "next" }));
    await act(async () => release());
    if (status === 204) expect(controls()).toHaveLength(4);
    else await vi.waitFor(() => expect(controls().at(-1)).toEqual({ action: "seek", position_ms: 57300 }));
  },
);

test.each([0, 404, 503])(
  "a delayed Stop failure after minimizing leaves the active page alone (%i)",
  async (status) => {
    const sockets = remoteSockets();
    let release!: () => void;
    const held = new Promise<void>((resolve) => (release = resolve));
    const sent = signedIn({
      ...timing,
      [groupRoute]: async () => {
        await held;
        if (status === 0) throw new TypeError();
        return { status, body: { code: "unavailable", message: "Stop failed" } };
      },
    });
    start("/");
    const socket = await connected(sockets);
    socket.say({ type: "sync", plan });
    buffered(await streaming());
    socket.say({ type: "command", id: 1, command: { type: "stop" } });
    await vi.waitFor(() => expect(sent.some((s) => s.route === groupRoute)).toBe(true));
    await act(async () => at.navigate("/works/w1"));
    await screen.findByRole("heading", { name: "Heat" });
    release();
    if (status !== 503) await vi.waitFor(() => expect(document.querySelector("video")).toBeNull());
    else {
      await vi.waitFor(() => expect(document.querySelector(".p-mini-said")?.textContent).toBe("Stop failed"));
      await vi.waitFor(() => expect(document.querySelector("#announce")?.textContent).toBe("Stop failed"));
      expect(document.querySelector("video")).toBeTruthy();
    }
    expect(at.current).toBe("/works/w1");
  },
);

test("when a change never reached the server the original id can still replace the playing stream", async () => {
  const sockets = remoteSockets();
  let n = 0;
  const sent = signedIn({
    ...timing,
    "POST /api/v1/play": () => {
      if (++n === 2) throw new TypeError();
      if (n === 3) return { status: 404, body: { code: "not_found" } };
      return { status: 200, body: { ...decision, session: n === 1 ? "s1" : "s2" } };
    },
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  buffered(await streaming());
  socket.say({ type: "command", id: 1, command: { type: "tracks", audio: 1 } });
  buffered((await beside()) as HTMLVideoElement);
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ playback: "s2", state: "ready" })),
  );
  expect(sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body)).toMatchObject([
    { replaces: null },
    { replaces: "s1" },
    { replaces: null },
    { replaces: "s1", sync_ticket: "private" },
  ]);
});

test("a later profile refresh delivers the newest plan after the first refresh failed", async () => {
  const sockets = remoteSockets();
  forgetRemote();
  takeUp(me.profile.id);
  const show = vi.fn();
  signedIn(timing);
  const close = startRemote({
    account: me.account.id,
    onPlay: vi.fn(),
    onSignedOut: vi.fn(),
    onProfile: async () => false,
    onSynchronized: show,
  });
  try {
    const socket = await connected(sockets);
    socket.say({ type: "profile", profile: kid.profile.id });
    socket.say({ type: "sync", plan });
    await act(async () => {});
    socket.say({ type: "sync", plan: { ...plan, work: "newer", ticket: "other" } });
    expect(show).not.toHaveBeenCalled();
    takeUp(kid.profile.id);
    profileSwitched();
    await vi.waitFor(() => expect(show).toHaveBeenCalledWith("newer", false));
    expect(show).toHaveBeenCalledOnce();
  } finally {
    close();
    forgetTakenUp();
  }
});

test("a socket reconnected before the profile refresh must confirm the switch or be replaced", async () => {
  const sockets = remoteSockets();
  forgetRemote();
  takeUp(me.profile.id);
  const show = vi.fn();
  signedIn(timing);
  const close = startRemote({
    account: me.account.id,
    onPlay: vi.fn(),
    onSignedOut: vi.fn(),
    onProfile: async () => false,
    onSynchronized: show,
  });
  try {
    const old = await connected(sockets);
    vi.useFakeTimers();
    takeUp(kid.profile.id);
    profileSwitched();
    old.say({ type: "sync", plan });
    expect(old.sent.at(-1)?.type).toBe("check");
    await vi.advanceTimersByTimeAsync(1100);
    expect(show).not.toHaveBeenCalled();
    expect(old.closedWith).toBeNull();
    await vi.advanceTimersByTimeAsync(answerWithin - 1100);
    expect(old.closedWith).toBe(1000);
    old.drop(1000);
    await vi.advanceTimersByTimeAsync(1100);
    vi.useRealTimers();
    const fresh = await connected(sockets);
    expect(fresh).not.toBe(old);
    takeUp(me.profile.id);
    profileSwitched();
    takeUp(kid.profile.id);
    profileSwitched();
    expect(fresh.sent.filter((m) => m.type === "check")).toHaveLength(2);
    fresh.say({ type: "sync", plan });
    await vi.waitFor(() => expect(show).toHaveBeenCalledWith("w1", false));
  } finally {
    close();
    forgetTakenUp();
  }
});

test("a refused Cancel is visible on the active starting card", async () => {
  const sockets = remoteSockets();
  let release!: () => void;
  const held = new Promise<void>((resolve) => (release = resolve));
  signedIn({
    ...timing,
    [groupRoute]: () => ({ status: 503, body: { code: "unavailable", message: "Stop failed" } }),
    "POST /api/v1/play": async () => {
      await held;
      return { status: 200, body: { ...decision, session: "s1" } };
    },
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  await userEvent.click(await screen.findByRole("button", { name: /Cancel and go back/ }));
  await vi.waitFor(() =>
    expect(document.querySelector(".p-starting[role=status]")?.textContent).toContain("Stop failed"),
  );
  release();
  await streaming();
});

test("a delayed 404 on Stop only removes the old group", async () => {
  const sockets = remoteSockets();
  let release!: () => void;
  const held = new Promise<void>((resolve) => (release = resolve));
  const sent = signedIn({
    ...timing,
    [groupRoute]: async () => {
      await held;
      return { status: 404, body: { code: "not_found", message: "Gone" } };
    },
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "sync", plan });
  const first = await streaming();
  buffered(first);
  socket.say({ type: "command", id: 1, command: { type: "stop" } });
  await vi.waitFor(() => expect(sent.some((s) => s.route === groupRoute)).toBe(true));
  socket.say({ type: "sync", plan: { ...plan, session: "other", ticket: "other-private" } });
  await vi.waitFor(() => expect(document.querySelector(".player[hidden] video")).toBeTruthy());
  release();
  await vi.waitFor(() => expect(first.isConnected).toBe(false));
  expect(document.querySelector(".player[hidden] video")).toBeTruthy();
});

test("an ordinary player's explicit mute follows a group handoff and Next without storage", async () => {
  const sockets = remoteSockets();
  signedIn(timing);
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0 } });
  const first = await streaming();
  const save = Storage.prototype.setItem;
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (this: Storage, key, value) {
    if (key === "bosh.player.volume") throw new Error();
    save.call(this, key, value);
  });
  socket.say({ type: "command", id: 2, command: { type: "volume", level: 9, muted: true } });
  socket.say({ type: "sync", plan });
  const incoming = await vi.waitFor(() => {
    const element = document.querySelector<HTMLVideoElement>(".player[hidden] video");
    expect(element?.src).toBeTruthy();
    return element!;
  });
  buffered(incoming);
  await vi.waitFor(() => expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "ready" })));
  socket.say({ type: "sync", plan: { ...plan, mode: "play", revision: 2, at_ms: 0 } });
  Object.defineProperty(incoming, "paused", { value: false, configurable: true });
  act(() => void incoming.dispatchEvent(new Event("playing")));
  await vi.waitFor(() => expect(first.isConnected).toBe(false));
  socket.say({ type: "sync", plan: { ...plan, ticket: "renewed", revision: 3 } });
  const next = await streaming(incoming);
  expect(next.muted).toBe(true);
  expect(next.volume).toBe(0.09);
});

const groupsPath = "/api/v1/playback/groups";
const sessionsPath = "/api/v1/playback/synchronized-sessions";
const hereDevice = { id: "t-self", name: "Desk", apple_tv: false, available: true, synchronized: true };
const room = { ...hereDevice, id: "room", name: "Study" };
const television = { ...room, id: "tv", apple_tv: true, name: "Den" };
const legacy = { id: "old", name: "Old player", available: true, apple_tv: false };
const movieNight = { id: "group", name: "Movie night", version: 7, hidden: 0, members: [room, television] };
const currentSession = {
  id: "shared",
  work: "w1",
  at_ms: 10,
  position_ms: 600,
  mode: "play",
  members: [
    { target: "room", status: "in_sync" },
    { target: "tv", status: "in_sync" },
  ],
  saved_group: { id: "group", name: "Movie night" },
};

async function groupMenu(listing: components["schemas"]["DeviceGroups"], more: Record<string, Route> = {}) {
  const sockets = remoteSockets();
  const sent = signedIn({
    ["GET " + groupsPath]: () => ({ status: 200, body: listing }),
    ...more,
  });
  const user = userEvent.setup();
  const { client } = start("/works/w1");
  const socket = await connected(sockets, [
    { ...laptop, id: "room", name: "Study", state: { playing: "idle" } },
    { ...laptop, id: "tv", name: "Den", kind: "airplay", state: { playing: "idle" } },
  ]);
  const press = async (name: string | RegExp) => user.click(await screen.findByRole("button", { name }));
  await press(/^Casting and remote/);
  await settled(client);
  const check = async (name: RegExp) => user.click(await screen.findByRole("checkbox", { name }));
  return { press, check, user, sent, socket, client };
}

test("a limited profile can choose timed players in order, including this browser, without saving or sending Play", async () => {
  let sentStart = false;
  const { press, check, user, sent, socket } = await groupMenu(
    { can_edit: false, devices: [hereDevice, room, television, legacy], groups: [movieNight] },
    {
      ["POST " + sessionsPath]: () => ({ status: 201, body: currentSession }),
      ["GET " + sessionsPath]: () => ({
        status: 200,
        body: sentStart
          ? [
              {
                ...currentSession,
                saved_group: null,
                members: [
                  { target: "tv", status: "in_sync" },
                  { target: "t-self", status: "in_sync" },
                ],
              },
            ]
          : [],
      }),
    },
  );
  expect(screen.queryByRole("button", { name: "Edit Movie night" })).toBeNull();
  await press("Select multiple devices");
  expect(await screen.findByRole("button", { name: "Back to Casting" })).toBe(document.activeElement);
  expect(screen.queryByText("Old player")).toBeNull();
  expect(screen.queryByRole("button", { name: "Save group" })).toBeNull();
  await check(/Den/);
  await check(/This browser/);
  await press("Use 2 devices");
  await user.keyboard("{Escape}");
  sentStart = true;
  await press("Play on 2 devices");
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST " + sessionsPath)?.body).toEqual({
      members: ["tv", "t-self"],
      work: "w1",
      start_ms: 0,
    }),
  );
  expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(false);
  expect(commands(socket)).toHaveLength(0);
  expect(await screen.findByRole("button", { name: "Pause on 2 devices" })).toBeTruthy();
});

test("Back restores the draft and the opener. A taken name stays beside its field. Saving alone does not play", async () => {
  const listing = { can_edit: true, devices: [hereDevice, room, television], groups: [movieNight] };
  const { press, check, user, sent } = await groupMenu(listing, {
    ["POST " + groupsPath]: () => {
      const saved = { ...movieNight, id: "new-id", name: "Weekends", members: [room, hereDevice] };
      listing.groups.push(saved);
      return { status: 201, body: saved };
    },
  });
  await press("Select multiple devices");
  await check(/Study/);
  await check(/This browser/);
  await press("Save group");
  const field = await screen.findByRole("textbox", { name: "Group name" });
  expect(document.activeElement).toBe(field);
  await user.type(field, " MOVIE night ");
  expect(screen.getByText(/That name is taken/)).toBeTruthy();
  await user.keyboard("{Escape}");
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Save group" }));
  await press("Save group");
  const again = screen.getByRole("textbox", { name: "Group name" });
  await user.clear(again);
  await user.type(again, "Weekends{Enter}");
  const saved = await screen.findByRole("button", { name: /^Weekends/ });
  await vi.waitFor(() => expect(document.activeElement).toBe(saved));
  expect(sent.find((s) => s.route === "POST " + groupsPath)?.body).toEqual({
    name: "Weekends",
    members: ["room", "t-self"],
  });
  expect(sent.some((s) => s.route === "POST " + sessionsPath)).toBe(false);
});

test("a partial group confirms one available member, keeps its version and never includes a returning player", async () => {
  const group = { ...movieNight, members: [room, { ...television, available: false }] };
  const { press, user, sent } = await groupMenu(
    { can_edit: false, devices: [room, hereDevice], groups: [group] },
    {
      ["POST " + sessionsPath]: () => ({ status: 409, body: { code: "conflict", message: "Changed" } }),
    },
  );
  await press(/^Movie night/);
  expect(await screen.findByText("Offline")).toBeTruthy();
  await press("Use 1 device");
  expect(await screen.findByText(/Just this time · 1 device/)).toBeTruthy();
  await user.keyboard("{Escape}");
  group.members = [room, television];
  await press("Play on Movie night");
  expect(await screen.findByText(/This group changed/)).toBeTruthy();
  expect(sent.find((s) => s.route === "POST " + sessionsPath)?.body).toEqual({
    work: "w1",
    members: ["room"],
    group: "group",
    version: 7,
    start_ms: 0,
  });
  expect(sent.some((s) => s.route === "POST /api/v1/play")).toBe(false);
});

test("editing keeps hidden members, permits offline removal, and confirms deletion by name and version", async () => {
  const group = { ...movieNight, hidden: 1, members: [room, { ...television, available: false }] };
  const listing = { can_edit: true, devices: [room, hereDevice], groups: [group] };
  const { press, check, user, sent } = await groupMenu(listing, {
    ["PATCH " + groupsPath + "/group"]: () => {
      const edited = { ...group, members: [room], version: 8 };
      listing.groups = [edited];
      return { status: 200, body: edited };
    },
    ["DELETE " + groupsPath + "/group"]: () => {
      listing.groups = [];
      return { status: 204 };
    },
  });
  await press("Edit Movie night");
  expect(await screen.findByText(/hidden and stays/)).toBeTruthy();
  await check(/Den/);
  await press("Save changes");
  await press("Edit Movie night");
  expect(sent.find((s) => s.route.startsWith("PATCH " + groupsPath))?.body).toEqual({
    version: 7,
    name: "Movie night",
    add: [],
    remove: ["tv"],
  });
  await press("Delete group");
  expect(screen.getByText(/Delete “Movie night”/)).toBeTruthy();
  await user.keyboard("{Escape}");
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Delete group" }));
  await press("Delete group");
  await press("Delete group");
  await vi.waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Select multiple devices" })),
  );
  expect(sent.find((s) => s.route.startsWith("DELETE " + groupsPath))?.url.search).toBe("?version=8");
});

test("another tab sees the name at startup even after a rename. No queue titles or TV mute without support", async () => {
  const { press, sent, user, socket } = await groupMenu(
    { can_edit: false, devices: [room, television, hereDevice], groups: [{ ...movieNight, name: "Weekends" }] },
    {
      ["GET " + sessionsPath]: () => ({ status: 200, body: [currentSession] }),
      ["POST " + sessionsPath + "/shared"]: () => ({ status: 204 }),
    },
  );
  socket.say({
    type: "target",
    target: { ...laptop, id: "room", name: "Study", state: { ...laptop.state, volume: { level: 14, muted: false } } },
  });
  expect(await screen.findByRole("button", { name: "Pause Heat on Movie night" })).toBeTruthy();
  await press(/2 devices · In sync/);
  expect(await screen.findByText(/Sound on TV/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Mute Den" })).toBeNull();
  await press("Mute Study");
  await press("Apply changes");
  await vi.waitFor(() =>
    expect(commands(socket).at(-1)).toMatchObject({ target: "room", command: { type: "volume", muted: true } }),
  );
  socket.say({ type: "done", id: commands(socket).at(-1)!.id });
  await screen.findByText("Now playing");
  expect(sent.some((s) => s.route.endsWith("/queue"))).toBe(false);
  await user.keyboard("{Escape}");
});

test("replace a playing device only after the new member joins, leaving the saved group alone", async () => {
  const route = "POST " + sessionsPath + "/shared";
  let members = currentSession.members;
  const { press, check, sent } = await groupMenu(
    { can_edit: false, devices: [room, television, hereDevice], groups: [movieNight] },
    {
      ["GET " + sessionsPath]: () => ({ status: 200, body: [{ ...currentSession, members }] }),
      [route]: (body) => {
        const { action, target } = body as { action: string; target: string };
        members =
          action === "join"
            ? [...members, { target, status: "catching_up" }]
            : members.filter((m) => m.target !== target);
        return { status: 204 };
      },
    },
  );
  await press(/2 devices · In sync/);
  await check(/Den/);
  await check(/This browser/);
  await press("Apply changes");
  expect(await screen.findByRole("button", { name: /2 devices · Catching up/ })).toBeTruthy();
  expect(sent.filter((r) => r.route === route).map((r) => r.body)).toEqual([
    { action: "join", target: "t-self" },
    { action: "leave", target: "tv" },
  ]);
  expect(sent.some((r) => r.route.startsWith("PATCH " + groupsPath))).toBe(false);
});

test("losing edit permission while naming a group discards its controls and offers Back", async () => {
  const listing = { can_edit: true, devices: [room, hereDevice], groups: [movieNight] };
  const { press, client, sent } = await groupMenu(listing);
  await press("Edit Movie night");
  await screen.findByRole("textbox", { name: "Group name" });
  listing.can_edit = false;
  await act(() => client.invalidateQueries({ queryKey: ["playback-groups"] }));
  await screen.findByText(/This group changed/);
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Back to Casting" }));
  await press("Back to Casting");
  expect(screen.queryByRole("button", { name: "Edit Movie night" })).toBeNull();
  expect(sent.some((r) => r.route.startsWith("PATCH " + groupsPath))).toBe(false);
});

test("an ended session keeps the playing devices heading and can no longer be changed", async () => {
  let playing = true;
  const { press, client } = await groupMenu(
    { can_edit: true, devices: [room, television], groups: [] },
    { ["GET " + sessionsPath]: () => ({ status: 200, body: playing ? [currentSession] : [] }) },
  );
  await press(/2 devices · In sync/);
  await screen.findByRole("button", { name: "Apply changes" });
  playing = false;
  await act(() => client.invalidateQueries({ queryKey: ["synchronized-sessions"] }));
  await screen.findByText(/The playing devices changed/);
  expect(screen.getByRole("heading", { name: "Playing devices" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Apply changes" })).toBeNull();
});

test("a playing member on another profile can leave, while a player busy in another session cannot join", async () => {
  let live = currentSession;
  const { press, check, sent } = await groupMenu(
    { can_edit: false, devices: [room, hereDevice], groups: [] },
    {
      ["GET " + sessionsPath]: () => ({
        status: 200,
        body: [live, { ...currentSession, id: "other", members: [{ target: hereDevice.id, status: "in_sync" }] }],
      }),
      ["POST " + sessionsPath + "/shared"]: () => {
        live = { ...currentSession, members: [currentSession.members[0]!] };
        return { status: 204 };
      },
    },
  );
  await press(/2 devices · In sync/);
  await check(/Den/);
  expect(screen.queryByRole("checkbox", { name: /This browser/ })).toBeNull();
  await press("Apply changes");
  await screen.findAllByText("Now playing");
  expect(sent.find((r) => r.route.endsWith("/shared"))?.body).toEqual({ action: "leave", target: "tv" });
});

test("a transient poll error while naming keeps the selection and draft", async () => {
  let failed = false;
  const listing = { can_edit: true, devices: [room, hereDevice], groups: [] };
  const { press, check, client, user } = await groupMenu(listing, {
    ["GET " + groupsPath]: () =>
      failed ? { status: 503, body: { message: "Busy", code: "busy" } } : { status: 200, body: listing },
  });
  await press("Select multiple devices");
  await check(/This browser/);
  await check(/Study/);
  await press("Save group");
  const field = await screen.findByRole("textbox", { name: "Group name" });
  await user.type(field, "Friday");
  failed = true;
  await act(() => client.invalidateQueries({ queryKey: ["playback-groups"] }));
  expect((screen.getByRole("textbox", { name: "Group name" }) as HTMLInputElement).value).toBe("Friday");
});

test("a temporary socket loss never redirects a group play to this browser", async () => {
  const { press, socket, user } = await groupMenu({
    can_edit: true,
    devices: [room, television],
    groups: [movieNight],
  });
  await press(/^Movie night/);
  await user.keyboard("{Escape}");
  socket.drop();
  expect(await screen.findByRole("button", { name: "Play on Movie night" })).toBeTruthy();
});

test("the checklist returns keyboard focus to Select multiple after Back", async () => {
  const { press, user } = await groupMenu({ can_edit: true, devices: [hereDevice, room], groups: [] });
  await press("Select multiple devices");
  await vi.waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Back to Casting" })));
  await user.keyboard("{Tab}");
  expect(document.activeElement?.textContent).toBe("Done");
  await user.keyboard("{Tab}");
  expect(document.activeElement).toBe(screen.getByRole("checkbox", { name: /This browser/ }));
  await user.keyboard(" {Tab} ");
  expect(screen.getByRole("button", { name: "Use 2 devices" }).hasAttribute("disabled")).toBe(false);
  await user.keyboard("{Escape}");
  await vi.waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Select multiple devices" })),
  );
});

test("losing a receiver after handoff never stops the other members still starting", async () => {
  const sockets = remoteSockets();
  let release!: () => void;
  const loaded = new Promise<void>((done) => (release = done));
  let started = false;
  const session = {
    ...currentSession,
    id: plan.session,
    members: [...currentSession.members, { target: hereDevice.id, status: "in_sync" }],
  };
  const sent = signedIn({
    ...timing,
    ["GET " + groupsPath]: () => ({
      status: 200,
      body: { can_edit: true, groups: [], devices: [hereDevice, room, television] },
    }),
    ["POST " + sessionsPath]: () => {
      started = true;
      return { status: 201, body: session };
    },
    ["GET " + sessionsPath]: async () => {
      if (!started) return { status: 200, body: [] };
      await loaded;
      return { status: 200, body: [session] };
    },
  });
  start("/");
  const socket = await connected(sockets);
  socket.say({ type: "command", id: 1, command: { type: "play", work: "w1", title: "Heat", start_ms: 0 } });
  const first = await streaming();
  act(() => chooseGroup({ once: true, members: [hereDevice.id, room.id, television.id] }));
  await vi.waitFor(() => expect(currentRemote().group?.session).toBe(plan.session));
  socket.say({ type: "sync", plan });
  const incoming = await vi.waitFor(() => {
    const element = document.querySelector<HTMLVideoElement>(".player[hidden] video");
    expect(element?.src).toBeTruthy();
    return element!;
  });
  buffered(incoming);
  await vi.waitFor(() => expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "ready" })));
  socket.say({ type: "sync", plan: { ...plan, mode: "play", revision: 2, at_ms: 0 } });
  Object.defineProperty(incoming, "paused", { value: false, configurable: true });
  act(() => void incoming.dispatchEvent(new Event("playing")));
  await vi.waitFor(() => expect(first.isConnected).toBe(false));
  socket.drop();
  release();
  await vi.waitFor(() => expect(currentRemote().group?.starting).toBeUndefined());
  expect(sent.filter((r) => r.route === groupRoute)).toEqual([]);
});

test.each(["stop", "release"])("the advertised tab attaches to its playing element through %s", async (end) => {
  const sockets = remoteSockets();
  const sent = signedIn(timing);
  start("/play/w1");
  const socket = await connected(sockets);
  const video = await streaming();
  buffered(video);
  const hello = socket.sent[0]!;
  expect(hello.attachment).toBe(true);
  const plays = () => sent.filter((s) => s.route === "POST /api/v1/play");
  expect(plays()[0]?.body).toMatchObject({ tab: hello.tab });
  const from = performance.now();
  Object.defineProperties(video, {
    paused: { configurable: true, value: false },
    currentTime: { configurable: true, get: () => 90 + (performance.now() - from) / 1000 },
  });
  const pause = vi.spyOn(video, "pause");
  const play = vi.spyOn(video, "play");
  act(() => {
    video.dispatchEvent(new Event("playing"));
  });
  socket.say({ type: "sample", request: "fresh", playback: "s1", copy: "c1" });
  await vi.waitFor(() => expect(socket.sent.some((m) => m.type === "sample")).toBe(true));
  const point = socket.sent.find((m) => m.type === "sample")!;
  const attached = { ...plan, mode: "play", attached: "s1", position_ms: point.position_ms, at_ms: point.at_ms };
  socket.say({ type: "sync", plan: attached });
  await vi.waitFor(() =>
    expect(readings(socket)).toContainEqual(expect.objectContaining({ state: "playing", playback: "s1" })),
  );
  await userEvent.setup().keyboard("k");
  await vi.waitFor(() =>
    expect(sent.filter((s) => s.route === groupRoute).map((s) => s.body)).toEqual([{ action: "pause" }]),
  );
  if (end === "stop") {
    socket.say({ type: "sync", plan: { ...attached, mode: "stop", ticket: null, work: null, revision: 2 } });
    await vi.waitFor(() => expect(at.current).toBe("/"));
    expect(plays()).toHaveLength(1);
    return;
  }
  socket.say({ type: "sync", plan: { ...attached, release: true, revision: 2 } });
  await vi.waitFor(() => expect(video.autoplay).toBe(true));
  expect(plays()).toHaveLength(1);
  expect(document.querySelector("video")).toBe(video);
  expect(pause).not.toHaveBeenCalled();
  expect(play).not.toHaveBeenCalled();
  expect(at.state).not.toEqual({ synchronized: true });
});
