// The cards over the picture (cards.tsx) and How it plays' words, as the
// player shows them: Pause on the card that covers its controls, and why a
// browser plays none of Bosh's streams.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { me, serve, start, type Route } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

const converted = {
  session: "s1",
  copy: "c1",
  method: "transcode",
  url: "/api/v1/streams/k3y/master.m3u8",
  seekable: true,
  start_ms: 0,
  duration_ms: 6_000_000,
  audio: 1,
  quality: {
    chosen: "4m",
    playing: "4m",
    offered: [{ id: "4m", kbps: 4_000, lines: 720 }],
    server_choice: "original",
  },
  adaptive: false,
  original_only: false,
  reasons: ["quality"],
  output: {
    segments: "ts",
    video: { codec: "h264", copied: false, width: 1280, height: 720, kbps: 3_808, tone_mapped: false },
    audio: { codec: "aac", copied: false, channels: 2 },
  },
  subtitles: null,
  subtitle_tracks: [],
  parts: [],
};

function signedIn(play: Route) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/play": play,
  });
}

// A video that's played and paused by what's asked of it, its first picture not come.
let paused: boolean;
let readyState: number;
beforeEach(() => {
  localStorage.clear();
  paused = false;
  readyState = 0;
  const media = HTMLMediaElement.prototype;
  vi.spyOn(media, "paused", "get").mockImplementation(() => paused);
  vi.spyOn(media, "readyState", "get").mockImplementation(() => readyState);
  vi.spyOn(media, "play").mockImplementation(function (this: HTMLMediaElement) {
    paused = false;
    this.dispatchEvent(new Event("play"));
    return Promise.resolve();
  });
  vi.spyOn(media, "pause").mockImplementation(function (this: HTMLMediaElement) {
    paused = true;
    this.dispatchEvent(new Event("pause"));
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** A browser that plays HLS itself. */
const playsHls = () =>
  vi
    .spyOn(HTMLMediaElement.prototype, "canPlayType")
    .mockImplementation((type) => (/mpegurl|mp4/.test(type) ? "maybe" : ""));

const card = () => screen.findByRole("group", { name: "Starting Heat" });
const CONVERTING = "Converting the video for this browser. This takes a few seconds.";

test("the converting card pauses, by mouse, touch or key, and the player's own Play has it on again", async () => {
  playsHls();
  signedIn(() => ({ status: 200, body: converted }));
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await screen.findByText(CONVERTING);
  await user.click(within(await card()).getByRole("button", { name: "Pause" }));
  expect(paused).toBe(true);
  // The card goes, so the controls it covered are there, Play focused.
  expect(screen.queryByText(CONVERTING)).toBeNull();
  const play = document.activeElement as HTMLElement;
  expect(play.getAttribute("aria-label")).toBe("Play");

  // Played on, still nothing to show: the card again, and OK or Space on it pauses, never goes back.
  await user.keyboard("{Enter}");
  expect(paused).toBe(false);
  await screen.findByText(CONVERTING);
  expect(document.activeElement).toBe(within(await card()).getByRole("button", { name: "Pause" }));
  await user.keyboard(" ");
  expect(paused).toBe(true);
  expect(screen.queryByText(CONVERTING)).toBeNull();
});

test("Pause is on the card only once there's something to pause, and takes the focus Cancel had", async () => {
  playsHls();
  let answer = () => {};
  const held = new Promise<void>((done) => (answer = done));
  signedIn((async () => {
    await held;
    return { status: 200, body: converted };
  }) as never);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await screen.findByText("Asking the server how this plays here…");
  const asking = await card();
  expect(within(asking).queryByRole("button", { name: "Pause" })).toBeNull();
  expect(document.activeElement).toBe(within(asking).getByRole("button", { name: /^Cancel/ }));
  answer();
  await screen.findByText(CONVERTING);
  // The focus follows a moment after the words are drawn.
  const pause = within(await card()).getByRole("button", { name: "Pause" });
  await waitFor(() => expect(document.activeElement).toBe(pause));
});

test("the card's Pause leaves the focus with what's in use", async () => {
  playsHls();
  signedIn(() => ({ status: 200, body: converted }));
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await screen.findByText(CONVERTING);
  // The keys' help, opened over it.
  await user.keyboard("?");
  const help = await screen.findByRole("dialog");
  await waitFor(() => expect(help.contains(document.activeElement)).toBe(true));
  act(() => void screen.getByLabelText("Video").dispatchEvent(new Event("waiting")));
  expect(help.contains(document.activeElement)).toBe(true);
});

const refused = () => ({
  status: 422,
  body: { code: "not_playable", message: "It can't play.", details: { reasons: ["audio_channels", "no_streams"] } },
});
const card422 = async () =>
  (await screen.findByRole("heading", { name: "This can't play in this browser" })).closest(".p-card") as HTMLElement;

test("a browser with no Media Source Extensions says that's why nothing plays", async () => {
  signedIn(refused);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const said = await card422();
  expect(
    within(said).getByText(
      "This browser's Media Source Extensions, which play Bosh's streams, are turned off or missing. Turn them on in its settings, or use another browser.",
    ),
  ).toBeTruthy();
  // Why it needs a stream, without the browser's part said twice.
  expect(
    within(said)
      .getAllByRole("listitem")
      .map((li) => li.textContent),
  ).toEqual(["The audio has more channels than this browser plays."]);
});

test("a browser that takes none of the formats streamed says so instead", async () => {
  vi.stubGlobal("MediaSource", { isTypeSupported: () => false });
  signedIn(refused);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(
    within(await card422()).getByText(
      "This browser takes none of the formats Bosh streams in. Update it, or use another browser.",
    ),
  ).toBeTruthy();
});

test("a browser that plays streams hears what the server said", async () => {
  playsHls();
  signedIn(refused);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const said = await card422();
  expect(within(said).getByText(/^No copy of/)).toBeTruthy();
  expect(within(said).getAllByRole("listitem")).toHaveLength(2);
});

test("How it plays says a step counts the sound, beside the video's own bitrate", async () => {
  playsHls();
  readyState = 4;
  signedIn(() => ({ status: 200, body: converted }));
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await user.click(await screen.findByRole("button", { name: /^How it plays/ }));
  const details = screen.getByRole("complementary", { name: "How it plays" });
  expect(within(details).getByText("H.264 · 720p · 3.8 Mbps")).toBeTruthy();
  const quality = within(details).getByText("Playing").closest("div")!;
  expect(quality.textContent).toBe("Playing4 Mbps 720p, sound included");
});
