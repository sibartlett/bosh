// What plays here moving to a device (specs/web.md#casting-and-remote-control):
// the films' player's cast button and its panel, the cast menu over the
// small player, what the device is sent, where the page goes after, and
// what happens where the device doesn't take it.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { held } from "../forms/testing";
import { chooseTarget, currentRemote, type Target } from "../remote/socket";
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
} from "../testing";
import { closePlayer, forgetSession } from "./store";
import { noteListening, streaming, video } from "./testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

const track = { codec: "aac", channels: 2, default: false };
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
  forgetSession("s1");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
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
  const cast = () => sent.filter((s) => s.route === CAST).map((s) => s.body);
  const commands = () => socket.sent.filter((m) => m.type === "command") as { id: number; command: { type: string } }[];
  return { sent, socket, client, cast, commands };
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
  expect(within(document.querySelector("main")!).getByText("Playing Heat on Kitchen TV.")).toBeTruthy();
  expect(currentRemote().chosen?.id).toBe("t-kitchen");
});

test("a device that doesn't play it leaves it playing here, says why, and can be chosen again", async () => {
  const why = "It didn't play: it didn't answer.";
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
  const { commands } = await playing(undefined, { [CAST]: answer.route });
  await choose(/^Kitchen TV/);
  await userEvent.click(await screen.findByRole("button", { name: "Keep watching here" }));
  expect(commands().at(-1)).toMatchObject({ target: "t-kitchen", command: { type: "stop" } });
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

test("Not now leaves a device that wants a PIN as it was, and plays on here", async () => {
  const { commands } = await playing(undefined, {
    [CAST]: () => ({ status: 409, body: { code: "pairing_needed", message: "A PIN." } }),
  });
  await choose(/^Den Apple TV/);
  await userEvent.click(await screen.findByRole("button", { name: "Not now" }));
  expect(commands()).toEqual([]);
  expect(paused).toBe(false);
});

test("another browser is told to play it, and it closes here once it takes it", async () => {
  const { cast, socket, commands } = await playing();
  await choose(/^Laptop/);
  await vi.waitFor(() => expect(commands()).toHaveLength(1));
  const [told] = commands();
  expect(told).toMatchObject({
    target: "t-laptop",
    command: { type: "play", work: "w1", title: "Heat", start_ms: 60_000, copy: "c1", audio: 2, queue_from: "s1" },
  });
  expect(cast()).toEqual([]);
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

test("closing the player while a device starts stops it there", async () => {
  const { commands } = await playing(undefined, { [CAST]: held().route });
  await choose(/^Kitchen TV/);
  await userEvent.click(screen.getByRole("button", { name: "Stop and close the player" }));
  expect(commands().at(-1)).toMatchObject({ target: "t-kitchen", command: { type: "stop" } });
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
