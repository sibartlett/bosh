// What plays here moving to a device (specs/web.md#casting-and-remote-control):
// the films' player's cast button and its panel, the cast menu over the
// small player, what the device is sent, where the page goes after, and
// what happens where the device doesn't take it.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { held } from "../forms/testing";
import { chooseGroup, chooseTarget, currentRemote, notePlay, sendCommand, type Target } from "../remote/socket";
import { startGroup } from "../remote/startGroup";
import { STOPPED_EVENT } from "../shell/events";
import {
  at,
  DROPPED,
  me,
  playsStreams,
  remoteSockets,
  serve,
  start,
  twoTabs,
  type FakeSocket,
  type Route,
  noFacts,
} from "../testing";
import { closePlayer, forgetSession } from "./store";
import { noteListening, streaming, video } from "./testing";

// jsdom has no Media Source Extensions: hls.js's errors are raised by hand.
// Let go, it puts the element back at 0, as hls.js does.
const hlsErrors: ((event: string, data: unknown) => void)[] = [];
vi.mock("hls.js", () => ({
  default: class {
    static Events = { ERROR: "hlsError" };
    media: HTMLVideoElement | null = null;
    on(event: string, handler: (event: string, data: unknown) => void) {
      if (event === "hlsError") hlsErrors.push(handler);
    }
    loadSource() {}
    attachMedia(media: HTMLVideoElement) {
      this.media = media;
      media.src = "blob:stream";
    }
    destroy() {
      if (this.media) this.media.currentTime = 0;
    }
  },
}));

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

const track = { codec: "aac", channels: 2, default: false, label_marks: [] };
const film = {
  id: "w1",
  kind: "movie",
  title: "Heat",
  origin: "provider",
  available: true,
  watched: false,
  duration_ms: 6_000_000,
  library: { id: "l1", name: "Movies", kind: "movies" },
  ids: [],
  genres: [],
  credits: [],
  resume: { position_ms: 60_000, duration_ms: 6_000_000 },
  copies: [
    {
      id: "c1",
      available: true,
      width: 1920,
      height: 1080,
      dynamic_range: "sdr",
      audio: 1,
      audio_tracks: [
        { ...track, id: 1, language: "eng" },
        { ...track, id: 2, language: "fre" },
      ],
      subtitle_tracks: [],
      subtitles: null,
    },
  ],
  ...noFacts,
};
const decision = {
  session: "s1",
  copy: "c1",
  method: "direct",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 60_000,
  duration_ms: 6_000_000,
  audio: 2,
  quality: { chosen: "auto", playing: "original", offered: [], server_choice: "original" },
  adaptive: false,
  original_only: false,
  reasons: [],
  subtitles: null,
  subtitle_tracks: [],
  parts: [],
};
const queue = { session: "s1", version: 1, kind: "video", now: null, next: [], held_by: "server", autoplay: true };

const kitchen = {
  id: "t-kitchen",
  name: "Kitchen TV",
  kind: "google_cast",
  can: ["play", "pause", "seek", "stop", "volume"],
  reachable: true,
  state: { playing: "idle" },
};
const den = { ...kitchen, id: "t-den", name: "Den Apple TV", kind: "airplay" };
const laptop = {
  ...kitchen,
  id: "t-laptop",
  name: "Laptop",
  kind: "player",
  device: "d-laptop",
  used_at: new Date().toISOString(),
};
const self = { ...laptop, id: "t-self", name: "This one", device: "d-self" };
const started = { session: "c1", device: "cast:kitchen", method: "direct", subtitles_left_out: false };
const CAST = "POST /api/v1/cast";
const GIVE_UP = "DELETE /api/v1/cast/*";

function signedIn(more: Record<string, Route> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: film }),
    "GET /api/v1/cast/devices": () => ({ status: 200, body: { devices: [], status: {} } }),
    "POST /api/v1/play": () => ({ status: 200, body: decision }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "GET /api/v1/playback/s1/queue": () => ({ status: 200, body: queue }),
    [CAST]: () => ({ status: 200, body: started }),
    [GIVE_UP]: () => ({ status: 204 }),
    ...more,
  });
}

let paused = true;
beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  vi.stubGlobal("scrollTo", vi.fn());
  playsStreams();
  noteListening();
  paused = true;
  vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockImplementation(() => paused);
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(function (this: HTMLMediaElement) {
    paused = true;
    this.dispatchEvent(new Event("pause"));
  });
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(function (this: HTMLMediaElement) {
    paused = false;
    this.dispatchEvent(new Event("play"));
    return Promise.resolve();
  });
});

afterEach(() => {
  act(() => {
    closePlayer();
    chooseTarget(null);
  });
  cleanup();
  // A Stop to the laptop said again goes no further than its test: to the next one's, it's one asked for since.
  notePlay("t-laptop");
  forgetSession("s1");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

async function connected(sockets: FakeSocket[], targets: unknown[]) {
  await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  const socket = sockets.at(-1)!;
  socket.accept();
  socket.say({ type: "targets", targets: [...targets, self] });
  socket.say({ type: "announced", id: "t-self" });
  return socket;
}

/** Heat plays over the window, opened from its page, at a minute in. */
async function playing(targets: unknown[] = [kitchen, den, laptop], more: Record<string, Route> = {}) {
  const sockets = remoteSockets();
  const sent = signedIn(more);
  const { client } = start("/works/w1");
  const socket = await connected(sockets, targets);
  await screen.findByRole("heading", { name: "Heat", level: 1 });
  act(() => at.navigate("/play/w1", { state: { title: "Heat", resume: true } }));
  await streaming();
  await waitFor(() => expect(paused).toBe(false));
  act(() => {
    video().dispatchEvent(new Event("loadedmetadata"));
    video().dispatchEvent(new Event("playing"));
  });
  const cast = () => sent.filter((s) => s.route === CAST).map((s) => s.body as { id: string });
  /** Which casts were given up, counted from 0 in the order they were asked for. */
  const givenUp = () => {
    const ids = sent.filter((s) => s.route.startsWith("DELETE /api/v1/cast/")).map((s) => s.route.split("/").at(-1));
    return ids.map((id) => cast().findIndex((c) => c.id === id));
  };
  const commands = () => socket.sent.filter((m) => m.type === "command") as { id: number; command: { type: string } }[];
  const plays = () => sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body);
  const stops = () =>
    sent
      .filter((s) => s.route === "POST /api/v1/playback/s1/report")
      .map((s) => s.body as { state: string })
      .filter((report) => report.state === "stopped");
  return { sent, socket, client, cast, givenUp, commands, plays, stops };
}

const button = () => screen.queryByRole("button", { name: "Watch on another device" });
const card = () => screen.queryByRole("heading", { name: /^Starting Heat on/ });

/** Chooses `name` in the player's panel. */
async function choose(name: RegExp) {
  await userEvent.click(button()!);
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Watch Heat on" })).getByRole("button", { name }),
  );
}

test("the cast button lists the devices, and Escape gives the focus back to it", async () => {
  const { sent } = await playing();
  await userEvent.click(button()!);
  const panel = await screen.findByRole("dialog", { name: "Watch Heat on" });
  expect(
    within(panel)
      .getAllByRole("button")
      .slice(1)
      .map((b) => b.textContent),
  ).toEqual([
    "This browserPlaying here",
    expect.stringMatching(/^Laptop/),
    "Den Apple TVAirPlay",
    "Kitchen TVGoogle Cast",
  ]);
  expect(document.activeElement?.textContent).toContain("This browser");
  // The server forgets a device it hasn't looked for in a while.
  expect(sent.some((s) => s.route === "GET /api/v1/cast/devices")).toBe(true);
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Watch Heat on" })).toBeNull();
  expect(document.activeElement).toBe(button());
  // Another panel takes its place.
  await userEvent.click(button()!);
  await userEvent.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  expect(screen.queryByRole("dialog", { name: "Watch Heat on" })).toBeNull();
});

test("with nothing to play it on, there's no cast button", async () => {
  await playing([
    { ...laptop, reachable: false },
    { ...den, can: ["pause"] },
  ]);
  expect(button()).toBeNull();
});

test("a device chosen takes what plays from where it is, and the page it was opened from says so", async () => {
  const answer = held();
  const { cast, socket } = await playing(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await vi.waitFor(() =>
    expect(cast()).toEqual([
      {
        id: expect.any(String),
        device: "t-kitchen",
        work: "w1",
        start_ms: 60_000,
        copy: "c1",
        audio: 2,
        subtitles: null,
        queue_from: "s1",
      },
    ]),
  );
  expect(card()?.textContent).toBe("Starting Heat on Kitchen TV");
  expect(paused).toBe(true);
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Keep watching here"));
  expect(button()).toBeNull();
  socket.say({
    type: "target",
    target: { ...kitchen, state: { playing: "playing", work: "w1", title: "Heat", position_ms: 60_000 } },
  });
  await answer.answer({ status: 200, body: started });
  await waitFor(() => expect(at.current).toBe("/works/w1"));
  expect(document.querySelector("section.player")).toBeNull();
  await waitFor(() => expect(document.getElementById("announce")!.textContent).toBe("Playing Heat on Kitchen TV."));
  expect(document.querySelector("main .cast-line")?.textContent).toBe("Playing on Kitchen TVStop");
  expect(currentRemote().chosen?.id).toBe("t-kitchen");
});

test("a device that doesn't play it leaves it playing here, says why, and can be chosen again", async () => {
  const why = "The device didn't answer.";
  const { cast } = await playing(undefined, {
    [CAST]: () => ({ status: 503, body: { code: "cast_failed", message: why } }),
  });
  await choose(/^Kitchen TV/);
  expect(await screen.findByText(`Can't play on Kitchen TV: ${why}`)).toBeTruthy();
  expect(card()).toBeNull();
  expect(paused).toBe(false);
  expect(at.current).toBe("/play/w1");
  expect(currentRemote().chosen).toBeNull();
  await waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe("Pause"));
  await choose(/^Kitchen TV/);
  await vi.waitFor(() => expect(cast()).toHaveLength(2));
});

test("one paused stays paused where the device doesn't play it, or its Stop is pressed", async () => {
  let reason: string | undefined;
  await playing(undefined, {
    [CAST]: () => ({ status: 503, body: { code: "cast_failed", message: "No.", details: { reason } } }),
  });
  act(() => video().pause());
  await choose(/^Kitchen TV/);
  await screen.findByText("Can't play on Kitchen TV: No.");
  expect(paused).toBe(true);
  // Stopped from another remote, it didn't fail.
  act(() => void video().play());
  reason = "stopped";
  await choose(/^Den Apple TV/);
  await waitFor(() => expect(card()).toBeNull());
  expect(paused).toBe(true);
  expect(screen.queryByText(/^Can't play on Den/)).toBeNull();
});

test("Keep watching here stops the device, and plays on", async () => {
  const answer = held();
  const { commands, givenUp } = await playing(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  // That cast alone: a Stop could get there first, and stop what plays there till then.
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  expect(commands()).toEqual([]);
  expect(card()).toBeNull();
  expect(paused).toBe(false);
  expect(currentRemote().chosen).toBeNull();
  // Its answer, late, moves nothing.
  await answer.answer({ status: 200, body: started });
  expect(at.current).toBe("/play/w1");
});

test("a session ended to make room plays again from its place where the device doesn't take it", async () => {
  const answer = held();
  let ended = false;
  const { sent } = await playing(undefined, {
    [CAST]: (body, url) => {
      ended = true;
      return answer.route(body, url);
    },
    "POST /api/v1/playback/s1/report": () =>
      ended ? { status: 410, body: { code: "gone", message: "The session ended." } } : { status: 200, body: {} },
  });
  await choose(/^Kitchen TV/);
  await answer.sent();
  // Told so as it reports being paused: said to nobody, while it starts there.
  await act(async () => void video().dispatchEvent(new Event("pause")));
  await screen.findByRole("heading", { name: "Starting Heat on Kitchen TV" });
  await answer.answer({ status: 503, body: { code: "cast_failed", message: "No." } });
  await vi.waitFor(() => expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(2));
  expect(sent.filter((s) => s.route === "POST /api/v1/play").at(-1)?.body).toMatchObject({
    start_ms: 60_000,
    replaces: "s1",
  });
  expect(screen.queryByRole("heading", { name: "Playback stopped" })).toBeNull();
});

test("a device that wants a PIN has it typed over the picture, then plays", async () => {
  let paired = false;
  const { cast } = await playing(undefined, {
    [CAST]: () =>
      paired
        ? { status: 200, body: started }
        : { status: 409, body: { code: "pairing_needed", message: "A PIN.", details: { device: { name: "Den" } } } },
    "POST /api/v1/cast/devices/t-den/pin": () => ({ status: 204 }),
    "POST /api/v1/cast/devices/t-den/pairing": () => {
      paired = true;
      return { status: 204 };
    },
  });
  await choose(/^Den Apple TV/);
  await userEvent.click(await screen.findByRole("button", { name: "Show a PIN on the TV" }));
  await userEvent.type(await screen.findByLabelText("PIN"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Pair and play" }));
  await waitFor(() => expect(at.current).toBe("/works/w1"));
  expect(cast()).toHaveLength(2);
});

test("Keep watching here leaves a device that wants a PIN as it was, before and while it's typed", async () => {
  const { commands } = await playing(undefined, {
    [CAST]: () => ({ status: 409, body: { code: "pairing_needed", message: "A PIN." } }),
    "POST /api/v1/cast/devices/t-den/pin": () => ({ status: 204 }),
  });
  await choose(/^Den Apple TV/);
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  expect(paused).toBe(false);
  await choose(/^Den Apple TV/);
  await userEvent.click(await screen.findByRole("button", { name: "Show a PIN on the TV" }));
  await screen.findByLabelText("PIN");
  await userEvent.click(screen.getByRole("button", { name: "Keep watching here" }));
  expect(commands()).toEqual([]);
  expect(screen.queryByLabelText("PIN")).toBeNull();
  expect(paused).toBe(false);
});

test("another browser is told to play it, and it closes here once it takes it", async () => {
  const { cast, socket, commands, stops } = await playing();
  await choose(/^Laptop/);
  await vi.waitFor(() => expect(commands()).toHaveLength(1));
  const [told] = commands();
  expect(told).toMatchObject({
    target: "t-laptop",
    command: { type: "play", work: "w1", title: "Heat", start_ms: 60_000, copy: "c1", audio: 2, queue_from: "s1" },
  });
  expect(cast()).toEqual([]);
  // It asks for a stream as it's told: this one's has ended by then, its place kept.
  expect(stops()).toEqual([{ position_ms: 60_000, state: "stopped" }]);
  expect(at.current).toBe("/play/w1");
  socket.say({ type: "done", id: told!.id });
  await waitFor(() => expect(at.current).toBe("/works/w1"));
});

test("chosen in the cast menu, it moves from the small player too, which says how it goes", async () => {
  const answer = held();
  const { cast } = await playing(undefined, { [CAST]: answer.route });
  await userEvent.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  await waitFor(() => expect(at.current).toBe("/works/w1"));
  act(() => chooseTarget(kitchen as unknown as Target));
  await vi.waitFor(() => expect(cast()).toHaveLength(1));
  const small = document.querySelector<HTMLElement>(".player.mini")!;
  expect(within(small).getByText("Starting on Kitchen TV", { selector: "small" })).toBeTruthy();
  await answer.answer({ status: 503, body: { code: "cast_failed", message: "No." } });
  expect(within(small).getByText("Can't play on Kitchen TV: No.", { selector: "small" })).toBeTruthy();
  expect(paused).toBe(false);
  // Play in the small player keeps it here while it starts.
  act(() => chooseTarget(den as unknown as Target));
  await vi.waitFor(() => expect(cast()).toHaveLength(2));
  await userEvent.click(within(small).getByRole("button", { name: "Play" }));
  expect(paused).toBe(false);
  expect(currentRemote().chosen).toBeNull();
  expect(at.current).toBe("/works/w1");
});

const GONE = { status: 410, body: { code: "gone", message: "The session ended." } };
const REFUSED = { status: 503, body: { code: "cast_failed", message: "No." } };
/** The page reports, as it does every few seconds: by a seek's end here. */
const reports = () => act(async () => void video().dispatchEvent(new Event("seeked")));

/** Plays, its session ending as `endsNow` is called. */
async function ending(targets?: unknown[], more: Record<string, Route> = {}) {
  let ended = false;
  const it = await playing(targets, {
    "POST /api/v1/playback/s1/report": () => (ended ? GONE : { status: 200, body: {} }),
    ...more,
  });
  return { ...it, endsNow: () => void (ended = true) };
}

test("another browser that refuses it leaves it playing here, asked for again", async () => {
  const { socket, commands, plays } = await playing();
  await choose(/^Laptop/);
  await vi.waitFor(() => expect(commands()).toHaveLength(1));
  act(() => socket.say({ type: "error", id: commands()[0]!.id, code: "not_playable", message: "It can't." }));
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
  expect(plays().at(-1)).toMatchObject({ start_ms: 60_000, replaces: "s1" });
  expect(screen.getByText("Can't play on Laptop: It can't.")).toBeTruthy();
});

test("Keep watching here waits for the cast given up to let go before it asks for a stream", async () => {
  const answer = held();
  const { endsNow, plays, givenUp } = await ending(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await answer.sent();
  endsNow();
  await reports();
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  await reports();
  expect(plays()).toHaveLength(1);
  await answer.answer({ status: 503, body: { ...REFUSED.body, details: { reason: "stopped" } } });
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
});

test("another device chosen while it starts on one is asked once that one let go", async () => {
  const answer = held();
  const { cast, givenUp } = await playing(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await answer.sent();
  act(() => chooseTarget(den as unknown as Target));
  expect(await screen.findByRole("heading", { name: "Starting Heat on Den Apple TV" })).toBeTruthy();
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  expect(cast()).toHaveLength(1);
  await answer.answer(REFUSED);
  await vi.waitFor(() => expect(cast()).toHaveLength(2));
  expect(cast().at(-1)).toMatchObject({ device: "t-den", start_ms: 60_000, queue_from: "s1" });
  expect(card()?.textContent).toBe("Starting Heat on Den Apple TV");
});

test("a cast is given up again where that didn't get through, and once is enough where it did", async () => {
  const answer = held();
  let through = false;
  const { givenUp } = await playing(undefined, {
    [CAST]: answer.route,
    [GIVE_UP]: () => (through ? { status: 204 } : { status: 504 }),
  });
  // The second before it's said again passes when it's told to.
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await choose(/^Kitchen TV/);
  await answer.sent();
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  through = true;
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  await vi.waitFor(() => expect(givenUp()).toEqual([0, 0]));
  await answer.answer(REFUSED);
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  expect(givenUp()).toEqual([0, 0]);
  expect(at.current).toBe("/play/w1");
});

test("a player told to play it, which heard Stop before it had opened, is stopped again as it plays", async () => {
  const { socket, commands } = await playing();
  const nothing = () =>
    act(async () =>
      socket.say({ type: "error", id: commands().at(-1)!.id, code: "conflict", message: "Nothing plays." }),
    );
  // The second before it's said again passes when it's told to.
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await choose(/^Laptop/);
  await vi.waitFor(() => expect(commands()).toHaveLength(1));
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  await vi.waitFor(() => expect(commands()).toHaveLength(2));
  await nothing();
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  await vi.waitFor(() => expect(commands()).toHaveLength(3));
  act(() => socket.say({ type: "done", id: commands()[0]!.id }));
  await vi.waitFor(() => expect(commands()).toHaveLength(4));
  expect(commands().at(-1)).toMatchObject({ target: "t-laptop", command: { type: "stop" } });
  await nothing();
  expect(screen.queryByText(/Nothing plays/)).toBeNull();
  expect(at.current).toBe("/play/w1");
});

test("the stream failing while a device starts isn't asked for again until it's to play here", async () => {
  const answer = held();
  const { plays } = await playing(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await answer.sent();
  await act(async () => void video().dispatchEvent(new Event("error")));
  await screen.findByRole("heading", { name: "Starting Heat on Kitchen TV" });
  expect(plays()).toHaveLength(1);
  await answer.answer(REFUSED);
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
  expect(plays().at(-1)).toMatchObject({ start_ms: 60_000, replaces: "s1" });
});

test("one paused whose stream failed for the move plays again from its place", async () => {
  const { plays } = await playing(undefined, {
    [CAST]: async () => {
      // hls.js lets the element go, which puts it back at 0.
      await act(async () => void video().dispatchEvent(new Event("error")));
      video().currentTime = 0;
      return REFUSED;
    },
  });
  act(() => video().pause());
  await choose(/^Kitchen TV/);
  await screen.findByText("Can't play on Kitchen TV: No.");
  await userEvent.click(screen.getAllByRole("button", { name: "Play" }).at(-1)!);
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
  expect(plays().at(-1)).toMatchObject({ start_ms: 60_000 });
});

test("one whose stream fails under hls.js as it moves, or later, is asked for from where it got to", async () => {
  const answer = held();
  hlsErrors.length = 0;
  const stream = { ...decision, method: "transcode", url: "/api/v1/streams/k3y/main.m3u8", seekable: true };
  const { plays, cast } = await playing(undefined, {
    [CAST]: answer.route,
    "POST /api/v1/play": () => ({ status: 200, body: stream }),
  });
  await vi.waitFor(() => expect(hlsErrors).toHaveLength(1));
  const fails = () => act(async () => hlsErrors.at(-1)!("hlsError", { fatal: true, details: "fragLoadError" }));
  video().currentTime = 2_700;
  await choose(/^Kitchen TV/);
  await answer.sent();
  expect(cast()).toMatchObject([{ start_ms: 2_700_000 }]);
  await fails();
  await answer.answer(REFUSED);
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
  expect(plays().at(-1)).toMatchObject({ start_ms: 2_700_000 });
  // The same with nothing moving.
  await vi.waitFor(() => expect(hlsErrors).toHaveLength(2));
  act(() => void video().dispatchEvent(new Event("playing")));
  video().currentTime = 3_000;
  await fails();
  await vi.waitFor(() => expect(plays()).toHaveLength(3));
  expect(plays().at(-1)).toMatchObject({ start_ms: 3_000_000 });
});

test("something else played on the device from here as it starts leaves the title paused, and Play going there", async () => {
  const answer = held();
  const { cast } = await playing(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await answer.sent();
  act(() => void sendCommand("t-kitchen", { type: "play", work: "w2" }).catch(() => undefined));
  await answer.answer(REFUSED);
  expect(card()).toBeNull();
  expect(paused).toBe(true);
  expect(screen.queryByText(/^Can't play on/)).toBeNull();
  expect(currentRemote().chosen?.id).toBe("t-kitchen");
  expect(cast()).toHaveLength(1);
});

test("a pause from a remote while it waits to play here again leaves it paused", async () => {
  const answer = held();
  const { endsNow, plays, socket, givenUp } = await ending(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await answer.sent();
  endsNow();
  await reports();
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  act(() => socket.say({ type: "command", id: 90, from: "t-laptop", command: { type: "pause" } }));
  await answer.answer(REFUSED);
  await act(async () => {});
  expect(plays()).toHaveLength(1);
});

test("a move to another browser given up before it's told never starts there", async () => {
  const stop = held();
  const { commands, plays } = await playing(undefined, {
    "POST /api/v1/playback/s1/report": async (body, url) =>
      (body as { state: string }).state === "stopped" ? await stop.route(body, url) : { status: 200, body: {} },
  });
  await choose(/^Laptop/);
  await stop.sent();
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  await stop.answer({ status: 200, body: {} });
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
  expect(commands()).toEqual([]);
});

test("a Stop said again to a player stops nothing it was asked for since", async () => {
  const { socket, commands } = await playing();
  // The second before it's said again passes when it's told to.
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await choose(/^Laptop/);
  await vi.waitFor(() => expect(commands()).toHaveLength(1));
  await userEvent.click(screen.getByRole("button", { name: "Stop and close the player" }));
  const stops = () => commands().filter((c) => c.command.type === "stop");
  await vi.waitFor(() => expect(stops()).toHaveLength(1));
  act(() => void sendCommand("t-laptop", { type: "play", work: "w2" }).catch(() => undefined));
  await act(async () => socket.say({ type: "error", id: stops()[0]!.id, code: "conflict", message: "Nothing plays." }));
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  expect(stops()).toHaveLength(1);
});

test("a PIN taken after it's kept here starts nothing", async () => {
  const pairing = held();
  const { cast } = await playing(undefined, {
    [CAST]: () => ({ status: 409, body: { code: "pairing_needed", message: "A PIN." } }),
    "POST /api/v1/cast/devices/t-den/pin": () => ({ status: 204 }),
    "POST /api/v1/cast/devices/t-den/pairing": pairing.route,
  });
  await choose(/^Den Apple TV/);
  await userEvent.click(await screen.findByRole("button", { name: "Show a PIN on the TV" }));
  await userEvent.type(await screen.findByLabelText("PIN"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Pair and play" }));
  await userEvent.click(screen.getByRole("button", { name: "Keep watching here" }));
  await pairing.answer({ status: 204 });
  expect(cast()).toHaveLength(1);
  expect(paused).toBe(false);
});

test("one paused whose session ended for the move waits for Play", async () => {
  const { endsNow, plays } = await ending(undefined, {
    [CAST]: () => {
      endsNow();
      return REFUSED;
    },
  });
  act(() => video().pause());
  await choose(/^Kitchen TV/);
  await screen.findByText("Can't play on Kitchen TV: No.");
  await reports();
  expect(plays()).toHaveLength(1);
  expect(screen.queryByRole("heading", { name: "Playback stopped" })).toBeNull();
  await userEvent.click(screen.getAllByRole("button", { name: "Play" }).at(-1)!);
  await vi.waitFor(() => expect(plays()).toHaveLength(2));
});

test("a session that outlived a move ends later as any does", async () => {
  const { endsNow, plays } = await ending(undefined, { [CAST]: () => REFUSED });
  await choose(/^Kitchen TV/);
  await screen.findByText("Can't play on Kitchen TV: No.");
  await reports();
  endsNow();
  await reports();
  expect(await screen.findByRole("heading", { name: "Playback stopped" })).toBeTruthy();
  expect(plays()).toHaveLength(1);
});

test("someone else stopping it while a device starts stops it there too, and says so", async () => {
  const { givenUp, plays } = await playing(undefined, { [CAST]: held().route });
  await choose(/^Kitchen TV/);
  act(
    () =>
      void globalThis.dispatchEvent(
        new CustomEvent(STOPPED_EVENT, { detail: { session: "s1", by: "Alex", message: null } }),
      ),
  );
  expect(await screen.findByRole("heading", { name: "Alex stopped this" })).toBeTruthy();
  expect(card()).toBeNull();
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  expect(currentRemote().chosen).toBeNull();
  expect(plays()).toHaveLength(1);
});

test("a cast whose answer is lost is stopped there, as it may play yet, and it plays on here", async () => {
  const { givenUp } = await playing(undefined, { [CAST]: () => ({ status: 504, body: undefined }) });
  await choose(/^Kitchen TV/);
  expect(await screen.findByText(/^Can't play on Kitchen TV: /)).toBeTruthy();
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  expect(paused).toBe(false);
});

test("a device gone from the list as it fails is no longer where Play goes", async () => {
  const answer = held();
  const { socket } = await playing(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await answer.sent();
  act(() => socket.say({ type: "target_gone", id: "t-kitchen" }));
  await answer.answer(REFUSED);
  expect(currentRemote().chosen).toBeNull();
});

test("a Stop that fails is said in the small player's line", async () => {
  await playing(undefined, {
    [CAST]: held().route,
    [GIVE_UP]: () => ({ status: 503, body: { code: "unavailable", message: "It may play on." } }),
  });
  await userEvent.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  await waitFor(() => expect(at.current).toBe("/works/w1"));
  act(() => chooseTarget(kitchen as unknown as Target));
  const small = document.querySelector<HTMLElement>(".player.mini")!;
  await userEvent.click(await within(small).findByRole("button", { name: "Play" }));
  expect(await within(small).findByText("It may play on.", { selector: "small" })).toBeTruthy();
});

test("a device chosen as a channel moves there leaves the film here", async () => {
  const { cast } = await playing();
  act(() => chooseTarget(kitchen as unknown as Target, true));
  await act(async () => {});
  expect(cast()).toEqual([]);
  expect(paused).toBe(false);
  // The player's own choice of it still moves the film.
  await choose(/^Kitchen TV/);
  await vi.waitFor(() => expect(cast()).toHaveLength(1));
});

test("closing the player while a device starts stops it there", async () => {
  const { givenUp } = await playing(undefined, { [CAST]: held().route });
  await choose(/^Kitchen TV/);
  await userEvent.click(screen.getByRole("button", { name: "Stop and close the player" }));
  await vi.waitFor(() => expect(givenUp()).toEqual([0]));
  await waitFor(() => expect(at.current).toBe("/works/w1"));
});

test("a switch of profile in another tab as a device is chosen casts nothing, and leaves the player", async () => {
  await playing();
  const tabs = twoTabs();
  await userEvent.click(button()!);
  const panel = await screen.findByRole("dialog", { name: "Watch Heat on" });
  tabs.switchBefore(CAST);
  await userEvent.click(within(panel).getByRole("button", { name: /^Kitchen TV/ }));
  await vi.waitFor(() => expect(tabs.refused).toContain(CAST));
  await waitFor(() => expect(document.querySelector("section.player")).toBeNull());
  expect(tabs.done.some((d) => d.endsWith(CAST))).toBe(false);
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(screen.queryByText(/(Playing Heat|Can't play) on Kitchen TV/)).toBeNull();
});

test("a switch of profile in another tab with the menu open closes it with the player", async () => {
  const { client } = await playing();
  const tabs = twoTabs();
  await userEvent.click(button()!);
  await screen.findByRole("dialog", { name: "Watch Heat on" });
  tabs.session.who = { ...me, profile: { ...me.profile, id: "kid", name: "Kid" } };
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  await waitFor(() => expect(document.querySelector("section.player")).toBeNull());
  expect(screen.queryByRole("dialog", { name: "Watch Heat on" })).toBeNull();
});

const sessions = "/api/v1/playback/synchronized-sessions";
const groupList = "GET /api/v1/playback/groups";
const devices = [self, laptop, den].map(({ id, name }) => ({
  id,
  name,
  available: true,
  synchronized: true,
  apple_tv: id === den.id,
}));
const groupListing = { devices, groups: [], can_edit: true };
const groupSession = {
  id: "together",
  work: "w1",
  mode: "play",
  position_ms: 60000,
  at_ms: 10,
  members: [
    { target: laptop.id, status: "in_sync" },
    { target: den.id, status: "in_sync" },
  ],
};

test("an open player with no individual destinations still discovers an account session to join", async () => {
  const { sent } = await playing([], {
    [groupList]: () => ({ status: 200, body: { ...groupListing, devices: devices.slice(0, 1) } }),
    ["GET " + sessions]: () => ({ status: 200, body: [groupSession] }),
    ["POST " + sessions + "/together"]: () => ({ status: 204 }),
  });
  await screen.findByRole("button", { name: "Watch on another device" });
  await choose(/^Join 2 devices/);
  await vi.waitFor(() =>
    expect(sent.find((r) => r.route.endsWith("/together"))?.body).toEqual({ action: "join", target: self.id }),
  );
});

test("closing the player before confirmation cancels a start that includes this browser", async () => {
  const preflight = held();
  let moving = false;
  const { sent } = await playing(undefined, {
    [groupList]: async (body, url) => (moving ? preflight.route(body, url) : { status: 200, body: groupListing }),
  });
  moving = true;
  act(() => chooseGroup({ once: true, members: [self.id, laptop.id] }));
  await preflight.sent();
  await userEvent.click(screen.getByRole("button", { name: "Stop and close the player" }));
  await preflight.answer({ status: 200, body: groupListing });
  expect(sent.some((r) => r.route === "POST " + sessions)).toBe(false);
});

test("a group move frees the local stream before starting, and a lost status reply never resumes it independently", async () => {
  let started = false;
  const { plays, stops, sent } = await playing(undefined, {
    [groupList]: () => ({ status: 200, body: groupListing }),
    ["POST " + sessions]: () => {
      started = true;
      return { status: 201, body: groupSession };
    },
    ["GET " + sessions]: () =>
      started
        ? { status: 403, body: { code: "forbidden", message: "Could not check the players." } }
        : { status: 200, body: [] },
  });
  act(() => chooseGroup({ once: true, members: [den.id, laptop.id] }));
  await screen.findByText(/Could not check the players/);
  expect(stops()).toHaveLength(1);
  expect(
    sent.findIndex((r) => r.route.endsWith("/report") && (r.body as { state: string }).state === "stopped"),
  ).toBeLessThan(sent.findIndex((r) => r.route === "POST " + sessions));
  expect(plays()).toHaveLength(1);
  expect(paused).toBe(true);
});

test("Keep watching here cancels the prepared session and clears its bound destination", async () => {
  let started = false;
  const { sent } = await playing(undefined, {
    [groupList]: () => ({ status: 200, body: groupListing }),
    ["POST " + sessions]: () => {
      started = true;
      return { status: 201, body: groupSession };
    },
    ["GET " + sessions]: () => ({
      status: 200,
      body: started ? [{ ...groupSession, members: [groupSession.members[0]] }] : [],
    }),
    ["POST " + sessions + "/together"]: () => ({ status: 204 }),
  });
  act(() => chooseGroup({ once: true, members: [den.id, laptop.id] }));
  await vi.waitFor(() => expect(currentRemote().group?.session).toBe("together"));
  await userEvent.click(screen.getByRole("button", { name: "Keep watching here" }));
  await vi.waitFor(() => expect(sent.find((r) => r.route.endsWith("/together"))?.body).toEqual({ action: "stop" }));
  expect(currentRemote().group).toBeUndefined();
});

test("an administrator stop cancels an accepted group start that has not handed off", async () => {
  const answer = held();
  const { sent } = await playing(undefined, {
    [groupList]: () => ({ status: 200, body: groupListing }),
    ["POST " + sessions]: answer.route,
    ["POST " + sessions + "/together"]: () => ({ status: 204 }),
  });
  act(() => chooseGroup({ once: true, members: [self.id, laptop.id] }));
  await answer.sent();
  act(
    () =>
      void globalThis.dispatchEvent(
        new CustomEvent(STOPPED_EVENT, { detail: { session: "s1", by: "Alex", message: null } }),
      ),
  );
  await screen.findByRole("heading", { name: "Alex stopped this" });
  await answer.answer({ status: 201, body: groupSession });
  await vi.waitFor(() => expect(sent.find((r) => r.route.endsWith("/together"))?.body).toEqual({ action: "stop" }));
  expect(currentRemote().group).toBeUndefined();
});

test("a refused individual move after a group request resumes the originally playing film", async () => {
  const answer = held();
  const { cast } = await playing(undefined, {
    [groupList]: () => ({ status: 200, body: groupListing }),
    ["POST " + sessions]: answer.route,
    ["POST " + sessions + "/together"]: () => ({ status: 204 }),
    [CAST]: () => ({ status: 503, body: { message: "Unavailable", code: "cast_failed" } }),
  });
  act(() => chooseGroup({ once: true, members: [self.id, laptop.id] }));
  await answer.sent();
  act(() => chooseTarget(kitchen as unknown as Target));
  await answer.answer({ status: 201, body: groupSession });
  await vi.waitFor(() => expect(cast()).toHaveLength(1));
  await vi.waitFor(() => expect(paused).toBe(false));
});

test("replacing a pending group drains only earlier requests and starts without a timeout", async () => {
  const answer = held();
  let starts = 0;
  const { sent } = await playing(undefined, {
    [groupList]: () => ({ status: 200, body: groupListing }),
    ["POST " + sessions]: async (body, url) =>
      ++starts === 1 ? answer.route(body, url) : { status: 201, body: groupSession },
    ["POST " + sessions + "/first"]: () => ({ status: 204 }),
    ["GET " + sessions]: () => ({ status: 200, body: [groupSession] }),
  });
  act(() => chooseGroup({ once: true, members: [self.id, laptop.id] }));
  await answer.sent();
  act(() => chooseGroup({ once: true, members: [den.id, laptop.id] }));
  await answer.answer({ status: 201, body: { ...groupSession, id: "first" } });
  await vi.waitFor(() => expect(starts).toBe(2));
  expect(sent.find((r) => r.route.endsWith("/first"))?.body).toEqual({ action: "stop" });
});

test.each([
  [true, true],
  [true, false],
  [false, true],
  [false, false],
])(
  "only the newest start owns a group move (older resolves first %s, newer succeeds %s)",
  async (olderFirst, success) => {
    const old = held(),
      next = held();
    let preflight = 0;
    let starting = false;
    const { sent, client, plays } = await playing(undefined, {
      [groupList]: async (body, url) =>
        !starting ? { status: 200, body: groupListing } : (++preflight === 1 ? old : next).route(body, url),
      ["POST " + sessions]: () =>
        success
          ? { status: 201, body: groupSession }
          : { status: 403, body: { message: "Refused", code: "forbidden" } },
      ["GET " + sessions]: () => ({ status: 200, body: [groupSession] }),
    });
    starting = true;
    act(() => chooseGroup({ once: true, members: [den.id, laptop.id] }));
    await old.sent();
    const newer = startGroup(client, currentRemote().group!, { work: "newer" }).catch((err: Error) => err);
    await next.sent();
    if (olderFirst) await old.answer({ status: 200, body: groupListing });
    await next.answer({ status: 200, body: groupListing });
    const result = await newer;
    expect(result instanceof Error).toBe(!success);
    if (!olderFirst) await old.answer({ status: 200, body: groupListing });
    await vi.waitFor(() => expect(card()).toBeNull());
    expect(currentRemote().group).toBeTruthy();
    expect(currentRemote().group?.session).toBe(success ? "together" : undefined);
    expect(sent.filter((r) => r.route === "POST " + sessions)).toHaveLength(1);
    expect(sent.some((r) => r.route.endsWith("/together"))).toBe(false);
    expect(plays()).toHaveLength(1);
    expect(paused).toBe(true);
  },
);

test("a failed group preflight without a newer start restores local playback", async () => {
  const { plays } = await playing(undefined, {
    [groupList]: () => ({ status: 200, body: { ...groupListing, devices: [] } }),
  });
  act(() => chooseGroup({ once: true, members: [den.id, laptop.id] }));
  await screen.findByText(/Check the selection/);
  expect(currentRemote().group).toBeUndefined();
  expect(plays()).toHaveLength(1);
  expect(paused).toBe(false);
});
