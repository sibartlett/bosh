// Casting a channel (specs/web.md#live-tv, "Casting a channel"): Watch goes
// where Play goes, the player's cast button moves the channel, the player
// becomes the device's remote (channel up and down, Stop, volume on Google
// Cast only, no pause), the guide marks the channel, the cast menu lists it
// with its own controls, "No connection free" for the device with Take
// over, the four stopped cards, and casting in TV mode.
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { closeLive } from "../player/store";
import { chooseGroup, chooseTarget, currentRemote, type Target } from "../remote/socket";
import {
  ARABIC,
  at,
  events,
  HEBREW,
  leftToRight,
  me,
  remoteSockets,
  serve,
  start,
  type Answer,
  type FakeSocket,
  playsStreams,
  type Handler,
  type Route,
} from "../testing";
import { editFocused } from "../ui/testing";
import { DROPPED_WITHIN_MS, forgetCastStops, noteCastStopped } from "./cast";
import { playHls } from "./player/stream";
import { groupDevices, sessionStart, livePlan, preparingGroup, playingGroup } from "./testing";
import { LIST_WITHIN_MS } from "../player/layer";

vi.mock("./player/synchronized", () => ({
  followChannel: () => ({
    close: vi.fn(),
    behind: () => 0,
    seekBehind: () => Promise.reject(new Error("Seek refused.")),
  }),
}));

vi.mock("./player/stream", async (original) => {
  const real = await original<typeof import("./player/stream")>();
  const stream = () => ({ close: vi.fn(), behind: () => 0, seekBehind: vi.fn() });
  return { ...real, playTs: vi.fn(stream), playHls: vi.fn(stream) };
});

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([
  pages.live(),
  import("./player/LivePlayer"),
  import("./player/CastRemote"),
  import("./CastNowPlaying"),
]);

const channel = (n: number) => ({
  id: `ch${n}`,
  name: n === 101 ? "Seven" : n === 102 ? "Nine" : `Channel ${n}`,
  number: String(n),
  logo: false,
  offline: false,
  favorite: false,
  group: "g1",
  quality: "hd",
});

const program = (title: string, from: number, minutes: number) => ({
  title,
  start: from,
  stop: from + minutes * 60_000,
  categories: [],
  movie: false,
  live: false,
  new: false,
});

function rows(url: URL) {
  const from = Number(url.searchParams.get("cursor") ?? "0");
  const limit = Number(url.searchParams.get("limit") ?? "50");
  const q = url.searchParams.get("q");
  const now = Date.now() - 10 * 60_000;
  const all = [101, 102, 103].map((n) => ({
    channel: channel(n),
    programs: [program(`Show ${n}`, now, 60), program(`Later ${n}`, now + 60 * 60_000, 30)],
  }));
  const only = url.searchParams.get("channel");
  const found = only
    ? all.filter((r) => r.channel.id === only)
    : q
      ? all.filter((r) => r.channel.number === q || r.channel.name === q)
      : all;
  return { rows: found.slice(from, from + limit), total: found.length, next: null };
}

const seven = { id: "ch101", name: "Seven", number: "101" };
const nine = { id: "ch102", name: "Nine", number: "102" };
const kitchen = {
  id: "t-kitchen",
  name: "Kitchen TV",
  kind: "google_cast",
  can: ["play", "pause", "seek", "stop", "volume"],
  reachable: true,
  state: { playing: "idle" },
};
const den = {
  id: "t-den",
  name: "Living Room Apple TV",
  kind: "airplay",
  can: ["play", "pause", "seek", "stop"],
  reachable: true,
  state: { playing: "idle" },
};
const self = {
  id: "t-self",
  name: "This one",
  kind: "player",
  can: ["play"],
  reachable: true,
  state: { playing: "idle" },
};
/** A device playing a channel this profile cast. */
const playing = (target: object, on: typeof seven & { session?: string } = seven) => ({
  ...target,
  state: { playing: "playing", title: `${on.number} ${on.name}`, channel: on, volume: { level: 40, muted: false } },
});

/** The server's word that 101 stopped on the kitchen's TV. */
const stopOf = (why: object) => ({
  session: "c1",
  device: "t-kitchen",
  device_name: "Kitchen TV",
  channel: seven,
  ...why,
});

const watching = {
  session: "s1",
  delivery: "hls",
  stream: "/api/v1/live/sessions/s1/stream.ts",
  hls: "/api/v1/live/sessions/s1/index.m3u8",
  state: {
    session: "s1",
    channel: seven,
    delivery: "hls",
    state: "playing",
    behind_ms: 0,
    held_ms: 0,
    failing_over: false,
    connected: true,
    now: null,
  },
};

function signedIn(routes: Record<string, Route> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/server/settings": () => ({ status: 200, body: { name: "Bosh", country: "GB", language: "en" } }),
    "GET /api/v1/live/groups": () => ({
      status: 200,
      body: {
        favorites: 0,
        recent: 0,
        items: [{ id: "g1", name: "Entertainment", channels: 3, pinned: false, region: null, start_here: false }],
      },
    }),
    "GET /api/v1/live/start": () => ({
      status: 200,
      body: { favorites: false, recent: false, groups: [], pinned: false },
    }),
    "GET /api/v1/live/guide": (_, url) => ({ status: 200, body: rows(url) }),
    "GET /api/v1/live/channels": (_, url) => ({
      status: 200,
      body: { items: rows(url).rows.map((r) => r.channel), total: 3 },
    }),
    "GET /api/v1/live/channels/place": (_, url) => ({
      status: 200,
      body: { place: Number(url.searchParams.get("number")) - 101 },
    }),
    "GET /api/v1/cast/devices": () => ({
      status: 200,
      body: { status: { casting: true, reachable: true, docker_bridge: false }, devices: [] },
    }),
    "POST /api/v1/live/sessions/s1/report": () => ({ status: 200, body: watching.state }),
    "DELETE /api/v1/live/sessions/s1": () => ({ status: 204 }),
    "DELETE /api/v1/cast/*": () => ({ status: 204 }),
    ...routes,
  });
}

async function connected(sockets: FakeSocket[], targets: unknown[]): Promise<FakeSocket> {
  await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  listing = socket;
  socket.accept();
  socket.say({ type: "targets", targets: [...targets, self] });
  socket.say({ type: "announced", id: "t-self" });
  return socket;
}

/** Play (and Watch) go to `target`, as chosen in the cast menu. */
function playGoesTo(target: unknown) {
  act(() => chooseTarget(target as Target));
}

/** A rule of a series, to change. */
const silo = {
  id: "r1",
  profile: "p",
  profile_name: "Sam",
  library: "lib-tv",
  movie: false,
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

/** What a cast asked for, without the name a remote's goes by, which is new each time. */
function asCast(asked: { body?: unknown } | undefined) {
  const { id, ...cast } = asked!.body as { id?: string };
  if (id !== undefined) expect(id).toMatch(/^[0-9a-f-]{36}$/);
  return cast;
}

/** The Stops a socket was sent, in order. */
const stopsSent = (socket: FakeSocket) =>
  socket.sent.filter((m) => m.type === "command" && (m.command as { type: string }).type === "stop");
/** Answers a socket's last Stop: `done`, or as one that didn't stop the device. */
const stopAnswered = (socket: FakeSocket) => act(() => socket.say({ type: "done", id: stopsSent(socket).at(-1)!.id }));
const BUSY = "It's busy. Try again.";
const stopRefused = (socket: FakeSocket, code = "unavailable", message = BUSY) =>
  act(() => socket.say({ type: "error", id: stopsSent(socket).at(-1)!.id, code, message }));

/** The socket the devices are listed over (`connected`). */
let listing: FakeSocket;
/**
 * The answer that `device` plays `on`. As the server does, the device is
 * listed as playing it first: left idle, the remote closes 2 seconds on.
 */
function started(on = seven, device = "t-kitchen") {
  const target = currentRemote().targets.find((t) => t.id === device);
  if (target) listing.say({ type: "target", target: playing(target, { ...on, session: "c1" }) });
  return {
    status: 200,
    body: { session: "c1", device, channel: { ...on, logo: false, offline: false, group: null } },
  };
}
/** Casting to a device that wants a PIN (`den`), until it's paired. */
function wantsPin(): Record<string, Handler> {
  let paired = false;
  return {
    "POST /api/v1/cast/channel": () =>
      paired
        ? started(seven, "t-den")
        : {
            status: 409,
            body: {
              code: "pairing_needed",
              message: "It wants a PIN.",
              details: { device: { name: "Living Room Apple TV" } },
            },
          },
    "POST /api/v1/cast/devices/t-den/pin": () => ({ status: 204 }),
    "POST /api/v1/cast/devices/t-den/pairing": () => {
      paired = true;
      return { status: 204 };
    },
  };
}
const busy = (on = seven) => ({
  status: 409,
  body: {
    code: "no_connection_free",
    message: "No connection is free.",
    details: {
      channel: on,
      connections: [
        {
          connection: "k1",
          provider: "Northwind IPTV",
          channel: nine,
          recording: false,
          viewers: [{ name: "Alex", device: "Bedroom TV", small: false, starting: false }],
          people: 1,
          yours: false,
          can_take_over: true,
        },
      ],
    },
  },
});

beforeEach(() => {
  playsStreams();
});

afterEach(() => {
  act(() => closeLive());
  act(() => forgetCastStops());
  document.documentElement.classList.remove("tv");
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  forgetShellShown();
});

test("while Play goes to a Google Cast device, Watch casts there and the player is its remote", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/cast/channel": () => started() });
  start("/live");
  const socket = await connected(sockets, [kitchen, den]);
  playGoesTo(kitchen);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven on Kitchen TV" }));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(true));
  expect(asCast(sent.find((s) => s.route === "POST /api/v1/cast/channel"))).toEqual({
    device: "t-kitchen",
    channel: "ch101",
  });
  // Nothing plays here.
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  expect(screen.getByText("Kitchen TV", { selector: ".lv-onair-device" })).toBeTruthy();
  expect(screen.getByText("Kitchen TV plays from live, with no pause or rewind.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Watch here to pause" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Playing on Kitchen TV: choose where it plays" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Stop Seven on Kitchen TV" })).toBeTruthy();
  // No pause, no seeking, no buffer bar.
  expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
  expect(screen.queryByRole("slider", { name: "Pause buffer" })).toBeNull();
  // The device's own volume.
  const volume = await screen.findByRole("slider", { name: "Kitchen TV's volume" });
  fireEvent.change(volume, { target: { value: "60" } });
  await vi.waitFor(() =>
    expect(socket.sent.some((m) => m.type === "command" && (m.command as { type: string }).type === "volume")).toBe(
      true,
    ),
  );
  expect(
    socket.sent.find((m) => m.type === "command" && (m.command as { type: string }).type === "volume"),
  ).toMatchObject({ target: "t-kitchen", command: { type: "volume", level: 60 } });
  // Space says why it does nothing.
  fireEvent.keyDown(document.body, { key: " " });
  expect(
    await screen.findByText("Kitchen TV plays from live, with no pause or rewind. To pause, choose Watch here."),
  ).toBeTruthy();
  // Stop frees the connection and closes the remote.
  await userEvent.click(screen.getByRole("button", { name: "Stop Seven on Kitchen TV" }));
  const stop = socket.sent.find((m) => m.type === "command" && (m.command as { type: string }).type === "stop");
  expect(stop).toMatchObject({ target: "t-kitchen" });
  socket.say({ type: "done", id: stop!.id as number });
  await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
});

/** One of the account's own players, which takes no channel. */
const mac = {
  id: "t-mac",
  name: "Office Mac",
  kind: "player",
  device: "d-mac",
  can: ["play", "pause", "seek", "stop"],
  reachable: true,
  state: { playing: "idle" },
};
const NOT_SENT = "Channels can't be sent to Office Mac, so this one plays here.";
const watches = (n: number): Record<string, Route> => ({
  [`POST /api/v1/live/channels/ch${n}/watch`]: () => ({ status: 200, body: watching }),
});
/** The picture comes, of the stream opened last. */
const pictureComes = async (streams: number) => {
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(streams));
  act(() => vi.mocked(playHls).mock.lastCall![2].onWaiting(false));
};
const spoken = () => document.querySelector(".lv-player > [aria-live]")!.textContent;

test("Watch while Play goes to one of the account's players plays here and says why once, until Play goes elsewhere", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  signedIn({ ...watches(101), ...watches(102), ...watches(103) });
  start("/live");
  await connected(sockets, [kitchen, mac]);
  playGoesTo(mac);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  // Not before there's a picture: it might not play at all.
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1));
  expect(screen.queryByText(NOT_SENT)).toBeNull();
  await pictureComes(1);
  // Seen in the corner, and read out from the player's own live region alone.
  const note = await screen.findByText(NOT_SENT, { selector: ".p-notice" });
  expect(note.closest("[role=status], [aria-live]")).toBeNull();
  expect(spoken()).toBe(NOT_SENT);

  // Left small, it's still there to read.
  await user.click(screen.getByRole("button", { name: /^Leave the player/ }));
  expect(await screen.findByText(NOT_SENT, { selector: ".p-mini-said" })).toBeTruthy();

  // The next channel doesn't say it again.
  await user.click(await screen.findByRole("link", { name: "Watch 102 Nine" }));
  await pictureComes(2);
  expect(screen.queryByText(NOT_SENT)).toBeNull();
  expect(spoken()).toBe("");

  // Sent there anew, it's said again, at once.
  await user.click(screen.getByRole("button", { name: /^Leave the player/ }));
  playGoesTo(null);
  playGoesTo(mac);
  expect(await screen.findByText(NOT_SENT, { selector: ".p-mini-said" })).toBeTruthy();
  await user.click(await screen.findByRole("link", { name: "Watch 103 Channel 103" }));
  await pictureComes(3);
  expect(screen.queryByText(NOT_SENT)).toBeNull();
});

// Play sent there while a channel plays here: it can't go, so it says so then (#482).
test.each(["whole", "small"])(
  "Play sent to one of the account's players while a channel plays here, %s, says why it stays",
  async (as) => {
    vi.mocked(playHls).mockClear();
    const sockets = remoteSockets();
    const sent = signedIn(watches(101));
    start("/live");
    const socket = await connected(sockets, [kitchen, mac]);
    await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
    await pictureComes(1);
    if (as === "small") await userEvent.click(screen.getByRole("button", { name: /^Leave the player/ }));
    expect(screen.queryByText(NOT_SENT)).toBeNull();
    playGoesTo(mac);
    const said = as === "small" ? ".p-mini-said" : ".p-notice";
    expect(await screen.findByText(NOT_SENT, { selector: said })).toBeTruthy();
    expect(spoken()).toBe(NOT_SENT);
    // It plays on here, and nothing was sent.
    expect(socket.sent.some((m) => m.type === "command")).toBe(false);
    expect(sent.some((s) => s.route === "DELETE /api/v1/live/sessions/s1")).toBe(false);
  },
);

test("Play sent to one of the account's players as a channel starts here is said once there's a picture", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  signedIn(watches(101));
  start("/live");
  await connected(sockets, [mac]);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1));
  playGoesTo(mac);
  expect(screen.queryByText(NOT_SENT)).toBeNull();
  await pictureComes(1);
  expect(await screen.findByText(NOT_SENT, { selector: ".p-notice" })).toBeTruthy();
});

test.each(["pause", "prepare"])(
  "a paused join starting with %s leaves a local channel playing without asking for a movie stream",
  async (mode) => {
    vi.mocked(playHls).mockClear();
    const sockets = remoteSockets();
    const sent = signedIn({
      ...watches(101),
      "GET /api/v1/time": () => ({ status: 200, body: { at_ms: Math.round(performance.now()) + 1000 } }),
    });
    start("/live/watch/ch101");
    const socket = await connected(sockets, []);
    await pictureComes(1);
    const plan = {
      session: "group",
      ticket: "private",
      work: "movie",
      revision: 1,
      mode: "pause",
      at_ms: 1000,
      position_ms: 2300,
      rate_per_mille: 1000,
      status: "waiting",
    };
    act(() => {
      if (mode === "prepare") socket.say({ type: "sync", plan: { ...plan, mode, revision: 0 } });
      socket.say({ type: "sync", plan });
    });
    await vi.waitFor(() =>
      expect(socket.sent).toContainEqual(
        expect.objectContaining({
          type: "sync",
          reading: expect.objectContaining({ state: "failed", ticket: plan.ticket }),
        }),
      ),
    );
    socket.say({ type: "sync", plan: { ...plan, mode: "stop", revision: 2 } });
    expect(at.current).toBe("/live/watch/ch101");
    expect(sent.some((s) => s.route === "POST /api/v1/play" || s.route === "DELETE /api/v1/live/sessions/s1")).toBe(
      false,
    );
    expect(vi.mocked(playHls).mock.results[0]!.value.close).not.toHaveBeenCalled();
  },
);

test("the live player has the server look for devices while its controls show, so its cast button comes", async () => {
  // Long after any player before it asked.
  const now = performance.now.bind(performance);
  vi.spyOn(performance, "now").mockImplementation(() => now() + 10 * 60_000);
  const sockets = remoteSockets();
  const sent = signedIn(watches(101));
  const looks = () => sent.filter((s) => s.route === "GET /api/v1/cast/devices").length;
  start("/live/watch/ch101");
  const socket = await connected(sockets, []);
  await waitFor(() => expect(looks()).toBe(1));
  expect(screen.queryByRole("button", { name: "Watch on another device" })).toBeNull();
  act(() => socket.say({ type: "target", target: kitchen }));
  expect(await screen.findByRole("button", { name: "Watch on another device" })).toBeTruthy();
});

test("a channel left before its picture comes says in the small player why it plays here", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  signedIn(watches(101));
  start("/live");
  await connected(sockets, [mac]);
  playGoesTo(mac);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1));
  await userEvent.click(screen.getByRole("button", { name: /^Leave the player/ }));
  await pictureComes(1);
  expect(await screen.findByText(NOT_SENT, { selector: ".p-mini-said" })).toBeTruthy();
  expect(spoken()).toBe(NOT_SENT);
});

test("a channel whose picture comes under an open dialog says there why it plays here", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  signedIn({ ...ruleRoutes, ...watches(101) });
  start("/live");
  await connected(sockets, [mac]);
  playGoesTo(mac);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await waitFor(() => expect(vi.mocked(playHls)).toHaveBeenCalledTimes(1));
  const editor = await overRule();
  await pictureComes(1);
  await waitFor(() => expect(editor.querySelector("#announce")?.textContent).toBe(NOT_SENT));
  // Once: not from the player behind it too.
  expect(spoken()).toBe("");
  expect(screen.getByText(NOT_SENT, { selector: ".p-mini-said" })).toBeTruthy();
});

test("a channel that stops in the small player no longer says it plays here", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  const stream = events();
  signedIn({ ...watches(101), "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }) });
  start("/live");
  await connected(sockets, [mac]);
  playGoesTo(mac);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await pictureComes(1);
  act(() => at.navigate("/playlists/new"));
  await userEvent.type(await screen.findByLabelText("Name"), "Picks");
  expect(screen.getByText(NOT_SENT, { selector: ".p-mini-said" })).toBeTruthy();
  // Over changes not saved it waits there, with its sign alone.
  await waitFor(() => expect(stream.opened.some((s) => s.readyState === 1)).toBe(true));
  stream.send("live_session_ended", { session: "s1", reason: "taken_over", by: "Sam", channel: "Sky News" });
  expect(await screen.findByRole("button", { name: /^Open the player.*Not playing$/ })).toBeTruthy();
  expect(screen.queryByText(NOT_SENT)).toBeNull();
});

test("a channel plays here with no word of where Play went before it started, and the next one stays here too", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  const tuned = starting();
  signedIn({ "POST /api/v1/live/channels/ch101/watch": tuned.handler, ...watches(102) });
  start("/live");
  await connected(sockets, [kitchen, mac]);
  playGoesTo(mac);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101"));
  // Sent to the kitchen before it has started, which doesn't move it: nor does channel up go there.
  playGoesTo(kitchen);
  await tuned.answer({ status: 200, body: watching });
  await pictureComes(1);
  expect(screen.queryByText(NOT_SENT)).toBeNull();
  expect(spoken()).toBe("");
  await userEvent.keyboard("{PageUp}");
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?here"));
});

test("Play sent to one of the account's players while a channel plays here isn't said again by the next channel", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  signedIn({ ...watches(101), ...watches(102) });
  start("/live/watch/ch101");
  await connected(sockets, [kitchen, mac]);
  await pictureComes(1);
  playGoesTo(mac);
  expect(await screen.findByText(NOT_SENT, { selector: ".p-notice" })).toBeTruthy();
  await userEvent.keyboard("{PageUp}");
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102"));
  await pictureComes(2);
  expect(screen.queryByText(NOT_SENT)).toBeNull();
});

test("Watch here, chosen just this time, says nothing of where Play goes", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  signedIn({ ...watches(101), ...watches(102) });
  start("/live");
  await connected(sockets, [kitchen, mac]);
  playGoesTo(mac);
  act(() => at.navigate("/live/watch/ch101?here"));
  await pictureComes(1);
  expect(screen.queryByText(NOT_SENT)).toBeNull();
  expect(spoken()).toBe("");

  // Nor does the next channel, from the player.
  await userEvent.keyboard("{PageUp}");
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?here"));
  await pictureComes(2);
  expect(screen.queryByText(NOT_SENT)).toBeNull();
});

test("an AirPlay device's remote has no volume, and its keys list says what the device can't do", async () => {
  const sockets = remoteSockets();
  signedIn({ "POST /api/v1/cast/channel": () => started(seven, "t-den") });
  start("/live/watch/ch101?on=t-den");
  await connected(sockets, [kitchen, den]);
  expect(await screen.findByText("Living Room Apple TV plays from live, with no pause or rewind.")).toBeTruthy();
  expect(screen.queryByRole("slider", { name: /volume/ })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Keyboard shortcuts" }));
  const help = await screen.findByRole("dialog", { name: "Keyboard shortcuts" });
  expect(help.textContent).toContain("Channel up or down on Living Room Apple TV");
  expect(help.textContent).not.toContain("Mute");
  expect(help.textContent).toContain(
    "Living Room Apple TV plays from live: Space, K, J, L and E pause and rewind only when you watch here.",
  );
});

test("channel up on the remote is the server's, and the remote follows to the new channel", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/cast/channel/step": () => started(nine) });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  // Playing already: nothing is cast again.
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel/step")).toBe(true));
  expect(asCast(sent.find((s) => s.route === "POST /api/v1/cast/channel/step"))).toEqual({
    device: "t-kitchen",
    direction: "next",
  });
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-kitchen"));
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
});

test("no connection free for the device: its card, and one Take over casts at once", async () => {
  const sockets = remoteSockets();
  const asked: unknown[] = [];
  signedIn({
    "POST /api/v1/cast/channel": (body) => {
      asked.push(body);
      return asked.length === 1 ? busy() : started();
    },
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  expect(await screen.findByRole("heading", { name: "No connection free for Seven" })).toBeTruthy();
  expect(screen.getByText("For Kitchen TV")).toBeTruthy();
  expect(
    screen.getByText("Taking over plays Seven on Kitchen TV, stops Alex's picture, and tells them why."),
  ).toBeTruthy();
  // First focus is the way on, never Take over.
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Choose another channel"));
  await userEvent.click(screen.getByRole("button", { name: "Take over the connection playing 102 Nine" }));
  await waitFor(() => expect(asked.length).toBe(2));
  expect(asCast({ body: asked[1] })).toEqual({ device: "t-kitchen", channel: "ch101", take_over: "k1" });
  expect(await screen.findByText("Playing on")).toBeTruthy();
});

test.each([
  [
    { reason: "taken_over", by: "Simon", by_you: false, taken_channel: "Cinema Classics" },
    "Simon took over the connection",
    "Seven stopped on Kitchen TV, because Simon took its connection for Cinema Classics.",
    "Watch 101 Seven on Kitchen TV",
  ],
  // A channel this profile doesn't see isn't named.
  [
    { reason: "taken_over", by: "Simon", by_you: false, taken_channel: null },
    "Simon took over the connection",
    "Seven stopped on Kitchen TV, because Simon took its connection.",
    "Watch 101 Seven on Kitchen TV",
  ],
  [
    { reason: "taken_over", by: "Sam", by_you: true, taken_channel: null },
    "You took over the connection",
    "Seven stopped on Kitchen TV, because you took its connection.",
    "Watch 101 Seven on Kitchen TV",
  ],
  [
    { reason: "taken_over", by: "Sam", by_you: true, taken_channel: "Cinema Classics", taken_on: "Living Room TV" },
    "You took over the connection on Living Room TV",
    "Seven stopped on Kitchen TV, because you took its connection for Cinema Classics.",
    "Watch 101 Seven on Kitchen TV",
  ],
  [
    { reason: "change_failed", changed_to: "Nine" },
    "Nine didn't start on Kitchen TV",
    "Seven stopped on Kitchen TV to make way for Nine, which didn't start.",
    "Watch 101 Seven on Kitchen TV",
  ],
  // Another profile's, which this one isn't told of.
  [
    { reason: "change_failed", changed_to: null },
    "Seven stopped on Kitchen TV",
    "It made way for something else, which didn't start.",
    "Watch 101 Seven on Kitchen TV",
  ],
  [
    { reason: "taken_back" },
    "The channel's provider needed the connection",
    "Kitchen TV stopped. Seven came from a server that shares its channels with this one, and it needed the connection for its own home. No other feed of Seven is free.",
    "Choose another channel",
  ],
  [
    { reason: "off_air" },
    "Seven went off air",
    "Kitchen TV stopped, as none of Seven's feeds is playing.",
    "Next channel on Kitchen TV",
  ],
  [
    { reason: "lost" },
    "Kitchen TV stopped playing",
    "Bosh lost touch with it: it may have been turned off, or another app took over its screen. Seven is still on.",
    "Play on Kitchen TV again",
  ],
])("a cast that stops says why: %o", async (why, title, line, first) => {
  const sockets = remoteSockets();
  const stream = events();
  signedIn();
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  stream.send("cast_stopped", {
    session: "c1",
    device: "t-kitchen",
    device_name: "Kitchen TV",
    channel: seven,
    ...why,
  });
  socket.say({ type: "target", target: kitchen });
  expect(await screen.findByRole("heading", { name: title })).toBeTruthy();
  expect(screen.getByText("Was on Kitchen TV")).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toContain(line);
  await waitFor(() => expect(document.activeElement?.textContent).toContain(first));
});

test("a recording's options over a cast's remote have the keys, with focus nowhere too", async () => {
  const sockets = remoteSockets();
  signedIn({
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: "lib-tv", name: "TV Shows", kind: "shows", hidden: false }] },
    }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/recordings": () => ({ status: 200, body: { items: [] } }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Record" }));
  await userEvent.click(await screen.findByRole("button", { name: /^Options/ }));
  const editor = await screen.findByRole("dialog", { name: "Record" });
  act(() => (document.activeElement as HTMLElement).blur());
  const before = socket.sent.length;
  await userEvent.keyboard("m{PageUp}?{Escape}");
  expect(socket.sent).toHaveLength(before);
  expect(screen.queryByText("Keyboard shortcuts")).toBeNull();
  expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
  expect(editor.isConnected).toBe(true);
});

/** The remote of the Kitchen TV's channel, Record's panel open. What's on is the test's to change. */
async function recordOnRemote() {
  const sockets = remoteSockets();
  const server = { on: true };
  signedIn({
    "GET /api/v1/live/guide": (_, url) => {
      const body = rows(url);
      return {
        status: 200,
        body: server.on ? body : { ...body, rows: body.rows.map((r) => ({ ...r, programs: [] })) },
      };
    },
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: "lib-tv", name: "TV Shows", kind: "shows", hidden: false }] },
    }),
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/live/recordings": () => ({ status: 200, body: { items: [] } }),
  });
  const { client } = start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Record" }));
  const options = await screen.findByRole("button", { name: /^Options/ });
  const turn = async (on: boolean) => {
    server.on = on;
    await act(() => client.invalidateQueries());
    await waitFor(() => expect(!!document.querySelector(".lv-recbtn")).toBe(on));
  };
  return { options, turn };
}
const onCastButton = () => waitFor(() => expect(document.activeElement?.classList.contains("p-castbtn")).toBe(true));

test("Record's panel on a cast's remote, gone between programs, doesn't come back by itself", async () => {
  const { options, turn } = await recordOnRemote();
  act(() => options.focus());
  await turn(false);
  await onCastButton();
  await turn(true);
  expect(document.querySelector(".lv-recpanel")).toBeNull();
  expect(screen.getByRole("button", { name: "Record" }).getAttribute("aria-expanded")).toBe("false");
  await onCastButton();
});

test("a recording's options over a cast's remote, closed between programs, leave focus on its cast button", async () => {
  const { options, turn } = await recordOnRemote();
  await userEvent.click(options);
  const editor = await screen.findByRole("dialog", { name: "Record" });
  await turn(false);
  expect(editor.isConnected).toBe(true);
  await userEvent.click(within(editor).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(editor.isConnected).toBe(false));
  await onCastButton();
});

/** The guide, with every channel but 103 offline. */
const offlineBut103 = (_: unknown, url: URL) => {
  const body = rows(url);
  for (const row of body.rows) row.channel.offline = row.channel.id !== "ch103";
  return { status: 200, body };
};

test("in the channel grid, an offline channel's card says so once, playing on a device or not", async () => {
  const sockets = remoteSockets();
  signedIn({ "GET /api/v1/live/guide": offlineBut103 });
  start("/live/channels");
  await connected(sockets, [playing(kitchen)]);
  // Its Offline isn't drawn beside where it plays, so the name says it, and only once.
  await screen.findByRole("link", {
    name: /^101 Seven, playing on Kitchen TV: open its remote, Offline Show 101 (?!.*offline)/i,
  });
  // Not playing on a device, its Watch says it.
  screen.getByRole("link", { name: /^Watch 102 Nine, offline Show 102 (?!.*offline)/i });
  screen.getByRole("link", { name: /^Watch 103 Channel 103 Show 103 (?!.*offline)/i });
});

test("in the guide, an offline channel's link says so once, playing on a device or not", async () => {
  const sockets = remoteSockets();
  signedIn({ "GET /api/v1/live/guide": offlineBut103 });
  start("/live");
  await connected(sockets, [playing(kitchen)]);
  const link = await screen.findByRole("link", {
    name: "101 Seven, playing on Kitchen TV: open its remote, Offline",
  });
  // As the row shows it.
  expect(within(link).getByText("Offline")).toBeTruthy();
  screen.getByRole("link", { name: "Watch 102 Nine, offline" });
  screen.getByRole("link", { name: "Watch 103 Channel 103" });
});

test.each(["/live", "/live/channels"])(
  "an offline channel's link in %s names the device Watch would play it on, and says so once",
  async (path) => {
    const sockets = remoteSockets();
    signedIn({ "GET /api/v1/live/guide": offlineBut103 });
    start(path);
    await connected(sockets, [kitchen]);
    playGoesTo(kitchen);
    await screen.findByRole("link", { name: /^Watch 102 Nine on Kitchen TV, offline(?!.*offline)/i });
    screen.getByRole("link", { name: /^Watch 103 Channel 103 on Kitchen TV(?!.*offline)/i });
  },
);

test("the guide marks the channel playing on a device, and its Watch opens the remote", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/live");
  await connected(sockets, [playing(kitchen)]);
  const link = await screen.findByRole("link", { name: "101 Seven, playing on Kitchen TV: open its remote" });
  expect(within(link).getByText("Kitchen TV")).toBeTruthy();
  const cell = (await screen.findAllByRole("gridcell")).find((c) =>
    c.getAttribute("aria-label")?.startsWith("Show 101"),
  )!;
  expect(cell.getAttribute("aria-label")).toContain("playing on Kitchen TV");
  await userEvent.click(link);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  expect(within(screen.getByRole("main")).getByRole("heading", { level: 1 }).textContent).toBe("Show 101");
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
});

test("the cast menu lists the channel with channel up, down and Stop, says why a step can't start, and keeps a stopped row", async () => {
  const sockets = remoteSockets();
  const stream = events();
  signedIn({ "POST /api/v1/cast/channel/step": () => busy(nine) });
  start("/live");
  const socket = await connected(sockets, [playing(kitchen), den]);
  await userEvent.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  const menu = await screen.findByRole("dialog", { name: "Casting and remote control" });
  expect(await within(menu).findByRole("link", { name: /^Open the remote for Kitchen TV/ })).toBeTruthy();
  expect(within(menu).getAllByText("101 Seven", { exact: false }).length).toBeGreaterThan(0);
  await userEvent.click(within(menu).getByRole("button", { name: /^Channel up on Kitchen TV/ }));
  expect(await within(menu).findByText(/No connection free for Nine, so Kitchen TV stays on Seven\./)).toBeTruthy();
  expect(within(menu).getByRole("link", { name: "Who's using them" }).getAttribute("href")).toBe(
    "/live/watch/ch102?on=t-kitchen",
  );
  await userEvent.click(within(menu).getByRole("button", { name: "Stop Seven on Kitchen TV" }));
  expect(socket.sent.find((m) => m.type === "command")).toMatchObject({
    target: "t-kitchen",
    command: { type: "stop" },
  });
  // Stopped from elsewhere: the row says why until it's dismissed.
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  stream.send("cast_stopped", {
    session: "c1",
    device: "t-kitchen",
    device_name: "Kitchen TV",
    channel: seven,
    reason: "taken_over",
    by_you: true,
    by: "Sam",
  });
  socket.say({ type: "target", target: kitchen });
  expect(await within(menu).findByText("Stopped · You took over its connection")).toBeTruthy();
  await userEvent.click(within(menu).getByRole("button", { name: "Dismiss: Kitchen TV stopped" }));
  await waitFor(() => expect(within(menu).queryByText("Stopped · You took over its connection")).toBeNull());
});

test("the player's cast button moves the channel to a device, handing it this browser's session", async () => {
  const sockets = remoteSockets();
  const deleted: string[] = [];
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/cast/channel": () => started(),
    "DELETE /api/v1/live/sessions/s1": (_, url) => {
      deleted.push(url.search);
      return { status: 204 };
    },
  });
  start("/live/watch/ch101");
  await connected(sockets, [kitchen, den]);
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  await userEvent.click(await screen.findByRole("button", { name: "Watch on another device" }));
  const panel = await screen.findByRole("dialog", { name: "Watch Seven on" });
  expect(panel.textContent).toContain("It plays from live there. Pause and rewind stay in this browser.");
  expect(within(panel).getByRole("button", { name: /This browser/, pressed: true })).toBeTruthy();
  await userEvent.click(within(panel).getByRole("button", { name: /Kitchen TV/ }));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(true));
  expect(asCast(sent.find((s) => s.route === "POST /api/v1/cast/channel"))).toEqual({
    device: "t-kitchen",
    channel: "ch101",
    replaces: "s1",
  });
  expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
  expect(await screen.findByText("Playing on")).toBeTruthy();
  // The cast ends this browser's session as the device starts: the player doesn't stop it.
  expect(deleted).toEqual([]);
  // The device is where Play goes now.
  expect(screen.getByRole("button", { name: "Playing on Kitchen TV: choose where it plays" })).toBeTruthy();
});

test("the program dialog's Watch has a ▾ for just this time, and goes where Play goes", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live");
  await connected(sockets, [kitchen, den]);
  playGoesTo(kitchen);
  const cell = (await screen.findAllByRole("gridcell")).find((c) =>
    c.getAttribute("aria-label")?.startsWith("Show 101"),
  )!;
  await userEvent.click(cell);
  expect(await screen.findByRole("button", { name: "Watch on Kitchen TV" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "More ways to watch" }));
  const where = await screen.findByRole("dialog", { name: "Where to watch" });
  expect(where.textContent).toContain("Just this time");
  expect(within(where).getByRole("button", { name: /Watch on Living Room Apple TV/ })).toBeTruthy();
  expect(where.textContent).toContain("Play goes to Kitchen TV");
  await userEvent.click(within(where).getByRole("button", { name: /Watch here/ }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?here"));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
});

// Neither takes a channel, so Watch plays here: Play still goes there (#482).
test.each([
  ["one of the account's players", [mac], "Office Mac"],
  ["one that has closed", [], "Office Mac"],
])("the program dialog's Watch ▾ says where Play goes, sent to %s", async (_, players, name) => {
  const sockets = remoteSockets();
  signedIn();
  start("/live");
  await connected(sockets, [kitchen, ...players]);
  playGoesTo(mac);
  const cell = (await screen.findAllByRole("gridcell")).find((c) =>
    c.getAttribute("aria-label")?.startsWith("Show 101"),
  )!;
  await userEvent.click(cell);
  expect(await screen.findByRole("button", { name: "Watch" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "More ways to watch" }));
  const where = await screen.findByRole("dialog", { name: "Where to watch" });
  expect(where.textContent).toContain(`Play goes to ${name}`);
});

test("TV mode sends Watch to a selected channel-capable device", async () => {
  document.documentElement.classList.add("tv");
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/cast/channel": () => started() });
  start("/live");
  await connected(sockets, [kitchen]);
  playGoesTo(kitchen);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven on Kitchen TV" }));
  expect(await screen.findByText("Playing on")).toBeTruthy();
  expect(asCast(sent.find((s) => s.route === "POST /api/v1/cast/channel"))).toEqual({
    device: kitchen.id,
    channel: "ch101",
  });
  expect(sent.some((s) => s.route.endsWith("/ch101/watch"))).toBe(false);
});

test("without a reachable channel device TV mode plays locally", async () => {
  document.documentElement.classList.add("tv");
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live");
  await connected(sockets, [{ ...kitchen, reachable: false }]);
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven" }));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  expect(screen.queryByRole("button", { name: "Watch on another device" })).toBeNull();
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
});

test("left, the remote is the small player: the channel on the device, Open the remote and Stop, no pause", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Leave the remote (Kitchen TV keeps playing)" }));
  await waitFor(() => expect(at.current).toBe("/live"));
  const small = await screen.findByText("101 Seven · on Kitchen TV");
  expect(small).toBeTruthy();
  expect(screen.getByRole("button", { name: "Open the remote" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Stop Seven on Kitchen TV" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Open the remote" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-kitchen"));
});

test("a small channel sent to a device from the cast menu asks before leaving unsaved changes", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/cast/channel": () => started(),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
  });
  start("/live/watch/ch101");
  await connected(sockets, [kitchen, den]);
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  act(() => at.navigate("/playlists/new"));
  editFocused(await screen.findByLabelText("Name"), "Picks");
  playGoesTo(kitchen);
  const question = await screen.findByRole("dialog", { name: "Leave without saving?" });
  expect(at.current).toBe("/playlists/new");
  // Staying, the channel plays on here.
  await userEvent.click(within(question).getByRole("button", { name: "Cancel" }));
  expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Picks");
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
  expect(currentRemote().chosen).toBeNull();
  // So the same device can be chosen again.
  playGoesTo(kitchen);
  await userEvent.click(await screen.findByRole("button", { name: "Leave without saving" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-kitchen"));
});

test("over changes not saved, a small remote whose device stopped waits until it's opened", async () => {
  const sockets = remoteSockets();
  signedIn({ "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }) });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await screen.findByText("Playing on");
  act(() => at.navigate("/playlists/new"));
  const name = await screen.findByLabelText<HTMLInputElement>("Name");
  await userEvent.type(name, "Picks");
  act(() =>
    noteCastStopped({
      session: "c1",
      device: "t-kitchen",
      device_name: "Kitchen TV",
      channel: seven,
      reason: "taken_over",
      by: "Sam",
      by_you: false,
      taken_channel: null,
    }),
  );
  expect(await screen.findByText("Seven isn't playing on Kitchen TV. Open the remote to see why.")).toBeTruthy();
  expect(at.current).toBe("/playlists/new");
  expect(name.value).toBe("Picks");
  await userEvent.click(screen.getByRole("button", { name: /^Open the remote:.*Not playing on Kitchen TV$/ }));
  await userEvent.click(await screen.findByRole("button", { name: "Leave without saving" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-kitchen"));
  expect(await screen.findByRole("heading", { name: "Sam took over the connection" })).toBeTruthy();
});

/** Channel `on` is off air, as the server answers a cast or a step to it. */
const offAir = (on: { id: string; name: string; number: string }) => ({
  status: 503,
  body: { code: "unavailable", message: "It's off air.", details: { reason: "offline", channel: on } },
});
const wantsItsPin = {
  status: 409,
  body: { code: "pairing_needed", message: "It wants a PIN.", details: { device: { name: "Kitchen TV" } } },
};
test.each([
  { card: "a channel off air", answer: offAir(nine) },
  { card: "a PIN to type", answer: wantsItsPin },
])("a small remote waiting with $card closes, and leaves the device what it plays", async ({ answer }) => {
  const sockets = remoteSockets();
  const change = starting();
  signedIn({
    "POST /api/v1/cast/channel/step": change.handler,
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  act(() => at.navigate("/playlists/new"));
  await userEvent.type(await screen.findByLabelText("Name"), "Picks");
  await change.answer(answer);
  await screen.findByText("Nine isn't playing on Kitchen TV. Open the remote to see why.");
  expect(screen.getByRole("button", { name: /^Open the remote:\s*Nine\s*Not playing on Kitchen TV$/ })).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^Stop .* on Kitchen TV$/ })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Close the remote" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: /^Open the remote/ })).toBeNull());
  expect(stopped(socket)).toEqual([]);
  expect(at.current).toBe("/playlists/new");
});

test("Watch here stops the device and plays the channel in this browser, which becomes where Play goes", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  playGoesTo(playing(kitchen));
  await userEvent.click(await screen.findByRole("button", { name: "Watch here to pause" }));
  const stop = socket.sent.find((m) => m.type === "command");
  expect(stop).toMatchObject({ target: "t-kitchen", command: { type: "stop" } });
  socket.say({ type: "done", id: stop!.id as number });
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?here"));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  expect(await screen.findByRole("button", { name: "Watch on another device" })).toBeTruthy();
  expect(sessionStorage.getItem("bosh.playsOn")).toBeNull();
});

test("a step that lands on the channel playing leaves the remote playing it", async () => {
  const sockets = remoteSockets();
  signedIn({ "POST /api/v1/cast/channel/step": () => started(seven) });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  await userEvent.click(await screen.findByRole("button", { name: /^Channel up on Kitchen TV/ }));
  await waitFor(() => expect(screen.queryByText(/^Starting/)).toBeNull());
  expect(screen.getByText("Playing on")).toBeTruthy();
  expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
});

test("in the player's cast panel, the device Play goes to already takes the channel", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/cast/channel": () => started(),
  });
  // Play went to the TV before this channel was opened here.
  playGoesTo(kitchen);
  start("/live/watch/ch101?here");
  await connected(sockets, [kitchen, den]);
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  await userEvent.click(await screen.findByRole("button", { name: "Watch on another device" }));
  const panel = await screen.findByRole("dialog", { name: "Watch Seven on" });
  await userEvent.click(within(panel).getByRole("button", { name: /Kitchen TV/ }));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(true));
  expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
});

test("a change of channel that didn't start, its connection gone, leaves a stopped row saying so", async () => {
  const sockets = remoteSockets();
  const stream = events();
  signedIn();
  start("/live");
  const socket = await connected(sockets, [playing(kitchen), den]);
  await userEvent.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  const menu = await screen.findByRole("dialog", { name: "Casting and remote control" });
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  stream.send("cast_stopped", {
    session: "c1",
    device: "t-kitchen",
    device_name: "Kitchen TV",
    channel: seven,
    reason: "change_failed",
    changed_to: "Nine",
  });
  socket.say({ type: "target", target: kitchen });
  expect(await within(menu).findByText("Stopped · Nine didn't start, and it couldn't go back")).toBeTruthy();
});

/** The cast menu's row for Seven, on the kitchen's device, open. */
async function castRow(routes: Record<string, Route>) {
  const sockets = remoteSockets();
  const stream = events();
  const sent = signedIn(routes);
  start("/live");
  const socket = await connected(sockets, [playing(kitchen), den]);
  await userEvent.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  const menu = within(await screen.findByRole("dialog", { name: "Casting and remote control" }));
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  const press = async (name: string | RegExp) => await userEvent.click(await menu.findByRole("button", { name }));
  return { socket, stream, sent, menu, press };
}

test("a step in the cast menu to a device that wants a PIN says so at once", async () => {
  const { menu, press } = await castRow({ "POST /api/v1/cast/channel/step": () => wantsItsPin });
  await press("Channel up on Kitchen TV: 102 Nine");
  await menu.findByText("Kitchen TV stays on Seven: It wants a PIN.", undefined, { timeout: DROPPED_WITHIN_MS - 200 });
});

test("channel up in the cast menu goes on past each channel the device doesn't play, and down goes from its own", async () => {
  const answers = [refusedOf(nine), busy(third), offAir(seven), refusedOf(nine), () => started(third), refusedOf(nine)];
  const { sent, menu, press } = await castRow({
    "POST /api/v1/cast/channel/step": () => {
      const answer = answers.shift()!;
      return typeof answer === "function" ? answer() : answer;
    },
  });
  const step = { device: "t-kitchen", direction: "next" };
  await press("Channel up on Kitchen TV: 102 Nine");
  await menu.findByText(/^Kitchen TV stays on Seven: /, undefined, { timeout: 3_000 });
  // Its button says where it goes now; down is still from what plays.
  await press("Channel up on Kitchen TV: 103 Channel 103");
  await menu.findByText(/^No connection free for Channel 103/);
  await press("Channel up on Kitchen TV");
  await menu.findByText(/^The next channel is off air/);
  await press(/^Channel down on Kitchen TV/);
  await waitFor(() => expect(answers).toHaveLength(2));
  await menu.findByText(/^Kitchen TV stays on Seven: /, undefined, { timeout: 3_000 });
  await press(/^Channel down on Kitchen TV/);
  await waitFor(() => expect(answers).toHaveLength(1));
  // On another channel, both count from that one.
  await press(/^Channel up on Kitchen TV/);
  await waitFor(() => expect(stepsSent(sent)).toHaveLength(6));
  expect(stepsSent(sent)).toEqual([
    step,
    { ...step, from: "ch102" },
    { ...step, from: "ch103" },
    { ...step, direction: "previous" },
    { ...step, direction: "previous", from: "ch102" },
    step,
  ]);
});

test.each(["before", "after"])(
  "a step in the cast menu that stopped the device never says it stays on its channel: its stop heard %s the answer",
  async (when) => {
    const step = starting();
    const { socket, stream, menu, press } = await castRow({ "POST /api/v1/cast/channel/step": step.handler });
    const notes: string[] = [];
    const watch = new MutationObserver(() => {
      const note = document.querySelector(".lv-cast-note")?.textContent;
      if (note) notes.push(note);
    });
    watch.observe(document.body, { childList: true, subtree: true, characterData: true });
    await press(/^Channel up on Kitchen TV/);
    const stops = () => {
      act(() => stream.send("cast_stopped", stopOf({ reason: "change_failed", changed_to: "Nine" })));
      act(() => socket.say({ type: "target", target: kitchen }));
    };
    if (when === "before") stops();
    await step.answer(refusedOf(nine));
    if (when === "after") stops();
    expect(await menu.findByText("Stopped · Nine didn't start, and it couldn't go back")).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, DROPPED_WITHIN_MS + 200));
    watch.disconnect();
    expect(notes).toEqual([]);
  },
);

test("a step in the cast menu onto a channel off air, which stopped the device, doesn't say it stays on its channel", async () => {
  const answer = offAir(nine);
  const stopped = { ...answer, body: { ...answer.body, details: { ...answer.body.details, stopped: true } } };
  const { socket, stream, menu, press } = await castRow({ "POST /api/v1/cast/channel/step": () => stopped });
  await press(/^Channel up on Kitchen TV/);
  await act(async () => {});
  expect(menu.queryByText(/stays on Seven/)).toBeNull();
  act(() => stream.send("cast_stopped", stopOf({ reason: "change_failed", changed_to: "Nine" })));
  act(() => socket.say({ type: "target", target: kitchen }));
  expect(await menu.findByText("Stopped · Nine didn't start, and it couldn't go back")).toBeTruthy();
});

test("a channel opened by its address waits for the devices, so it casts where Play goes", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/cast/channel": () => started() });
  start("/live/watch/ch101");
  playGoesTo(kitchen);
  // Nothing is asked before the list comes.
  await waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
  await connected(sockets, [kitchen, den]);
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(true));
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
  expect(await screen.findByText("Playing on")).toBeTruthy();
});

test("a channel opened by its address plays here once the devices are listed and none takes it", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 409, body: { code: "x" } }) });
  start("/live/watch/ch101");
  await connected(sockets, [kitchen]);
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
});

test("devices never listed hold up only the first channel a page opens", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    remoteSockets();
    const sent = signedIn({
      "POST /api/v1/live/channels/ch101/watch": () => ({ status: 409, body: { code: "x" } }),
      "POST /api/v1/live/channels/ch102/watch": () => ({ status: 409, body: { code: "x" } }),
    });
    start("/live/watch/ch101");
    await act(() => vi.advanceTimersByTimeAsync(LIST_WITHIN_MS));
    await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
    // The socket is still down: the next channel isn't held up again.
    act(() => at.navigate("/live/watch/ch102"));
    await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch102/watch")).toBe(true), {
      timeout: 1000,
    });
  } finally {
    vi.useRealTimers();
  }
});

test("the guide over a device's PIN hides its card as it does the others, and closed, gives it back as it was", async () => {
  const sockets = remoteSockets();
  signedIn(wantsPin());
  playGoesTo(den);
  start("/live/watch/ch101?on=t-den");
  await connected(sockets, [den]);
  const show = await screen.findByRole("button", { name: "Show a PIN on the TV" });
  await waitFor(() => expect(document.activeElement).toBe(show));
  // Under the keyboard help it waits, and has the focus back after.
  await userEvent.keyboard("?");
  await userEvent.click(await screen.findByRole("button", { name: "Close keyboard shortcuts" }));
  expect(document.activeElement).toBe(show);
  await userEvent.click(show);
  await userEvent.type(await screen.findByRole("textbox", { name: "PIN" }), "12");
  act(() => document.querySelector<HTMLElement>(".p-help-button")!.focus());
  await userEvent.keyboard("g");
  await screen.findByRole("heading", { name: "Guide" });
  // One of the two is drawn: the picture's title is back while the guide is open (player.css).
  expect(screen.queryByRole("textbox", { name: "PIN" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Close the guide" }));
  const pin = await screen.findByRole("textbox", { name: "PIN" });
  expect(pin).toHaveProperty("value", "12");
  expect(document.activeElement).toBe(pin);
  // The cast button is there while the guide is open, and closes it too.
  act(() => document.querySelector<HTMLElement>(".p-help-button")!.focus());
  await userEvent.keyboard("g");
  await screen.findByRole("heading", { name: "Guide" });
  await userEvent.click(screen.getByRole("button", { name: /choose where it plays$/ }));
  expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "PIN" }));
  // Its menu isn't left waiting behind the card, to open once it's paired.
  await userEvent.keyboard("34{Enter}");
  expect(await screen.findByText("Playing on")).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Watch Seven on" })).toBeNull();
});

test("a TV that wants a PIN has its card though the devices were never listed, by the name it was chosen by", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    remoteSockets();
    const sent = signedIn(wantsPin());
    start("/live/watch/ch101?on=t-den");
    playGoesTo(den);
    await act(() => vi.advanceTimersByTimeAsync(LIST_WITHIN_MS));
    expect(
      await screen.findByText(
        "Living Room Apple TV wants a PIN before Bosh plays on it. It shows one when asked.",
        {},
        { timeout: 3 * LIST_WITHIN_MS },
      ),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show a PIN on the TV" }));
    fireEvent.change(await screen.findByRole("textbox", { name: "PIN" }), { target: { value: "1234" } });
    fireEvent.click(screen.getByRole("button", { name: "Pair and play" }));
    expect(await screen.findByText("Playing on")).toBeTruthy();
    await waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/cast/channel")).toHaveLength(2));
  } finally {
    vi.useRealTimers();
  }
});

test("a change of channel that failed once its PIN was typed, the TV's own channel gone, says so on a card", async () => {
  const sockets = remoteSockets();
  const answers = [wantsItsPin, refusedOf(nine)];
  signedIn({
    ...wantsPin(),
    "POST /api/v1/cast/channel/step": () => answers.shift()!,
    "POST /api/v1/cast/devices/t-kitchen/pin": () => ({ status: 204 }),
    "POST /api/v1/cast/devices/t-kitchen/pairing": () => ({ status: 204 }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  act(() => socket.say({ type: "target", target: kitchen }));
  await userEvent.click(await screen.findByRole("button", { name: "Show a PIN on the TV" }));
  await userEvent.type(await screen.findByRole("textbox", { name: "PIN" }), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Pair and play" }));
  expect(await screen.findByRole("heading", { name: "Kitchen TV couldn't play Nine" })).toBeTruthy();
});

test("a TV opened for just this time that wants a PIN has its card by the name the server gives it", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    remoteSockets();
    signedIn({ ...wantsPin(), "POST /api/v1/cast/channel/step": () => started(nine, "t-den") });
    // Play goes nowhere: nothing here knows the TV's name, and the devices are never listed.
    start("/live/watch/ch101?on=t-den");
    await act(() => vi.advanceTimersByTimeAsync(LIST_WITHIN_MS));
    expect(
      await screen.findByText("Living Room Apple TV wants a PIN before Bosh plays on it. It shows one when asked."),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show a PIN on the TV" }));
    fireEvent.change(await screen.findByRole("textbox", { name: "PIN" }), { target: { value: "1234" } });
    fireEvent.click(screen.getByRole("button", { name: "Pair and play" }));
    // Paired, the remote still has its name.
    expect(
      await screen.findByRole("button", { name: "Playing on Living Room Apple TV: choose where it plays" }),
    ).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "PIN" })).toBeNull();
    // As has the next channel's.
    fireEvent.click(screen.getByRole("button", { name: "Channel up on Living Room Apple TV: 102 Nine" }));
    await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-den"));
    expect(
      await screen.findByRole("button", { name: "Playing on Living Room Apple TV: choose where it plays" }),
    ).toBeTruthy();
  } finally {
    vi.useRealTimers();
  }
});

test("with the devices never listed, the remote stays while its session plays, and closes once it has ended", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    remoteSockets();
    let playing = true;
    const sent = signedIn({
      "POST /api/v1/cast/channel": () => started(),
      "GET /api/v1/live/sessions/c1": () =>
        playing
          ? { status: 200, body: { ...watching.state, session: "c1" } }
          : { status: 410, body: { code: "gone", message: "It ended." } },
    });
    start("/live/watch/ch101?on=t-kitchen");
    playGoesTo(kitchen);
    await act(() => vi.advanceTimersByTimeAsync(LIST_WITHIN_MS));
    expect(await screen.findByText("Playing on")).toBeTruthy();
    const asked = () => sent.filter((s) => s.route === "GET /api/v1/live/sessions/c1").length;
    // Past the wait for a reason, and asked again since.
    await act(() => vi.advanceTimersByTimeAsync(11_000));
    expect(screen.getByText("Playing on")).toBeTruthy();
    expect(asked()).toBeGreaterThan(1);
    playing = false;
    await act(() => vi.advanceTimersByTimeAsync(7_000));
    await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
  } finally {
    vi.useRealTimers();
  }
});

test("with no connection to the devices, the remote names its own, keeps its volume and still stops it", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    "POST /api/v1/cast/channel": () => started(),
    "GET /api/v1/live/sessions/c1": () => ({ status: 200, body: { ...watching.state, session: "c1" } }),
    "DELETE /api/v1/live/sessions/c1": () => ({ status: 204 }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [kitchen]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  const volume = await screen.findByRole<HTMLInputElement>("slider", { name: "Kitchen TV's volume" });
  await waitFor(() => expect(volume.value).toBe("40"));
  act(() => socket.onclose?.({ code: 1006 } as CloseEvent));
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/live/sessions/c1")).toBe(true));
  // A change of it that can't be sent leaves it as the device last said.
  fireEvent.change(volume, { target: { value: "70" } });
  await waitFor(() => expect(volume.value).toBe("40"));
  await userEvent.click(screen.getByRole("button", { name: "Playing on Kitchen TV: choose where it plays" }));
  expect(screen.getByText(/^Watching here stops Kitchen TV /)).toBeTruthy();
  expect(document.activeElement?.textContent).toContain("This browser");
  await userEvent.click(screen.getByRole("button", { name: "Done" }));
  await userEvent.click(screen.getByRole("button", { name: /^Stop/ }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/live/sessions/c1")).toBe(true));
  await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
});

test("the devices' connection lost and back leaves the remote, which closes when they're listed without its channel", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const sockets = remoteSockets();
    signedIn({
      "POST /api/v1/cast/channel": () => started(),
      "GET /api/v1/live/sessions/c1": () => ({ status: 200, body: { ...watching.state, session: "c1" } }),
    });
    start("/live/watch/ch101?on=t-kitchen");
    const socket = await connected(sockets, [kitchen]);
    expect(await screen.findByText("Playing on")).toBeTruthy();
    const before = sockets.length;
    act(() => socket.onclose?.({ code: 1006 } as CloseEvent));
    await act(() => vi.advanceTimersByTimeAsync(3_000));
    expect(screen.getByText("Playing on")).toBeTruthy();
    await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(before));
    // Listed again, idle: it was stopped meanwhile.
    await act(async () => void (await connected(sockets, [kitchen])));
    await act(() => vi.advanceTimersByTimeAsync(2_500));
    await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
  } finally {
    vi.useRealTimers();
  }
});

const UNREACHABLE = "Can't reach the server. Check that it's running, then try again.";
const unanswered = () => {
  throw new TypeError("Failed to fetch");
};

test("Stop that can't reach the server says so and leaves the remote, which stops once it can", async () => {
  const sockets = remoteSockets();
  let reached = false;
  const sent = signedIn({
    "POST /api/v1/cast/channel": () => started(),
    "GET /api/v1/live/sessions/c1": () => ({ status: 200, body: { ...watching.state, session: "c1" } }),
    "DELETE /api/v1/live/sessions/c1": () => (reached ? { status: 204 } : unanswered()),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [kitchen]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  socket.drop();
  const stops = () => sent.filter((s) => s.route === "DELETE /api/v1/live/sessions/c1").length;
  await userEvent.click(screen.getByRole("button", { name: /^Stop/ }));
  await waitFor(() => expect(stops()).toBe(1));
  // Seen, and said.
  await waitFor(() => expect(screen.getAllByText(UNREACHABLE)).toHaveLength(2));
  expect(screen.queryByText("Stopped Seven on Kitchen TV.")).toBeNull();
  expect(screen.getByText("Playing on")).toBeTruthy();
  reached = true;
  await userEvent.click(screen.getByRole("button", { name: /^Stop/ }));
  await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
  // By the page's own region, as the remote's goes with it.
  await waitFor(() => expect(announced()).toBe("Stopped Seven on Kitchen TV."));
});

test("Stop the server heard, its answer lost, closes the remote once the session is known to have ended", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const sockets = remoteSockets();
    let over = false;
    signedIn({
      "POST /api/v1/cast/channel": () => started(),
      "GET /api/v1/live/sessions/c1": () =>
        over
          ? { status: 410, body: { code: "gone", message: "It ended." } }
          : { status: 200, body: { ...watching.state, session: "c1" } },
      "DELETE /api/v1/live/sessions/c1": () => {
        over = true;
        return unanswered();
      },
    });
    start("/live/watch/ch101?on=t-kitchen");
    const socket = await connected(sockets, [kitchen]);
    expect(await screen.findByText("Playing on")).toBeTruthy();
    socket.drop();
    fireEvent.click(screen.getByRole("button", { name: /^Stop/ }));
    await waitFor(() => expect(screen.getAllByText(UNREACHABLE)).toHaveLength(2));
    await act(() => vi.advanceTimersByTimeAsync(8_000));
    await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
  } finally {
    vi.useRealTimers();
  }
});

test("Stop refused leaves the remote with why; refused as nothing plays there, it closes", async () => {
  const sockets = remoteSockets();
  signedIn({ "POST /api/v1/cast/channel": () => started() });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [kitchen]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  const stops = () => stopsSent(socket);
  await userEvent.click(screen.getByRole("button", { name: /^Stop/ }));
  // Pressed again before its answer: asked once.
  await userEvent.click(screen.getByRole("button", { name: /^Stop/ }));
  expect(stops()).toHaveLength(1);
  act(() => socket.say({ type: "error", id: stops()[0]!.id, code: "unavailable", message: "It's busy. Try again." }));
  await waitFor(() => expect(screen.getAllByText("It's busy. Try again.")).toHaveLength(2));
  expect(screen.getByText("Playing on")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: /^Stop/ }));
  act(() => socket.say({ type: "error", id: stops()[1]!.id, code: "conflict", message: "Nothing plays there." }));
  await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
});

test("the small remote opens to say why Stop didn't", async () => {
  const sockets = remoteSockets();
  signedIn({
    "POST /api/v1/cast/channel": () => started(),
    "GET /api/v1/live/sessions/c1": () => ({ status: 200, body: { ...watching.state, session: "c1" } }),
    "DELETE /api/v1/live/sessions/c1": unanswered,
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [kitchen]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: /^Leave the remote/ }));
  await waitFor(() => expect(at.current).toBe("/live"));
  socket.drop();
  await userEvent.click(await screen.findByRole("button", { name: "Stop Seven on Kitchen TV" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-kitchen"));
  expect(screen.getAllByText(UNREACHABLE)).toHaveLength(2);
});

test("a remote for a channel already playing has its session from the devices' list, kept without a connection", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const sockets = remoteSockets();
    let live = true;
    const sent = signedIn({
      "GET /api/v1/live/sessions/c7": () =>
        live
          ? { status: 200, body: { ...watching.state, session: "c7" } }
          : { status: 410, body: { code: "gone", message: "It ended." } },
    });
    start("/live/watch/ch101?on=t-kitchen");
    const socket = await connected(sockets, [playing(kitchen, { ...seven, session: "c7" })]);
    expect(await screen.findByText("Playing on")).toBeTruthy();
    expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
    socket.drop();
    await act(() => vi.advanceTimersByTimeAsync(6_000));
    expect(screen.getByText("Playing on")).toBeTruthy();
    live = false;
    await act(() => vi.advanceTimersByTimeAsync(8_000));
    await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
  } finally {
    vi.useRealTimers();
  }
});

test("a remote opened from the cast menu has the session, and the next channel's as it follows it there", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    "GET /api/v1/live/sessions/c8": () => ({ status: 200, body: { ...watching.state, session: "c8", channel: nine } }),
    "DELETE /api/v1/live/sessions/c8": () => ({ status: 204 }),
  });
  start("/live");
  const socket = await connected(sockets, [playing(kitchen, { ...seven, session: "c7" })]);
  await userEvent.click(await screen.findByRole("button", { name: /^Casting and remote control/ }));
  await userEvent.click(await screen.findByRole("link", { name: /^Open the remote for Kitchen TV/ }));
  expect(await screen.findByText("Playing on")).toBeTruthy();
  // Channel up on another remote.
  act(() => socket.say({ type: "target", target: playing(kitchen, { ...nine, session: "c8" }) }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-kitchen"));
  socket.drop();
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/live/sessions/c8")).toBe(true));
  expect(sent.some((s) => s.route === "GET /api/v1/live/sessions/c7")).toBe(false);
  await userEvent.click(await screen.findByRole("button", { name: "Stop Nine on Kitchen TV" }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/live/sessions/c8")).toBe(true));
  await waitFor(() => expect(screen.queryByText("Playing on")).toBeNull());
});

test("Stop before the devices are listed closes the remote, and nothing is cast", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    remoteSockets();
    const sent = signedIn({ "POST /api/v1/cast/channel": () => started() });
    start("/live/watch/ch101?on=t-kitchen");
    fireEvent.click(await screen.findByRole("button", { name: /^Stop/ }));
    await waitFor(() => expect(at.current).toBe("/live"));
    await act(() => vi.advanceTimersByTimeAsync(2 * LIST_WITHIN_MS));
    expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
  } finally {
    vi.useRealTimers();
  }
});

/** A cast (or a change of channel) the device hasn't answered yet, and its answer. */
function starting() {
  let answer!: (answered: Answer) => void;
  const answered = new Promise<Answer>((resolve) => (answer = resolve));
  return { handler: () => answered, answer: (to: Answer) => act(async () => answer(to)) };
}
/** What the server answers a cast that Stop gave up. */
const givenUp = {
  status: 503,
  body: { code: "cast_failed", message: "The device didn't play it.", details: { reason: "stopped" } },
};

/** What the server answers a cast the device refuses. */
const refused = { status: 503, body: { code: "cast_failed", message: "It didn't play it." } };
/** What it answers one whose connection went to another channel as it started. */
const takenOver = {
  status: 410,
  body: {
    code: "gone",
    message: "Alex took over this connection to watch Ten.",
    details: { reason: "taken_over", by: "Alex", channel: "Ten" },
  },
};
/** The same, naming the channel, as the server does. */
const refusedOf = (on: { id: string; name: string; number: string }) => ({
  status: 503,
  body: { ...refused.body, details: { channel: on } },
});

test("Stop while a channel starts keeps the remote until the device is stopped, with no word that the cast failed", async () => {
  const sockets = remoteSockets();
  const cast = starting();
  const stop = starting();
  const sent = signedIn({ "POST /api/v1/cast/channel": cast.handler, "DELETE /api/v1/cast/*": stop.handler });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [{ ...kitchen, state: { playing: "playing" } }]);
  expect(await screen.findByText("Starting 101 Seven on")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Stop Seven on Kitchen TV" }));
  const asked = sent.find((s) => s.route === "POST /api/v1/cast/channel")!.body as { id: string };
  await waitFor(() => expect(sent.at(-1)!.route).toBe(`DELETE /api/v1/cast/${asked.id}`));
  // Not answered: the device may go on to play it.
  expect(screen.getByText("Starting 101 Seven on")).toBeTruthy();
  // The cast it gave up answers first.
  await cast.answer(givenUp);
  expect(screen.queryByRole("heading", { name: /couldn't play|didn't/ })).toBeNull();
  expect(screen.getByText("Starting 101 Seven on")).toBeTruthy();
  await stop.answer({ status: 204 });
  await waitFor(() => expect(at.current).toBe("/live"));
  // Another person's film, playing there till then, plays on: a Stop could get there before the cast.
  expect(stopsSent(socket)).toHaveLength(0);
  expect(screen.queryByText("Starting 101 Seven on")).toBeNull();
});

test("Stop that didn't stop a channel starting says why, and the remote goes on to say it plays", async () => {
  const sockets = remoteSockets();
  const cast = starting();
  const stop = starting();
  signedIn({ "POST /api/v1/cast/channel": cast.handler, "DELETE /api/v1/cast/*": stop.handler });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  await screen.findByText("Starting 101 Seven on");
  await userEvent.click(screen.getByRole("button", { name: "Stop Seven on Kitchen TV" }));
  // It plays before Stop is answered.
  await cast.answer(started());
  await stop.answer({ status: 503, body: { code: "unavailable", message: BUSY } });
  await waitFor(() => expect(screen.getAllByText(BUSY)).toHaveLength(2));
  expect(await screen.findByText("Playing on")).toBeTruthy();
});

test("Stop while a device changes channel is asked of the device, and the change it gave up isn't followed", async () => {
  const sockets = remoteSockets();
  const change = starting();
  signedIn({ "POST /api/v1/cast/channel/step": change.handler });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen, { ...seven, session: "c7" })]);
  await screen.findByText("Playing on");
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await screen.findByText("Starting 102 Nine on");
  await userEvent.click(screen.getByRole("button", { name: "Stop Seven on Kitchen TV" }));
  expect(screen.getByText("Starting 102 Nine on")).toBeTruthy();
  await change.answer(givenUp);
  expect(screen.queryByText("The device didn't play it.")).toBeNull();
  stopAnswered(socket);
  await waitFor(() => expect(at.current).toBe("/live"));
});

test("without the devices' connection, Stop while a device changes channel gives up the change, and ends what played", async () => {
  const sockets = remoteSockets();
  const change = starting();
  const sent = signedIn({
    "POST /api/v1/cast/channel/step": change.handler,
    "GET /api/v1/live/sessions/c7": () => ({ status: 200, body: { ...watching.state, session: "c7" } }),
    "DELETE /api/v1/live/sessions/c7": () => ({ status: 204 }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen, { ...seven, session: "c7" })]);
  await screen.findByText("Playing on");
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await screen.findByText("Starting 102 Nine on");
  socket.drop();
  await userEvent.click(screen.getByRole("button", { name: "Stop Seven on Kitchen TV" }));
  await waitFor(() => expect(at.current).toBe("/live"));
  const change102 = sent.find((s) => s.route === "POST /api/v1/cast/channel/step")!.body as { id: string };
  expect(sent.map((s) => s.route).filter((route) => route.startsWith("DELETE"))).toEqual([
    `DELETE /api/v1/cast/${change102.id}`,
    "DELETE /api/v1/live/sessions/c7",
  ]);
});

test("Watch here that can't stop the device stays on the remote and says why, and plays here once it can", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }) });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  playGoesTo(playing(kitchen));
  const here = await screen.findByRole("button", { name: "Watch here to pause" });
  await userEvent.click(here);
  stopRefused(socket);
  // Seen, and said.
  await waitFor(() => expect(screen.getAllByText(BUSY)).toHaveLength(2));
  expect(screen.getByText("Playing on")).toBeTruthy();
  expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
  expect(document.activeElement).toBe(here);
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
  // Play still goes to the device.
  expect(sessionStorage.getItem("bosh.playsOn")).not.toBeNull();
  await userEvent.click(here);
  stopAnswered(socket);
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?here"));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
});

test("This browser, in the remote's panel, closes the panel to say why the device wasn't stopped", async () => {
  const sockets = remoteSockets();
  const sent = signedIn();
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  const cast = await screen.findByRole("button", { name: "Playing on Kitchen TV: choose where it plays" });
  await userEvent.click(cast);
  const panel = await screen.findByRole("dialog", { name: "Watch Seven on" });
  await userEvent.click(within(panel).getByRole("button", { name: /This browser/ }));
  stopRefused(socket);
  await waitFor(() => expect(screen.getAllByText(BUSY)).toHaveLength(2));
  expect(screen.queryByRole("dialog", { name: "Watch Seven on" })).toBeNull();
  expect(document.activeElement).toBe(cast);
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
});

test("Watch here while a channel starts on the device waits for it to be stopped", async () => {
  const sockets = remoteSockets();
  const cast = starting();
  const stop = starting();
  const sent = signedIn({
    "POST /api/v1/cast/channel": cast.handler,
    "DELETE /api/v1/cast/*": stop.handler,
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  await screen.findByText("Starting 101 Seven on");
  await userEvent.click(screen.getByRole("button", { name: "Watch here to pause" }));
  await cast.answer(givenUp);
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
  await stop.answer({ status: 204 });
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?here"));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(true));
});

test("a channel starting, or changing, that the profile's other remote stopped closes this one, with no failure", async () => {
  const sockets = remoteSockets();
  const cast = starting();
  const change = starting();
  signedIn({ "POST /api/v1/cast/channel": cast.handler, "POST /api/v1/cast/channel/step": change.handler });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [kitchen]);
  await screen.findByText("Starting 101 Seven on");
  await cast.answer(givenUp);
  await waitFor(() => expect(at.current).toBe("/live"));
  act(() => socket.say({ type: "target", target: playing(kitchen) }));
  act(() => at.navigate("/live/watch/ch101?on=t-kitchen"));
  await screen.findByText("Playing on");
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await screen.findByText("Starting 102 Nine on");
  await change.answer(givenUp);
  await waitFor(() => expect(at.current).toBe("/live"));
  expect(screen.queryByText("The device didn't play it.")).toBeNull();
});

test("a change made from the cast menu and then stopped isn't told as one that couldn't play", async () => {
  const sockets = remoteSockets();
  const change = starting();
  signedIn({ "POST /api/v1/cast/channel/step": change.handler });
  start("/live");
  const socket = await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  const menu = await screen.findByRole("dialog", { name: "Casting and remote control" });
  await userEvent.click(await within(menu).findByRole("button", { name: /^Channel up on Kitchen TV/ }));
  await userEvent.click(within(menu).getByRole("button", { name: "Stop Seven on Kitchen TV" }));
  stopAnswered(socket);
  await change.answer(givenUp);
  expect(within(menu).queryByText(/The device didn't play it/)).toBeNull();
});

test("a channel stopped elsewhere while its small remote says it starts closes that, and leaves the page alone", async () => {
  const sockets = remoteSockets();
  const cast = starting();
  signedIn({ "POST /api/v1/cast/channel": cast.handler });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  await screen.findByText("Starting 101 Seven on");
  await userEvent.click(screen.getByRole("button", { name: /^Leave the remote/ }));
  await waitFor(() => expect(at.current).toBe("/live"));
  act(() => at.navigate("/search"));
  await waitFor(() => expect(at.current).toBe("/search"));
  await cast.answer(givenUp);
  await waitFor(() => expect(screen.queryByRole("button", { name: "Stop Seven on Kitchen TV" })).toBeNull());
  expect(at.current).toBe("/search");
});

test.each(["whole", "small"])(
  "a change that plays though Stop, pressed in the %s remote, couldn't stop it: the next channel's remote says why",
  async (size) => {
    const sockets = remoteSockets();
    const change = starting();
    const sent = signedIn({ "POST /api/v1/cast/channel/step": change.handler });
    start("/live/watch/ch101?on=t-kitchen");
    const socket = await connected(sockets, [playing(kitchen, { ...seven, session: "c7" })]);
    await screen.findByText("Playing on");
    await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
    await screen.findByText("Starting 102 Nine on");
    if (size === "small") {
      await userEvent.click(screen.getByRole("button", { name: /^Leave the remote/ }));
      await waitFor(() => expect(at.current).toBe("/live"));
    }
    await userEvent.click(await screen.findByRole("button", { name: "Stop Seven on Kitchen TV" }));
    await waitFor(() => expect(stopsSent(socket)).toHaveLength(1));
    await change.answer(started(nine));
    stopRefused(socket);
    await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-kitchen"));
    await waitFor(() => expect(screen.getAllByText(BUSY)).toHaveLength(2));
    expect(screen.getByText("Playing on")).toBeTruthy();
    expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
  },
);

/** The remote of the kitchen's channel, opened on a page whose devices aren't listed yet, and its Watch here pressed. */
async function watchHereUnlisted(routes: Record<string, Route> = {}) {
  const sockets = remoteSockets();
  const sent = signedIn({
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
    "POST /api/v1/cast/channel": () => started(),
    ...routes,
  });
  start("/live/watch/ch101?on=t-kitchen");
  const here = await screen.findByRole("button", { name: "Watch here to pause" });
  await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  fireEvent.click(here);
  const asked = (route: string) => sent.some((s) => s.route === route);
  return {
    socket: sockets.at(-1)!,
    cast: () => asked("POST /api/v1/cast/channel"),
    playsHere: () => asked("POST /api/v1/live/channels/ch101/watch"),
  };
}

test("Watch here before the devices are listed waits for them, and plays here where the device plays nothing of theirs", async () => {
  const { socket, cast, playsHere } = await watchHereUnlisted();
  socket.accept();
  await act(async () => {});
  expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
  expect(screen.getByText("Starting 101 Seven on")).toBeTruthy();
  // What plays there is another person's: it isn't stopped.
  const theirs = { ...kitchen, state: { playing: "playing" } };
  act(() => socket.say({ type: "targets", targets: [theirs, self] }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?here"));
  await waitFor(() => expect(playsHere()).toBe(true));
  expect(stopsSent(socket)).toHaveLength(0);
  expect(cast()).toBe(false);
});

test("Watch here before the devices are listed stops the device that plays the channel, and stays, saying why, where it can't", async () => {
  const { socket, cast, playsHere } = await watchHereUnlisted();
  socket.accept();
  act(() => socket.say({ type: "targets", targets: [playing(kitchen), self] }));
  await waitFor(() => expect(stopsSent(socket)).toHaveLength(1));
  stopRefused(socket);
  await waitFor(() => expect(screen.getAllByText(BUSY)).toHaveLength(2));
  expect(await screen.findByText("Playing on")).toBeTruthy();
  expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
  expect(playsHere()).toBe(false);
  expect(cast()).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: "Watch here to pause" }));
  stopAnswered(socket);
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?here"));
});

test("Watch here on a page whose devices are never listed stays on the remote and says why", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const { cast, playsHere } = await watchHereUnlisted({ "POST /api/v1/cast/channel": starting().handler });
    await act(() => vi.advanceTimersByTimeAsync(LIST_WITHIN_MS));
    await waitFor(() => expect(screen.getAllByText(UNREACHABLE)).toHaveLength(2));
    expect(at.current).toBe("/live/watch/ch101?on=t-kitchen");
    expect(playsHere()).toBe(false);
    // The remote does as it would have.
    expect(cast()).toBe(true);
  } finally {
    vi.useRealTimers();
  }
});

/** Seven, playing on the kitchen's device, moving from its remote to the den's, which is starting it. */
async function movingToTheDen() {
  const sockets = remoteSockets();
  const move = starting();
  const sent = signedIn({
    "POST /api/v1/cast/channel": move.handler,
    "POST /api/v1/live/channels/ch101/watch": () => ({ status: 201, body: watching }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen), den]);
  await userEvent.click(await screen.findByRole("button", { name: "Playing on Kitchen TV: choose where it plays" }));
  const panel = await screen.findByRole("dialog", { name: "Watch Seven on" });
  await userEvent.click(within(panel).getByRole("button", { name: /Living Room Apple TV/ }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-den"));
  await screen.findByText("Starting 101 Seven on");
  return { socket, move, sent };
}
/** The devices a socket was asked to stop, in order. */
const stopped = (socket: FakeSocket) => stopsSent(socket).map((m) => m.target);

test("a channel moved to another device is the server's to stop at the first", async () => {
  const { socket, move, sent } = await movingToTheDen();
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(true));
  expect(asCast(sent.find((s) => s.route === "POST /api/v1/cast/channel"))).toEqual({
    device: "t-den",
    channel: "ch101",
    moves_from: ["t-kitchen"],
  });
  await move.answer(started(seven, "t-den"));
  expect(await screen.findByText("Playing on")).toBeTruthy();
  expect(stopped(socket)).toEqual([]);
  // Moved: Stop is the den's alone.
  await userEvent.click(screen.getByRole("button", { name: "Stop Seven on Living Room Apple TV" }));
  expect(stopped(socket)).toEqual(["t-den"]);
});

test.each([
  ["Stop", "Stop Seven on Living Room Apple TV", "/live"],
  ["Watch here", "Watch here to pause", "/live/watch/ch101?here"],
])("%s while a channel moves to another device stops it at both", async (_, button, then) => {
  const { socket, move, sent } = await movingToTheDen();
  await userEvent.click(screen.getByRole("button", { name: button }));
  expect(stopped(socket)).toEqual(["t-kitchen"]);
  stopAnswered(socket);
  await move.answer(givenUp);
  const moved = sent.find((s) => s.route === "POST /api/v1/cast/channel")!.body as { id: string };
  await waitFor(() => expect(sent.some((s) => s.route === `DELETE /api/v1/cast/${moved.id}`)).toBe(true));
  await waitFor(() => expect(at.current).toBe(then));
});

test("Watch here while a channel moves stays, saying why, where the first device can't be stopped, and the move goes on", async () => {
  const { socket, move, sent } = await movingToTheDen();
  await userEvent.click(screen.getByRole("button", { name: "Watch here to pause" }));
  stopRefused(socket);
  await waitFor(() => expect(screen.getAllByText(BUSY)).toHaveLength(2));
  expect(stopped(socket)).toEqual(["t-kitchen"]);
  expect(at.current).toBe("/live/watch/ch101?on=t-den");
  expect(sent.some((s) => s.route === "POST /api/v1/live/channels/ch101/watch")).toBe(false);
  await move.answer(started(seven, "t-den"));
  expect(await screen.findByText("Playing on")).toBeTruthy();
});

test("Stop as the connection is lost with a channel's move stays, as the first device may play on", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    "GET /api/v1/live/sessions/c1": () => ({ status: 200, body: { ...watching.state, session: "c1" } }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen), den]);
  await userEvent.click(await screen.findByRole("button", { name: "Playing on Kitchen TV: choose where it plays" }));
  const panel = await screen.findByRole("dialog", { name: "Watch Seven on" });
  const there = within(panel).getByRole("button", { name: /Living Room Apple TV/ });
  // Lost as it's chosen: the devices aren't known as its remote opens.
  act(() => {
    socket.drop();
    fireEvent.click(there);
  });
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-den"));
  await userEvent.click(screen.getByRole("button", { name: "Stop Seven on Living Room Apple TV" }));
  await waitFor(() => expect(sockets.at(-1)).not.toBe(socket));
  const again = sockets.at(-1)!;
  act(() => again.accept());
  act(() => again.say({ type: "targets", targets: [playing(kitchen), den] }));
  await waitFor(() => expect(stopped(again)).toEqual(["t-kitchen"]));
  stopRefused(again);
  await waitFor(() => expect(screen.getAllByText(BUSY)).toHaveLength(2));
  // The move goes on: it's asked for as the reason shows, and heard a moment later.
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(true));
  expect(at.current).toBe("/live/watch/ch101?on=t-den");
});

test("a page loaded again after a move that didn't come to be moves the channel still", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({ "POST /api/v1/cast/channel": () => started(seven, "t-den") });
  start("/live/watch/ch101?on=t-den", { state: { name: "Seven", moveFrom: ["t-kitchen"] } });
  await connected(sockets, [playing(kitchen), den]);
  expect(await screen.findByText("Playing on")).toBeTruthy();
  const casts = sent.filter((s) => s.route === "POST /api/v1/cast/channel");
  expect(casts.map(asCast)).toEqual([{ device: "t-den", channel: "ch101", moves_from: ["t-kitchen"] }]);
  // Moved, it's over: loaded again, or gone back to, the page stops nothing there.
  await waitFor(() => expect(at.state).toEqual({ name: "Seven" }));
  expect(at.current).toBe("/live/watch/ch101?on=t-den");
  expect(screen.getByText("Playing on")).toBeTruthy();
});

test("Stop before the devices are listed leaves nothing of a move, whichever channel plays on the first device", async () => {
  const sockets = remoteSockets();
  signedIn();
  // Nine was chosen as Seven moved.
  start("/live/watch/ch102?on=t-den", { state: { name: "Nine", moveFrom: ["t-kitchen"] } });
  await userEvent.click(await screen.findByRole("button", { name: /^Stop/ }));
  const socket = await connected(sockets, [playing(kitchen), den]);
  await waitFor(() => expect(stopped(socket)).toEqual(["t-kitchen"]));
});

test("a channel chosen in the guide as another moves stops that one where it moved from", async () => {
  const { sent } = await movingToTheDen();
  await userEvent.keyboard("g");
  const guide = (await screen.findByRole("heading", { name: "Guide" })).closest("aside")!;
  await userEvent.click(await within(guide).findByRole("button", { name: /Nine/ }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-den"));
  const casts = () => sent.filter((s) => s.route === "POST /api/v1/cast/channel").map(asCast);
  await waitFor(() => expect(casts()).toHaveLength(2));
  expect(casts()[1]).toEqual({ device: "t-den", channel: "ch102", moves_from: ["t-kitchen"] });
});

test("Stop before the devices are listed ends this browser's own session, which was the cast's to end", async () => {
  remoteSockets();
  const sent = signedIn({ "DELETE /api/v1/live/sessions/s1": () => ({ status: 204 }) });
  start("/live/watch/ch101?on=t-kitchen", { state: { replaces: "s1" } });
  await userEvent.click(await screen.findByRole("button", { name: /^Stop/ }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/live/sessions/s1")).toBe(true));
  expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(false);
});

test("a channel moved back before it has moved is the server's to keep at the first device, in one step", async () => {
  const { socket, move, sent } = await movingToTheDen();
  await userEvent.click(screen.getByRole("button", { name: "Playing on Living Room Apple TV: choose where it plays" }));
  const panel = await screen.findByRole("dialog", { name: "Watch Seven on" });
  // Back to the kitchen, which plays it as listed: it may have just moved.
  await userEvent.click(within(panel).getByRole("button", { name: /Kitchen TV/ }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-kitchen"));
  const casts = () => sent.filter((s) => s.route === "POST /api/v1/cast/channel");
  await waitFor(() => expect(casts()).toHaveLength(2));
  expect(asCast(casts()[1])).toEqual({ device: "t-kitchen", channel: "ch101", moves_from: ["t-den"] });
  await move.answer(started());
  expect(await screen.findByText("Playing on")).toBeTruthy();
  expect(stopped(socket)).toEqual([]);
});

const third = { id: "ch103", name: "Channel 103", number: "103" };
const stepsSent = (sent: { route: string; body?: unknown }[]) =>
  sent.filter((s) => s.route === "POST /api/v1/cast/channel/step").map(asCast);

test("Next channel on the off-air card goes on past each channel off air, one a press, on the device", async () => {
  const sockets = remoteSockets();
  const answers = [offAir(nine), offAir(third), started];
  const sent = signedIn({
    "POST /api/v1/cast/channel/step": () => {
      const next = answers.shift()!;
      return typeof next === "function" ? next({ id: "ch104", name: "Ten", number: "104" }) : next;
    },
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await screen.findByRole("heading", { name: "Nine isn't on air right now" });
  expect(screen.getByText("Kitchen TV keeps playing what it was.")).toBeTruthy();
  const next = () => screen.getByRole("button", { name: "Next channel on Kitchen TV" });
  await waitFor(() => expect(document.activeElement).toBe(next()));
  await userEvent.click(next());
  await screen.findByRole("heading", { name: "Channel 103 isn't on air right now" });
  await waitFor(() => expect(document.activeElement).toBe(next()));
  // Page Down on the keyboard's remote goes the other way; Page Up as the button does.
  await userEvent.keyboard("{PageUp}");
  await waitFor(() => expect(at.current).toBe("/live/watch/ch104?on=t-kitchen"));
  const step = { device: "t-kitchen", direction: "next" };
  expect(stepsSent(sent)).toEqual([step, { ...step, from: "ch102" }, { ...step, from: "ch103" }]);
});

test("the off-air card says which channel starts next, and one that can't be tried again from there", async () => {
  const sockets = remoteSockets();
  const change = starting();
  const sent = signedIn({
    "POST /api/v1/cast/channel": () => offAir(seven),
    "POST /api/v1/cast/channel/step": change.handler,
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  await screen.findByRole("heading", { name: "Seven isn't on air right now" });
  // It plays nothing: nothing is said to play on.
  expect(screen.queryByText("Kitchen TV keeps playing what it was.")).toBeNull();
  await waitFor(() => expect(screen.getByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" })).toBeTruthy());
  await userEvent.click(screen.getByRole("button", { name: "Next channel on Kitchen TV" }));
  expect(await screen.findByText("Starting 102 Nine on")).toBeTruthy();
  await change.answer(refused);
  await screen.findByRole("heading", { name: "Kitchen TV couldn't play Nine" });
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() =>
    expect(stepsSent(sent)).toEqual(Array(2).fill({ device: "t-kitchen", direction: "next", from: "ch101" })),
  );
});

test("the off-air card says the device stopped, where its channel's connection had to go for it", async () => {
  const sockets = remoteSockets();
  const answer = offAir(nine);
  signedIn({
    "POST /api/v1/cast/channel/step": () => ({
      ...answer,
      body: { ...answer.body, details: { ...answer.body.details, stopped: true } },
    }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  // The devices' list still has it playing.
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await screen.findByRole("heading", { name: "Nine isn't on air right now" });
  expect(screen.getByText("Kitchen TV stopped what it was playing to make way for it.")).toBeTruthy();
  expect(screen.queryByText("Kitchen TV keeps playing what it was.")).toBeNull();
});

test.each([
  ["that failed", refused],
  ["with no connection free", busy()],
])("Page Up goes on past a channel %s", async (_, answer) => {
  const sockets = remoteSockets();
  const sent = signedIn({
    "POST /api/v1/cast/channel": () => answer,
    "POST /api/v1/cast/channel/step": () => started(nine),
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  await screen.findByRole("alert");
  await userEvent.keyboard("{PageUp}");
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-kitchen"));
  expect(stepsSent(sent)).toEqual([{ device: "t-kitchen", direction: "next", from: "ch101" }]);
});

test("Page Up goes on past each channel that fails in turn, off a card with nothing playing", async () => {
  const sockets = remoteSockets();
  const answers = [offAir(nine), busy(third), refusedOf(seven), refusedOf(nine), refused];
  const sent = signedIn({
    "POST /api/v1/cast/channel": () => offAir(seven),
    "POST /api/v1/cast/channel/step": () => answers.shift()!,
    // Round at the end of its three, and in a lineup it can't be placed in, the next is known by the answers alone.
    "GET /api/v1/live/channels/place": () => ({ status: 200, body: { place: null } }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  await screen.findByRole("heading", { name: "Seven isn't on air right now" });
  for (const card of [
    "Nine isn't on air right now",
    /No connection free/,
    "Kitchen TV couldn't play Seven",
    "Kitchen TV couldn't play Nine",
    "Kitchen TV couldn't play this channel",
  ]) {
    await userEvent.keyboard("{PageUp}");
    await screen.findByRole("heading", { name: card });
  }
  expect(stepsSent(sent)).toEqual(
    ["ch101", "ch102", "ch103", "ch101", "ch102"].map((from) => ({ device: "t-kitchen", direction: "next", from })),
  );
});

test("a run of channels goes on past one off air, busy or refused, though the device plays its own on", async () => {
  const sockets = remoteSockets();
  const answers = [offAir(nine), busy(third), refusedOf(seven), refusedOf(nine)];
  const sent = signedIn({ "POST /api/v1/cast/channel/step": () => answers.shift()! });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await screen.findByText("Playing on");
  for (const card of [
    "Nine isn't on air right now",
    /No connection free/,
    "Kitchen TV couldn't play Seven",
    "Kitchen TV couldn't play Nine",
  ]) {
    await userEvent.keyboard("{PageUp}");
    await screen.findByRole("heading", { name: card });
  }
  const step = { device: "t-kitchen", direction: "next" };
  expect(stepsSent(sent)).toEqual([step, ...["ch102", "ch103", "ch101"].map((from) => ({ ...step, from }))]);
});

test("a change of channel given up for the next isn't taken for how that one went", async () => {
  const sockets = remoteSockets();
  const stream = events();
  const [first, second] = [starting(), starting()];
  const handlers = [first.handler, second.handler];
  const sent = signedIn({ "POST /api/v1/cast/channel/step": () => handlers.shift()!() });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  act(() => stream.send("cast_stopped", stopOf({ reason: "off_air" })));
  act(() => socket.say({ type: "target", target: kitchen }));
  await userEvent.click(await screen.findByRole("button", { name: "Next channel on Kitchen TV" }));
  await vi.waitFor(() => expect(stepsSent(sent)).toHaveLength(2));
  await first.answer(refused);
  expect(screen.getByText("Starting 102 Nine on")).toBeTruthy();
  await second.answer(refusedOf(nine));
  await screen.findByRole("heading", { name: "Kitchen TV couldn't play Nine" });
});

test("a stop for the channel tried before isn't said of the one refused after it", async () => {
  const sockets = remoteSockets();
  const stream = events();
  const change = starting();
  const handlers = [async () => offAir(nine), change.handler];
  const sent = signedIn({ "POST /api/v1/cast/channel/step": () => handlers.shift()!() });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await userEvent.click(await screen.findByRole("button", { name: "Next channel on Kitchen TV" }));
  await vi.waitFor(() => expect(stepsSent(sent)).toHaveLength(2));
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  act(() => stream.send("cast_stopped", stopOf({ reason: "change_failed", changed_to: "Nine" })));
  await change.answer(refusedOf(third));
  await screen.findByRole("heading", { name: "Kitchen TV couldn't play Channel 103" });
});

test("a channel that stopped for one of its own reasons keeps its card, whatever its change then came to", async () => {
  const sockets = remoteSockets();
  const stream = events();
  const change = starting();
  signedIn({ "POST /api/v1/cast/channel/step": change.handler });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  act(() => stream.send("cast_stopped", stopOf({ reason: "taken_over", by: "Alex" })));
  act(() => socket.say({ type: "target", target: kitchen }));
  await screen.findByRole("heading", { name: "Alex took over the connection" });
  await change.answer(offAir(nine));
  expect(screen.getByRole("heading", { name: "Alex took over the connection" })).toBeTruthy();
});

test.each([true, false])(
  "a step that let its channel's connection go and then wants a PIN goes on from it, or says so: paired %s",
  async (paired) => {
    const sockets = remoteSockets();
    const stream = events();
    const pin = wantsPin();
    const answers = [pin["POST /api/v1/cast/channel"]!, () => started(nine, "t-den")];
    const sent = signedIn({ ...pin, "POST /api/v1/cast/channel/step": (...asked) => answers.shift()!(...asked) });
    start("/live/watch/ch101?on=t-den");
    const socket = await connected(sockets, [playing(den)]);
    await userEvent.click(await screen.findByRole("button", { name: "Channel up on Living Room Apple TV: 102 Nine" }));
    const show = await screen.findByRole("button", { name: "Show a PIN on the TV" });
    await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
    act(() => stream.send("cast_stopped", stopOf({ device: "t-den", reason: "change_failed", changed_to: "Nine" })));
    act(() => socket.say({ type: "target", target: den }));
    if (!paired) {
      await userEvent.click(screen.getByRole("button", { name: "Not now" }));
      await screen.findByRole("heading", { name: "Nine didn't start on Living Room Apple TV" });
      return;
    }
    await userEvent.click(show);
    await userEvent.type(await screen.findByRole("textbox", { name: "PIN" }), "1234{Enter}");
    await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-den"));
    expect(stepsSent(sent).at(-1)).toEqual({ device: "t-den", direction: "next", from: "ch101" });
  },
);

test("a step to a device that wants its PIN asks for it, then takes the step", async () => {
  const sockets = remoteSockets();
  const pin = wantsPin();
  const answers = [pin["POST /api/v1/cast/channel"]!, () => started(nine, "t-den")];
  const sent = signedIn({ ...pin, "POST /api/v1/cast/channel/step": (...asked) => answers.shift()!(...asked) });
  start("/live/watch/ch101?on=t-den");
  await connected(sockets, [playing(den)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Living Room Apple TV: 102 Nine" }));
  await userEvent.click(await screen.findByRole("button", { name: "Show a PIN on the TV" }));
  await userEvent.type(await screen.findByRole("textbox", { name: "PIN" }), "1234{Enter}");
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-den"));
  const step = { device: "t-den", direction: "next" };
  expect(stepsSent(sent)).toEqual([step, step]);
});

test("Next channel once a channel went off air on the device goes on from it, with no neighbor known", async () => {
  const sockets = remoteSockets();
  const stream = events();
  const sent = signedIn({
    "POST /api/v1/cast/channel/step": () => started(nine),
    // A lineup it can't be placed in: no numbers.
    "GET /api/v1/live/channels/place": () => ({ status: 200, body: { place: null } }),
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  await screen.findByText("Playing on");
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  act(() => stream.send("cast_stopped", stopOf({ reason: "off_air" })));
  act(() => socket.say({ type: "target", target: kitchen }));
  await userEvent.click(await screen.findByRole("button", { name: "Next channel on Kitchen TV" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-kitchen"));
  expect(stepsSent(sent)).toEqual([{ device: "t-kitchen", direction: "next", from: "ch101" }]);
});

test.each(["before", "after"])(
  "a step the device refuses, dropping its channel, has one reason: its stop heard %s the answer",
  async (when) => {
    const sockets = remoteSockets();
    const stream = events();
    const change = starting();
    const sent = signedIn({ "POST /api/v1/cast/channel/step": change.handler });
    start("/live/watch/ch101?on=t-kitchen");
    const socket = await connected(sockets, [playing(kitchen)]);
    await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
    await vi.waitFor(() => expect(stepsSent(sent)).toHaveLength(1));
    await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
    const stop = () => {
      act(() => stream.send("cast_stopped", stopOf({ reason: "change_failed", changed_to: "Nine" })));
      act(() => socket.say({ type: "target", target: kitchen }));
    };
    if (when === "before") stop();
    await change.answer(refused);
    if (when === "after") stop();
    await screen.findByRole("heading", { name: "Nine didn't start on Kitchen TV" });
    expect(screen.getByText("Seven stopped on Kitchen TV to make way for Nine, which didn't start.")).toBeTruthy();
    // Past when a reason alone would have been said.
    await new Promise((resolve) => setTimeout(resolve, DROPPED_WITHIN_MS + 200));
    expect(screen.queryByText("It didn't play it.")).toBeNull();
    expect(screen.getByRole("heading", { name: "Nine didn't start on Kitchen TV" })).toBeTruthy();
  },
);

test.each(["before", "after"])(
  "a step whose connection is taken as it starts, dropping its channel, has one reason: its stop heard %s the answer",
  async (when) => {
    const sockets = remoteSockets();
    const stream = events();
    const change = starting();
    const sent = signedIn({ "POST /api/v1/cast/channel/step": change.handler });
    start("/live/watch/ch101?on=t-kitchen");
    const socket = await connected(sockets, [playing(kitchen)]);
    await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
    await vi.waitFor(() => expect(stepsSent(sent)).toHaveLength(1));
    await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
    const stop = () => {
      act(() => stream.send("cast_stopped", stopOf({ reason: "change_failed", changed_to: "Nine" })));
      act(() => socket.say({ type: "target", target: kitchen }));
    };
    if (when === "before") stop();
    await change.answer(takenOver);
    if (when === "after") stop();
    await screen.findByRole("heading", { name: "Nine didn't start on Kitchen TV" });
    // Past when a reason alone would have been said.
    await new Promise((resolve) => setTimeout(resolve, DROPPED_WITHIN_MS + 200));
    expect(screen.queryByText(takenOver.body.message)).toBeNull();
  },
);

test("a step the device refuses, playing its channel on, says why", async () => {
  const sockets = remoteSockets();
  signedIn({
    "POST /api/v1/cast/channel/step": () => refused,
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await waitFor(() => expect(document.querySelector(".p-notice")?.textContent).toBe("It didn't play it."), {
    timeout: 3000,
  });
  expect(screen.getByText("Playing on")).toBeTruthy();
});

/** What `overRule` asks for: a rule to change, and the libraries it may record into. */
const ruleRoutes: Record<string, Route> = {
  "GET /api/v1/libraries": () => ({
    status: 200,
    body: { items: [{ id: "lib-tv", name: "TV Shows", kind: "shows", hidden: false }] },
  }),
  "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [silo] } }),
  "GET /api/v1/live/schedule": () => ({ status: 200, body: { items: [] } }),
  "GET /api/v1/live/recordings": () => ({ status: 200, body: { items: [] } }),
};
/** Goes to the rules' page, what plays small over it, and changes one: a dialog with changes not saved. */
async function overRule() {
  act(() => at.navigate("/live/recordings/rules"));
  await userEvent.click(await screen.findByRole("button", { name: /^Silo/ }));
  const editor = await screen.findByRole("dialog", { name: "Recording rule" });
  await userEvent.click(within(editor).getByRole("radio", { name: "High" }));
  return editor;
}

test("a change refused over a rule being changed leaves the rule be, and the small remote says why", async () => {
  const sockets = remoteSockets();
  const change = starting();
  signedIn({ ...ruleRoutes, "POST /api/v1/cast/channel/step": change.handler });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  const editor = await overRule();
  await change.answer(refusedOf(nine));
  // Heard over the dialog, and to read in the bar for as long as it waits.
  await waitFor(() => expect(editor.querySelector("#announce")?.textContent).toBe("It didn't play it."), {
    timeout: DROPPED_WITHIN_MS + 2000,
  });
  expect(at.current).toBe("/live/recordings/rules");
  expect(within(editor).getByRole("radio", { name: "High" })).toHaveProperty("checked", true);
  expect(screen.getByText("It didn't play it.", { selector: ".p-mini-said" })).toBeTruthy();
  expect(document.querySelector(".lv-player > [aria-live]")!.textContent).not.toBe("It didn't play it.");
  // Opened, it's said there.
  await userEvent.click(within(editor).getByRole("radio", { name: "Normal" }));
  await userEvent.click(within(editor).getByRole("button", { name: "Cancel" }));
  await userEvent.click(await screen.findByRole("button", { name: "Open the remote" }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch101?on=t-kitchen"));
  expect(screen.getByText("It didn't play it.", { selector: ".p-notice" })).toBeTruthy();
});

const NINE_PLAYS = "Nine is playing on Kitchen TV.";
/** What's read out over the page: by the region that no remote takes with it. */
const announced = () => document.querySelector("#announce")?.textContent;

test.each(["over a dialog", "with none open"])("a change of channel that works is read out once, %s", async (as) => {
  const sockets = remoteSockets();
  const change = starting();
  signedIn({ ...ruleRoutes, "POST /api/v1/cast/channel/step": change.handler });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  const editor = as === "over a dialog" ? await overRule() : null;
  await change.answer(started(nine));
  await waitFor(() => expect(announced()).toBe(NINE_PLAYS));
  if (editor) {
    expect(document.querySelector("#announce")!.closest("dialog")).toBe(editor);
    expect(at.current).toBe("/live/recordings/rules");
    expect(within(editor).getByRole("radio", { name: "High" })).toHaveProperty("checked", true);
  } else expect(at.current).toBe("/live/watch/ch102?on=t-kitchen");
  // Not by the remote behind it too, nor by the one that takes its place.
  expect(spoken()).toBe("");
});

test("a channel that starts while a dialog is open over its small remote is read out over it, once", async () => {
  const sockets = remoteSockets();
  const cast = starting();
  const sent = signedIn({ ...ruleRoutes, "POST /api/v1/cast/channel": cast.handler });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [kitchen]);
  await waitFor(() => expect(sent.some((r) => r.route === "POST /api/v1/cast/channel")).toBe(true));
  const editor = await overRule();
  await cast.answer(started());
  await waitFor(() => expect(editor.querySelector("#announce")?.textContent).toBe("Seven is playing on Kitchen TV."));
  expect(spoken()).not.toBe("Seven is playing on Kitchen TV.");
});

/** The whole remote, changing channel up as Record's options are opened over it. */
async function changingUnderOptions() {
  const sockets = remoteSockets();
  const change = starting();
  signedIn({
    ...ruleRoutes,
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/cast/channel/step": change.handler,
  });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await userEvent.click(await screen.findByRole("button", { name: "Record" }));
  await userEvent.click(await screen.findByRole("button", { name: /^Options/ }));
  return { change, options: await screen.findByRole("dialog", { name: "Record" }) };
}

test("a change that works under a dialog of the remote's, which goes with it, is still read out", async () => {
  const { change, options } = await changingUnderOptions();
  await change.answer(started(nine));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?on=t-kitchen"));
  await waitFor(() => expect(announced()).toBe(NINE_PLAYS));
  expect(options.isConnected).toBe(false);
  expect(spoken()).toBe("");
});

test("Stop answered under a dialog of the remote's, which goes with it, is still read out", async () => {
  const sockets = remoteSockets();
  const stops = starting();
  signedIn({
    ...ruleRoutes,
    "GET /api/v1/live/rules": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/cast/channel": () => started(),
    "DELETE /api/v1/live/sessions/c1": stops.handler,
  });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [kitchen]);
  await screen.findByText("Playing on");
  // Not by a command: the answer is the server's.
  act(() => socket.onclose?.({ code: 1006 } as CloseEvent));
  await userEvent.click(screen.getByRole("button", { name: /^Stop/ }));
  await userEvent.click(await screen.findByRole("button", { name: "Record" }));
  await userEvent.click(await screen.findByRole("button", { name: /^Options/ }));
  const options = await screen.findByRole("dialog", { name: "Record" });
  await stops.answer({ status: 204 });
  await waitFor(() => expect(options.isConnected).toBe(false));
  await waitFor(() => expect(announced()).toBe("Stopped Seven on Kitchen TV."));
});

test("a change refused under a dialog over the whole remote is read out over it, once", async () => {
  const { change, options } = await changingUnderOptions();
  await change.answer(refused);
  await waitFor(() => expect(options.querySelector("#announce")?.textContent).toBe("It didn't play it."), {
    timeout: DROPPED_WITHIN_MS + 2000,
  });
  expect(spoken()).not.toBe("It didn't play it.");
});

test("channel up in the remote goes on past a channel the device refused, playing its own on", async () => {
  const sockets = remoteSockets();
  // The server names the channel it asked the device for: with no word from it, none was refused.
  let unheard = true;
  const sent = signedIn({ "POST /api/v1/cast/channel/step": () => (unheard ? refused : refusedOf(nine)) });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await waitFor(() => expect(stepsSent(sent)).toHaveLength(1));
  unheard = false;
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 103 Channel 103" }));
  // The other way counts from what plays.
  await userEvent.click(await screen.findByRole("button", { name: /^Channel down on Kitchen TV/ }));
  await waitFor(() =>
    expect(stepsSent(sent)).toEqual([
      { device: "t-kitchen", direction: "next" },
      { device: "t-kitchen", direction: "next" },
      { device: "t-kitchen", direction: "next", from: "ch102" },
      { device: "t-kitchen", direction: "previous" },
    ]),
  );
  expect(screen.queryByRole("heading", { name: /couldn't play/ })).toBeNull();
});

test("channel up in the remote that came round to its own channel tries the refused one again", async () => {
  const sockets = remoteSockets();
  const answers = [refusedOf(nine), started(), refusedOf(nine)];
  const sent = signedIn({ "POST /api/v1/cast/channel/step": () => answers.shift()! });
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 103 Channel 103" }));
  await userEvent.click(await screen.findByRole("button", { name: "Channel up on Kitchen TV: 102 Nine" }));
  await waitFor(() => expect(answers).toEqual([]));
  expect(stepsSent(sent).map((step) => (step as { from?: string }).from)).toEqual([undefined, "ch102", undefined]);
});

test("a channel chosen over another the device then drops says how its own cast went, not that one's", async () => {
  const sockets = remoteSockets();
  const stream = events();
  const cast = starting();
  const sent = signedIn({ "POST /api/v1/cast/channel": cast.handler });
  start("/live/watch/ch102?on=t-kitchen");
  await connected(sockets, [playing(kitchen)]);
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/cast/channel")).toBe(true));
  await vi.waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  act(() => stream.send("cast_stopped", stopOf({ reason: "change_failed", changed_to: "Nine" })));
  expect(screen.queryByRole("alert")).toBeNull();
  await cast.answer(refused);
  await screen.findByRole("heading", { name: "Kitchen TV couldn't play Nine" });
});

/** The guide with a work behind each channel's program: 101's a film, 102's an episode, 103's none. */
const matched = (_: unknown, url: URL) => {
  const body = rows(url);
  for (const row of body.rows)
    Object.assign(
      row.programs[0]!,
      { ch101: { work: "w-film", movie: true }, ch102: { work: "w-episode" } }[row.channel.id],
    );
  return { status: 200, body };
};

test("the remote draws the program's picture behind where it plays, and stays plain without one", async () => {
  const sockets = remoteSockets();
  signedIn({ "GET /api/v1/live/guide": matched });
  start("/live/watch/ch101?on=t-kitchen");
  const socket = await connected(sockets, [playing(kitchen)]);
  await screen.findByText("Playing on");
  const picture = () => document.querySelector<HTMLImageElement>(".p-frame > img");
  await waitFor(() => expect(picture()?.getAttribute("src")).toMatch(/w-film\/artwork\/backdrop\?width=/));
  // It's drawn as it comes, not in strips, and says nothing the title doesn't.
  expect(picture()!.classList.contains("loaded")).toBe(false);
  fireEvent.load(picture()!);
  expect(picture()!.classList.contains("loaded")).toBe(true);
  expect(picture()!.alt).toBe("");
  // The next channel's is its own program's, not drawn until it's come.
  act(() => socket.say({ type: "target", target: playing(kitchen, nine) }));
  await waitFor(() => expect(picture()?.getAttribute("src")).toMatch(/w-episode\/artwork\/thumb/));
  expect(picture()!.classList.contains("loaded")).toBe(false);
  // No picture of the work's to be had: plain, with nothing in its place.
  fireEvent.error(picture()!);
  fireEvent.error(picture()!);
  expect(document.querySelector(".p-frame > :not(.lv-castframe-mark)")).toBeNull();
  // A program that's no work of the library's.
  act(() => socket.say({ type: "target", target: playing(kitchen, third) }));
  await waitFor(() => expect(at.current).toBe("/live/watch/ch103?on=t-kitchen"));
  await screen.findByRole("heading", { name: /Show 103/ });
  expect(document.querySelector(".p-frame > :not(.lv-castframe-mark)")).toBeNull();
});

test("on a device, a channel's name written right to left is by itself in the cast menu, the remote and the small player", async () => {
  const sockets = remoteSockets();
  const name = "ערוץ הסרטים";
  signedIn({
    "GET /api/v1/live/guide": (_, url) => {
      const body = rows(url);
      for (const { channel } of body.rows) if (channel.id === "ch101") channel.name = name;
      return { status: 200, body };
    },
  });
  /** The one line reading `text`, and the names in it that have their own direction. */
  const names = (text: string) => {
    const line = [...document.querySelectorAll("small, p, small > span")].find((e) => e.textContent!.startsWith(text))!;
    return [...line.querySelectorAll("[dir=auto]")].map((e) => e.textContent);
  };
  start("/live/watch/ch101?on=t-kitchen");
  await connected(sockets, [playing(kitchen, { ...seven, name })]);
  await waitFor(() => expect(names(`101 ${name}`)).toEqual([name]));
  await userEvent.click(await screen.findByRole("button", { name: "Leave the remote (Kitchen TV keeps playing)" }));
  await waitFor(() => expect(names(`101 ${name} · on Kitchen TV`)).toEqual([name]));
  await userEvent.click(await screen.findByRole("button", { name: "Casting and remote control" }));
  await waitFor(() => expect(names(`Live · 101 ${name}`)).toEqual([name]));
});

test("where a channel plays, a device's name written right to left has its own direction", async () => {
  const sockets = remoteSockets();
  signedIn();
  start("/live");
  await connected(sockets, [playing({ ...kitchen, name: HEBREW }, { ...seven, name: ARABIC })]);
  const channel = await screen.findByRole("link", { name: new RegExp(`playing on ${HEBREW}`) });
  expect(leftToRight(channel)).toEqual([]);
  await userEvent.click(screen.getByRole("button", { name: /^Casting and remote control/ }));
  const menu = await screen.findByRole("dialog", { name: "Casting and remote control" });
  await within(menu).findByRole("link", { name: new RegExp(`^Open the remote for ${HEBREW}`) });
  expect(leftToRight(menu)).toEqual([]);
  await userEvent.keyboard("{Escape}");
  await userEvent.click(channel);
  await userEvent.click(await screen.findByRole("button", { name: `Leave the remote (${HEBREW} keeps playing)` }));
  await waitFor(() => expect(document.querySelector(".p-mini-bar")!.textContent).toContain(`on ${HEBREW}`));
  expect(leftToRight(document.querySelector(".p-mini-bar")!)).toEqual([]);
});

test("choosing a group while watching sends one channel request and keeps the picture on refusal", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  const sent = signedIn({
    ...watches(101),
    ...groupDevices,
    [sessionStart]: () => ({ status: 422, body: { code: "invalid", message: "Check this group." } }),
  });
  start("/live/watch/ch101");
  await connected(sockets, [kitchen, mac]);
  await pictureComes(1);
  act(() => chooseGroup({ once: true, members: ["a", "b"] }));
  expect(await screen.findByText(/Check the selection in Casting/, { selector: ".p-notice" })).toBeTruthy();
  expect(sent.filter((r) => r.route === sessionStart).map((r) => r.body)).toEqual([
    { channel: "ch101", members: ["a", "b"] },
  ]);
  expect(
    sent.some((r) => r.route === "DELETE /api/v1/live/sessions/s1" || r.route === "POST /api/v1/cast/channel"),
  ).toBe(false);
});

test.each([true, false])(
  "Watch sends one group request, shared controls respect the live point (at live: %s)",
  async (atLive) => {
    const sockets = remoteSockets();
    const session = playingGroup(atLive);
    let started = false;
    const sent = signedIn({
      ...groupDevices,
      [sessionStart + "/together"]: () => ({ status: 204 }),
      [sessionStart]: () => {
        started = true;
        return { status: 201, body: session };
      },
      "GET /api/v1/playback/synchronized-sessions": () => ({ status: 200, body: started ? [session] : [] }),
    });
    start("/live");
    await connected(sockets, [kitchen, mac]);
    act(() => chooseGroup({ once: true, members: ["a", "b"] }));
    await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven on 2 devices" }));
    await waitFor(() =>
      expect(sent.filter((r) => r.route === sessionStart).map((r) => r.body)).toEqual([
        { channel: "ch101", members: ["a", "b"] },
      ]),
    );
    await waitFor(() => expect(at.current).toBe("/live"));
    expect(sent.some((r) => r.route.endsWith("/watch") || r.route === "POST /api/v1/cast/channel")).toBe(false);
    await userEvent.click(await screen.findByRole("button", { name: /^Casting and remote control/ }));
    const controls = within(await screen.findByRole("group", { name: "Seven" }));
    if (atLive) {
      for (const name of ["Back to live", "Forward 10 seconds"]) {
        const button = controls.getByRole("button", { name });
        expect(button.hasAttribute("disabled")).toBe(true);
        await userEvent.click(button);
      }
      expect(sent.some((r) => r.route === sessionStart + "/together")).toBe(false);
      return;
    }
    for (const name of ["Channel down", "Back 10 seconds", "Back to live", "Forward 10 seconds", "Channel up"])
      await userEvent.click(controls.getByRole("button", { name }));
    await waitFor(() =>
      expect(sent.filter((r) => r.route === sessionStart + "/together").map((r) => r.body)).toEqual([
        { action: "previous" },
        { action: "seek", position_ms: 1500 },
        { action: "live" },
        { action: "seek", position_ms: 21500 },
        { action: "next" },
      ]),
    );
  },
);

test("a refused group Watch offers a way back to the guide without starting here", async () => {
  const sockets = remoteSockets();
  const sent = signedIn({
    ...groupDevices,
    [sessionStart]: () => ({ status: 409, body: { code: "no_connection_free", message: "No connection is free." } }),
  });
  start("/live");
  await connected(sockets, [kitchen, mac]);
  act(() => chooseGroup({ once: true, members: ["a", "b"] }));
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven on 2 devices" }));
  await screen.findByText("No connection is free.");
  const back = await screen.findByRole("button", { name: "The guide" });
  expect(document.activeElement).toBe(back);
  await userEvent.keyboard("{Enter}");
  await waitFor(() => expect(at.current).toBe("/live"));
  expect(sent.some((r) => r.route.endsWith("/watch") || r.route === "POST /api/v1/cast/channel")).toBe(false);
});

test.each(["full", "mini", "expanded", "guide", "band"])(
  "a %s group receiver stays in its session until stopped or unavailable",
  async (size) => {
    const sockets = remoteSockets();
    const sent = signedIn({
      ...watches(101),
      ...preparingGroup,
    });
    start("/live");
    const socket = await connected(sockets, []);
    const plan = livePlan;
    act(() => socket.say({ type: "sync", plan }));
    await waitFor(() => expect(at.current).toBe("/live/watch/ch101"));
    const stop = await screen.findByRole("button", { name: "Stop Seven on Match day" });
    await userEvent.click(stop);
    await screen.findByText("Change refused.");
    expect(sent.find((r) => r.route === sessionStart + "/group")?.body).toEqual({ action: "stop" });
    expect(at.current).toBe("/live/watch/ch101");
    const down = screen.getByRole("button", { name: /^Channel down/ });
    expect(down.hasAttribute("aria-disabled")).toBe(false);
    await userEvent.keyboard("j");
    await screen.findByText("Seek refused.");
    await userEvent.click(down);
    await screen.findByText("Change refused.");
    expect(sent.filter((r) => r.route === sessionStart + "/group").at(-1)?.body).toEqual({ action: "previous" });
    if (size === "band") {
      await userEvent.keyboard("g");
      await screen.findByRole("heading", { name: "Guide" });
    } else if (size !== "full") {
      await userEvent.keyboard("{Escape}");
      await waitFor(() => expect(at.current).toBe("/live"));
      if (size === "expanded" || size === "guide") {
        if (size === "guide") await userEvent.click(await screen.findByRole("link", { name: /^Watch 101 Seven/ }));
        else await userEvent.click(await screen.findByRole("button", { name: /Open the player.*Match day/i }));
        await waitFor(() => expect(at.current).toBe("/live/watch/ch101"));
        act(() => socket.say({ type: "sync", plan: { ...plan, revision: 2, ticket: null, live: null, mode: "stop" } }));
        await waitFor(() => expect(at.current).toBe("/live"));
        expect(sent.some((r) => r.route.endsWith("/watch"))).toBe(false);
        return;
      }
    }
    act(() =>
      socket.say({ type: "sync", plan: { ...plan, revision: 2, ticket: null, live: null, mode: "unavailable" } }),
    );
    await screen.findByText("The channel stopped playing here.");
    act(() => chooseGroup({ once: true, members: ["a", "b"] }));
    await userEvent.keyboard("{PageUp}{PageDown}");
    expect(at.current).toBe("/live/watch/ch101");
    const back = screen.getByRole("button", { name: "The guide" });
    expect(document.activeElement).toBe(back);
    if (size === "band") await userEvent.keyboard("g");
    else await userEvent.click(back);
    await waitFor(() => expect(at.current).toBe("/live"));
    expect(sent.some((r) => r.route.endsWith("/watch"))).toBe(false);
  },
);

test("Watch here stays local across channel changes with a saved destination", async () => {
  vi.mocked(playHls).mockClear();
  const sockets = remoteSockets();
  const sent = signedIn({ ...watches(101), ...watches(102), ...groupDevices });
  start("/live");
  await connected(sockets, [kitchen, mac]);
  act(() => chooseGroup({ once: true, members: ["a", "b"] }));
  act(() => at.navigate("/live/watch/ch101?here"));
  await pictureComes(1);
  await userEvent.keyboard("{PageUp}");
  await waitFor(() => expect(at.current).toBe("/live/watch/ch102?here"));
  await pictureComes(2);
  expect(sent.some((r) => r.route === sessionStart)).toBe(false);
});

test.each([false, true])("leaving a cold tune retires only that session with a second Watch: %s", async (again) => {
  const sockets = remoteSockets();
  const tuning = starting();
  let attempts = 0;
  const sent = signedIn({
    ...groupDevices,
    [sessionStart]: async () =>
      ++attempts === 1
        ? tuning.handler()
        : { status: 409, body: { code: "no_connection_free", message: "No connection is free." } },
    [sessionStart + "/late"]: () => ({ status: 204 }),
  });
  start("/live");
  await connected(sockets, [kitchen, mac]);
  act(() => chooseGroup({ once: true, members: ["a", "b"] }));
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven on 2 devices" }));
  await waitFor(() => expect(sent.some((r) => r.route === sessionStart)).toBe(true));
  act(() => at.navigate("/live"));
  await waitFor(() => expect(at.current).toBe("/live"));
  if (again) {
    await userEvent.click(await screen.findByRole("link", { name: "Watch 102 Nine on 2 devices" }));
    await screen.findByText("No connection is free.");
  }
  await tuning.answer({ status: 201, body: { id: "late", members: [] } });
  await waitFor(() => expect(sent.find((r) => r.route === sessionStart + "/late")?.body).toEqual({ action: "stop" }));
  expect(at.current).toBe(again ? "/live/watch/ch102" : "/live");
});

test.each(["plan", "list"])("Back and a second Watch survive the first start’s late %s", async (late) => {
  const sockets = remoteSockets();
  const first = starting();
  const next = starting();
  let attempts = 0;
  const created = { status: 201, body: { id: "late", members: [] } };
  const sent = signedIn({
    ...groupDevices,
    ...watches(101),
    [sessionStart]: async () => (++attempts === 1 ? (late === "plan" ? first.handler() : created) : next.handler()),
    [sessionStart + "/late"]: () => ({ status: 204 }),
    "GET /api/v1/playback/synchronized-sessions": () =>
      late === "list" && attempts === 1 ? first.handler() : Promise.resolve({ status: 200, body: [] }),
    "GET /api/v1/time": () => ({ status: 200, body: { at_ms: Math.round(performance.now()) + 1000 } }),
  });
  start("/live");
  const socket = await connected(sockets, [kitchen, mac]);
  act(() => chooseGroup({ once: true, members: ["a", "b"] }));
  await userEvent.click(await screen.findByRole("link", { name: "Watch 101 Seven on 2 devices" }));
  await waitFor(() => expect(attempts).toBe(1));
  if (late === "list")
    await waitFor(() =>
      expect(
        sent
          .slice(sent.findIndex((r) => r.route === sessionStart))
          .some((r) => r.route === "GET /api/v1/playback/synchronized-sessions"),
      ).toBe(true),
    );
  act(() => at.navigate("/live"));
  await userEvent.click(await screen.findByRole("link", { name: "Watch 102 Nine on 2 devices" }));
  await waitFor(() => expect(attempts).toBe(2));
  if (late === "plan") {
    act(() => socket.say({ type: "sync", plan: { ...livePlan, session: "late" } }));
    await first.answer(created);
  } else await first.answer({ status: 200, body: [] });
  await waitFor(() => expect(sent.find((r) => r.route === sessionStart + "/late")?.body).toEqual({ action: "stop" }));
  if (late === "plan")
    act(() =>
      socket.say({
        type: "sync",
        plan: { ...livePlan, session: "late", revision: 2, ticket: null, live: null, mode: "stop" },
      }),
    );
  await next.answer({ status: 409, body: { code: "no_connection_free", message: "No connection is free." } });
  await screen.findByText("No connection is free.");
  expect(at.current).toBe("/live/watch/ch102");
  expect(sent.some((r) => r.route.endsWith("/watch"))).toBe(false);
});
