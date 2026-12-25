// The player (specs/web.md#the-player): what it asks the server, what it
// reports, and its controls, panels, keys, cards and the small player.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { App } from "../App";
import { answers, decodeFailure, segmentsOf, type Loaded } from "../Player";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import {
  at,
  events,
  inOtherWords,
  me,
  remoteSockets,
  serve,
  start,
  textTracks,
  type Handler,
  type Route,
} from "../testing";
import { declarations } from "../sourceChecks";
import { STOPPED_EVENT } from "../shell/events";
import { commandFor } from "./keys";
import { closePlayer, forgetSession, notePlaying, noteSession, openPlayer, usePlaying } from "./store";
import {
  inIntro,
  markersFrom,
  namedChapter,
  nextFrom,
  placeAt,
  SKIP_ALONE_MS,
  spriteFrom,
  UpNext,
  useSkipAlone,
  useUpNext,
  type Markers,
} from "./markers";
import { Details } from "./panels";
import { SeekBar } from "./SeekBar";
import type { Entry, NextUp } from "../queue/data";

/** Markers before the server's answer. */
const NO_MARKERS: Markers = { chapters: [], intros: [], credits: [], credits_ms: null, preview: null };

// jsdom has no Media Source Extensions: hls.js only says what it loads,
// and its errors are raised by hand. Let go, it clears the element's
// error, as hls.js does.
const hlsLoaded: string[] = [];
const hlsErrors: ((event: string, data: unknown) => void)[] = [];
vi.mock("hls.js", () => ({
  default: class {
    static Events = { ERROR: "hlsError" };
    media: HTMLVideoElement | null = null;
    on(event: string, handler: (event: string, data: unknown) => void) {
      if (event === "hlsError") hlsErrors.push(handler);
    }
    loadSource(url: string) {
      hlsLoaded.push(url);
    }
    attachMedia(media: HTMLVideoElement) {
      this.media = media;
    }
    destroy() {
      if (this.media) Object.defineProperty(this.media, "error", { configurable: true, value: null });
    }
  },
}));

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const decision = {
  session: "s1",
  copy: "c1",
  method: "remux",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 125_000,
  duration_ms: 6_000_000,
  audio: 1,
  quality: {
    chosen: "auto",
    playing: "original",
    offered: [
      { id: "4m", kbps: 4_000, lines: 720 },
      { id: "2m", kbps: 2_000, lines: 480 },
    ],
    server_choice: "original",
  },
  adaptive: false,
  original_only: false,
  reasons: ["container"],
  subtitles: null,
  subtitle_tracks: [],
  parts: [],
};
const direct = { ...decision, method: "direct", reasons: [] };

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
      audio_tracks: [
        { id: 1, codec: "ac3", language: "eng", channels: 6, default: true },
        { id: 2, codec: "aac", language: "eng", title: "Commentary", channels: 2, default: false },
      ],
      subtitle_tracks: [],
      subtitles: null,
    },
  ],
};

/** A signed-in owner's server with `routes`. */
function signedIn(routes: Record<string, Route>, who: unknown = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] } }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
    ...routes,
  });
}

const plays = (sent: { route: string; body: unknown }[]) =>
  sent.filter((s) => s.route === "POST /api/v1/play").map((s) => s.body);
const video = () => screen.getByLabelText("Video") as HTMLVideoElement;
const said = () => document.querySelector("section.player > .sr-only[aria-live]")?.textContent;
const settings = () => screen.getByRole("button", { name: "Settings: quality, speed and details" });

/** Opens Settings → Quality and picks `name`. */
async function pickQuality(user: ReturnType<typeof userEvent.setup>, name: RegExp) {
  if (!screen.queryByRole("dialog", { name: "Settings" })) await user.click(settings());
  await user.click(await screen.findByRole("button", { name: /^Quality/ }));
  await user.click(screen.getByRole("radio", { name }));
}

/**
 * The video of the stream given its file, and the controls driving it. They
 * take it a render or two after the file is set (the stream hands itself
 * over in an effect, and the controls read it in another), so the renders
 * those effects set off are let finish too. After a stream failed, not
 * `failed`, its video: that stays on the page for a moment once the next
 * stream is asked for, and what happens to it then is heard by no one.
 */
async function streaming(failed: HTMLVideoElement | null = null): Promise<HTMLVideoElement> {
  const playing = await vi.waitFor(() => {
    const now = video();
    expect(now).not.toBe(failed);
    expect(now.src).not.toBe("");
    return now;
  });
  await act(async () => {});
  return playing;
}

/** The stream made ready beside the one playing says it can play, and takes over. */
async function takeOver() {
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  const beside = [...document.querySelectorAll("video")].find((v) => v.getAttribute("aria-hidden") === "true")!;
  beside.dispatchEvent(new Event("canplay"));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(1));
}

test("a work plays from its page, and its player reports where it is", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const user = userEvent.setup();
  start("/works/w1");

  await user.click(await screen.findByRole("button", { name: "Play" }));
  expect(at.current).toBe("/play/w1");
  expect(await screen.findByRole("heading", { name: "Heat" })).toBeTruthy();
  await vi.waitFor(() => expect(video().src).toBe(`${location.origin}/api/v1/streams/k3y/file.mp4`));

  const play = plays(sent)[0] as {
    work: string;
    device: string;
    profile: { hls: unknown };
    start_ms: number | null;
    copy: string | null;
  };
  expect(play.work).toBe("w1");
  expect(play.device).toMatch(/^[0-9a-f-]{36}$/);
  expect(play.profile).toHaveProperty("hls");
  // Play, with no place to resume, plays from the start, on the copy the server chooses.
  expect(play.start_ms).toBe(0);
  expect(play.copy).toBeNull();

  // Closing reports a stop, at where it started, as it never played, and goes back.
  await user.click(screen.getByRole("button", { name: "Stop and close the player" }));
  expect(at.current).toBe("/works/w1");
  await vi.waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/playback/s1/report")).toBe(true));
  expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/report")?.body).toEqual({
    position_ms: 125_000,
    state: "stopped",
  });
});

test("a successful stop refreshes a fresh Home card without waiting for a progress event", async () => {
  let position = 125_000;
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: {
        rows: [
          {
            kind: "continue_watching",
            title: "Continue Watching",
            items: [{ ...heat, copies: 1, resume: { position_ms: position, duration_ms: 600_000 } }],
          },
        ],
      },
    }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "POST /api/v1/playback/s1/report": (body) => {
      const report = body as { state: string; position_ms: number };
      if (report.state === "stopped") position = report.position_ms;
      return { status: 200, body: {} };
    },
  });
  const { client } = start("/");
  client.setQueryDefaults(["home"], { staleTime: Infinity });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: /Resume Heat / }));
  await streaming();
  video().currentTime = 480;
  fireEvent.playing(video());
  await user.click(screen.getByRole("button", { name: "Stop and close the player" }));
  expect(await screen.findByRole("button", { name: "Resume Heat 1995 2 min left" })).toBeTruthy();
});

test("the small player asks before it opens over changes not saved", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  await user.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  act(() => at.navigate("/playlists/new"));
  await user.type(await screen.findByLabelText("Name"), "Picks");
  const open = screen.getByRole("button", { name: "Open the player" });
  await user.click(open);
  const question = await screen.findByRole("dialog", { name: "Leave without saving?" });
  expect(at.current).toBe("/playlists/new");
  await user.click(within(question).getByRole("button", { name: "Cancel" }));
  expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Picks");
  await user.click(open);
  await user.click(await screen.findByRole("button", { name: "Leave without saving" }));
  await waitFor(() => expect(at.current).toBe("/play/w1"));
});

test("the system's Next, with a film small over an editor with unsaved changes, asks before it opens", async () => {
  const handlers = new Map<string, (() => void) | null>();
  const session = { setActionHandler: (name: string, act: (() => void) | null) => handlers.set(name, act) };
  vi.stubGlobal("navigator", { ...navigator, mediaSession: session });
  const alien = { id: "e2", work: "w3", kind: "film", title: "Alien", duration_ms: 7_020_000 };
  const sent = signedIn({
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "GET /api/v1/playback/s1/queue": () => ({
      status: 200,
      body: { version: 1, now: { ...alien, id: "e1", work: "w1", title: "Heat" }, next: [alien], source: null },
    }),
    "GET /api/v1/playlists": () => ({ status: 200, body: { items: [] } }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  await screen.findByRole("button", { name: "Next: Alien" });
  await user.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  act(() => at.navigate("/playlists/new"));
  await user.type(await screen.findByLabelText("Name"), "Picks");
  act(() => handlers.get("nexttrack")?.());
  const question = await screen.findByRole("dialog", { name: "Leave without saving?" });
  expect(at.current).toBe("/playlists/new");
  await user.click(within(question).getByRole("button", { name: "Cancel" }));
  expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Picks");
  expect(sent.filter((s) => s.route === "POST /api/v1/play")).toHaveLength(1);
  act(() => handlers.get("nexttrack")?.());
  await user.click(await screen.findByRole("button", { name: "Leave without saving" }));
  await waitFor(() => expect(at.current).toBe("/play/w3"));
});

test("leaving the player keeps it playing in a corner, until it's closed", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const playing = await screen.findByLabelText("Video");
  await streaming();

  await user.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  expect(at.current).toBe("/works/w1");
  // The same video plays on, in the corner over the work's page, and nothing stopped.
  expect(await screen.findByRole("button", { name: "Open the player" })).toBeTruthy();
  expect(screen.getByLabelText("Video")).toBe(playing);
  expect(document.body.classList.contains("has-mini")).toBe(true);
  expect(sent.some((s) => s.route === "POST /api/v1/playback/s1/report")).toBe(false);

  // A poster under the player moves it sideways. A full-width row needs the other edge.
  const mini = playing.closest(".player.mini")!;
  const card = render(<button className="entry">Another film</button>).getByText("Another film");
  const x = window.innerWidth - 320;
  const y = window.innerHeight - 200;
  vi.spyOn(mini, "getBoundingClientRect").mockReturnValue(new DOMRect(x, y, 300, 180));
  const box = vi.spyOn(card, "getBoundingClientRect").mockReturnValue(new DOMRect(x, y, 120, 160));
  card.focus();
  expect(document.body.classList.contains("mini-left")).toBe(true);
  box.mockReturnValue(new DOMRect(0, y, window.innerWidth, 80));
  fireEvent.scroll(document);
  expect(document.body.classList.contains("mini-top")).toBe(true);

  // Opened again, it's the same playing, not a new one.
  await user.click(screen.getByRole("button", { name: "Open the player" }));
  expect(at.current).toBe("/play/w1");
  expect(await screen.findByRole("button", { name: "Leave the player (it keeps playing)" })).toBeTruthy();
  expect(screen.getByLabelText("Video")).toBe(playing);
  expect(plays(sent)).toHaveLength(1);
  expect(document.body.matches(".mini-left, .mini-top")).toBe(false);

  // Escape leaves too; the corner's × stops it.
  await user.keyboard("{Escape}");
  expect(at.current).toBe("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Stop and close the player" }));
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/report")?.body).toMatchObject({ state: "stopped" }),
  );
  expect(screen.queryByLabelText("Video")).toBeNull();
  expect(document.body.classList.contains("has-mini")).toBe(false);
});

test("the player says why a work plays as it does, or doesn't", async () => {
  let answer: ReturnType<Handler> = { status: 200, body: decision };
  signedIn({ "POST /api/v1/play": () => answer });
  const user = userEvent.setup();
  start("/play/w1");
  await vi.waitFor(() => expect(hlsLoaded).toEqual([`${location.origin}/api/v1/streams/k3y/file.mp4`]));
  await user.click(settings());
  await user.click(
    within(screen.getByRole("dialog", { name: "Settings" })).getByRole("button", { name: /How it plays/ }),
  );
  const details = screen.getByRole("complementary", { name: "How it plays" });
  expect(
    within(details).getByText("Direct Stream: the file's video and audio, repackaged for streaming."),
  ).toBeTruthy();
  expect(within(details).getByText("This browser doesn't open the file's format.")).toBeTruthy();
  // Under the player's title, no level of heading is skipped.
  expect(within(details).getByRole("heading", { level: 2 }).textContent).toBe("How it plays");
  expect(within(details).getAllByRole("heading", { level: 3 })[0]!.textContent).toBe("Why");
  // A remote reads down from here.
  expect(document.activeElement).toBe(within(details).getByRole("button", { name: "Close details" }));
  await user.click(screen.getByRole("button", { name: "Close details" }));
  expect(screen.queryByRole("complementary", { name: "How it plays" })).toBeNull();
  cleanup();

  answer = {
    status: 422,
    body: {
      code: "not_playable",
      message: "No copy of this plays on this device.",
      details: { reasons: ["video_codec"] },
    },
  };
  start("/play/w1");
  const card = await screen.findByRole("alert");
  expect(within(card).getByRole("heading", { name: "This can't play in this browser" })).toBeTruthy();
  expect(within(card).getByText("This browser doesn't play the video's codec.")).toBeTruthy();
});

test("a work played to its end reports a stop and offers to play again, as it was chosen", async () => {
  const sent = signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0, copy: "c1", audio: 2 } });
  await streaming();
  // What the page chose counts once: a reload asks where to start.
  await vi.waitFor(() => expect(at.state).toEqual({ title: "Heat" }));
  video().dispatchEvent(new Event("ended"));
  expect(await screen.findByRole("heading", { name: "You've finished Heat" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Play again" }));
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/report")?.body).toMatchObject({ state: "stopped" }),
  );
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  const [first, second] = plays(sent);
  expect(first).toMatchObject({ start_ms: 0, copy: "c1", audio: 2 });
  // The audio chosen stays with its copy, from the start.
  expect(second).toMatchObject({ copy: "c1", audio: 2, start_ms: 0 });
});

test("a copy chosen without audio stays when it plays again", async () => {
  const sent = signedIn({ "POST /api/v1/play": () => ({ status: 200, body: { ...direct, copy: "c2" } }) });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", copy: "c2", resume: true } });
  await streaming();
  video().dispatchEvent(new Event("ended"));
  await user.click(await screen.findByRole("button", { name: "Play again" }));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(plays(sent)[1]).toMatchObject({ copy: "c2", audio: null });
});

test("a stream that fails is asked for again of any copy, though the page named one", async () => {
  let n = 0;
  const sent = signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      return { status: 200, body: { ...direct, session: `s${n}` } };
    },
  });
  // Subtitles chosen on a work's page name their copy.
  start("/play/w1", { state: { title: "Heat", copy: "c1", subtitles: 3, resume: true } });
  const first = (await screen.findByLabelText("Video")) as HTMLVideoElement;
  // Once it's set going, it hears its failure.
  await vi.waitFor(() => expect(first.src).not.toBe(""));
  first.dispatchEvent(new Event("error"));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  const [asked, again] = plays(sent);
  expect(asked).toMatchObject({ copy: "c1", subtitles: 3 });
  expect(again).toMatchObject({ copy: null, replaces: "s1" });
});

test("How it plays keeps focus as a stream that fails is asked for again under it", async () => {
  let answer = () => {};
  const held = new Promise<void>((done) => (answer = done));
  let n = 0;
  signedIn({
    "POST /api/v1/play": async () => {
      n += 1;
      if (n > 1) await held;
      return { status: 200, body: { ...direct, session: `s${n}` } };
    },
  } as never);
  const user = userEvent.setup();
  start("/play/w1");
  const first = (await screen.findByLabelText("Video")) as HTMLVideoElement;
  await vi.waitFor(() => expect(first.src).not.toBe(""));
  await user.click(settings());
  await user.click(
    within(screen.getByRole("dialog", { name: "Settings" })).getByRole("button", { name: /How it plays/ }),
  );
  first.dispatchEvent(new Event("error"));
  await vi.waitFor(() => expect(screen.queryByRole("button", { name: "Close details" })).toBeNull());
  answer();
  // The card that says it's starting goes once it plays.
  await vi.waitFor(() => {
    screen.getByLabelText("Video").dispatchEvent(new Event("playing"));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close details" }));
  });
});

/** Fails `element` with a browser's error. */
function failWith(element: HTMLVideoElement, code: number, message: string) {
  Object.defineProperty(element, "error", { configurable: true, value: { code, message } });
  element.dispatchEvent(new Event("error"));
}
/** As a browser's decoder does: a decode error, its message naming the track or not. */
const decodeError = (element: HTMLVideoElement, message = "") => failWith(element, 3, message);
/** As Safari refuses a source: it can't play it, and says nothing of why. */
const refuseSilently = (element: HTMLVideoElement) => failWith(element, 4, "");

/** A browser whose `<video>` claims `types`. */
function claims(types: string[]) {
  vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((type: string) =>
    types.some((t) => type.startsWith(t)) ? "probably" : "",
  );
}

/** Safari, which plays HLS itself, decoding `audio` beside AAC, and H.264 and HEVC. */
const asSafari = (...audio: string[]) =>
  claims([
    "application/vnd.apple.mpegurl",
    'video/mp4; codecs="avc1',
    'video/mp4; codecs="hvc1',
    ...["mp4a", ...audio].map((codec) => `audio/mp4; codecs="${codec}`),
  ]);

test("audio, then video, a decoder refused played as it is are left out of the profile, so the next streams convert them", async () => {
  claims(['video/mp4; codecs="avc1', 'video/mp4; codecs="hvc1', 'audio/mp4; codecs="mp4a', 'audio/mp4; codecs="ac-3"']);
  let n = 0;
  const hevc = { ...heat, copies: [{ ...heat.copies[0], video_codec: "hevc" }] };
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: hevc }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...direct, session: `s${++n}` } }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(1));
  const profile = (body: unknown) => (body as { profile: { audio_decode: string[] } }).profile;
  expect(profile(plays(sent)[0]).audio_decode).toContain("ac3");
  const first = await streaming();
  // The copy's AC-3 track plays as it is: the decoder failing on it leaves it out.
  // The work's copies are known, so the track that plays is too.
  await vi.waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/works/w1")).toBe(true));
  await act(async () => {});
  decodeError(first);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(profile(plays(sent)[1]).audio_decode).not.toContain("ac3");
  expect(profile(plays(sent)[1]).audio_decode).toContain("aac");
  // Failing again, on the file's HEVC: that goes too.
  const decoders = (body: unknown) =>
    (body as { profile: { video: { codec: string }[] } }).profile.video.map((v) => v.codec);
  expect(decoders(plays(sent)[1])).toEqual(["h264", "hevc"]);
  const second = await streaming(first);
  decodeError(second, "PIPELINE_ERROR_DECODE: video decoder reinitialization failed");
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(decoders(plays(sent)[2])).toEqual(["h264"]);
});

test("a decoder failing under hls.js counts against the codec it was sent, though hls.js clears the element's error", async () => {
  // Not Safari: hls.js plays the stream.
  claims(['video/mp4; codecs="avc1', 'video/mp4; codecs="hvc1', 'audio/mp4; codecs="mp4a']);
  const output = {
    segments: "fmp4",
    video: { codec: "hevc", copied: true, tone_mapped: false },
    audio: { codec: "aac", copied: true, channels: 2 },
  };
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 200,
      body: { ...decision, session: `s${++n}`, url: "/api/v1/streams/k3y/main.m3u8", output },
    }),
  });
  hlsErrors.length = 0;
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await vi.waitFor(() => expect(hlsErrors.length).toBeGreaterThan(0));
  const element = video();
  Object.defineProperty(element, "error", { configurable: true, value: { code: 3, message: "" } });
  // One buffer for both tracks: whose isn't known, and AAC is never left out.
  act(() =>
    hlsErrors.at(-1)!("hlsError", {
      fatal: true,
      type: "mediaError",
      details: "bufferAppendError",
      sourceBufferName: "audiovideo",
    }),
  );
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  const decoders = (body: unknown) =>
    (body as { profile: { video: { codec: string }[] } }).profile.video.map((v) => v.codec);
  expect(decoders(plays(sent)[1])).toEqual(["h264"]);
});

test("sound Chrome refuses as it's added to the stream counts against its codec", async () => {
  const says = "PipelineStatus::CHUNK_DEMUXER_ERROR_APPEND_FAILED: ";
  const output = { segments: "fmp4", video: null, audio: { codec: "mp3", copied: true, channels: 2 } };
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, output } }),
  });
  claims(['video/mp4; codecs="avc1', 'audio/mp4; codecs="mp4a', "audio/mpeg"]);
  hlsErrors.length = 0;
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const decoders = () => (plays(sent).at(-1) as { profile: { audio_decode: string[] } }).profile.audio_decode;
  const fails = async (message: string) => {
    await vi.waitFor(() => expect(hlsErrors.length).toBeGreaterThan(0));
    const asked = plays(sent).length;
    const fail = hlsErrors.at(-1)!;
    hlsErrors.length = 0;
    Object.defineProperty(video(), "error", { configurable: true, value: { code: 4, message: says + message } });
    act(() => fail("hlsError", { fatal: true, details: "bufferAppendError", sourceBufferName: "audiovideo" }));
    await vi.waitFor(() => expect(plays(sent)).toHaveLength(asked + 1));
  };
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(1));
  expect(decoders()).toContain("mp3");
  // A segment that's broken isn't the codec's fault; one it says it doesn't support is.
  await fails("Append: stream parsing failed.");
  expect(decoders()).toContain("mp3");
  await fails("Unsupported audio object type 0x6b in esds.");
  expect(decoders()).not.toContain("mp3");
  expect(decoders()).toContain("aac");
});

test("only a decoder's refusal counts against a codec, not a file that failed to load", () => {
  const error = (code: number, message: string) => ({ code, message }) as MediaError;
  expect(decodeFailure(error(3, "PIPELINE_ERROR_DECODE: audio decoder failed"))).toEqual({
    decode: true,
    track: "audio",
  });
  expect(decodeFailure(error(4, "DEMUXER_ERROR_NO_SUPPORTED_STREAMS: no supported streams"))).toEqual({
    decode: true,
    track: null,
  });
  // Safari's says nothing either way: not counted.
  expect(decodeFailure(error(4, ""))).toEqual({ decode: false, track: null });
  expect(decodeFailure(error(4, "MEDIA_ELEMENT_ERROR: Format error"))).toEqual({ decode: false, track: null });
  expect(decodeFailure(error(4, "DEMUXER_ERROR_COULD_NOT_OPEN: FFmpegDemuxer: open context failed"))).toEqual({
    decode: false,
    track: null,
  });
  expect(decodeFailure(error(4, "404: Not Found"))).toEqual({ decode: false, track: null });
  expect(decodeFailure(error(2, "network error"))).toEqual({ decode: false, track: null });
  expect(decodeFailure(null)).toEqual({ decode: false, track: null });
});

test("Safari's silent refusal counts against the codec when the source answers, and not when it doesn't", async () => {
  claims(['video/mp4; codecs="avc1', 'audio/mp4; codecs="mp4a', 'audio/mp4; codecs="ac-3"']);
  let n = 0;
  let answers = true;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...direct, session: `s${++n}` } }),
    "HEAD /api/v1/streams/k3y/file.mp4": () => ({ status: answers ? 200 : 404 }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const profile = (body: unknown) => (body as { profile: { audio_decode: string[] } }).profile;
  await vi.waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/works/w1")).toBe(true));
  // The file that didn't load: nothing is left out.
  answers = false;
  const first = await streaming();
  refuseSilently(first);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(profile(plays(sent)[1]).audio_decode).toContain("ac3");
  // The file loads, so its decoder refused it: the copy's AC-3 goes.
  answers = true;
  refuseSilently(await streaming(first));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(profile(plays(sent)[2]).audio_decode).not.toContain("ac3");
  expect(sent.filter((s) => s.route === "HEAD /api/v1/streams/k3y/file.mp4")).toHaveLength(2);
});

/** A stream of 6 s fMP4 segments, its first rendition's at `v0/`, as the transcoder writes them. */
const MASTER =
  "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-STREAM-INF:BANDWIDTH=8000000\nv0/index.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2000000\nv1/index.m3u8\n";
const MEDIA = [
  "#EXTM3U",
  "#EXT-X-TARGETDURATION:6",
  "#EXT-X-PLAYLIST-TYPE:VOD",
  '#EXT-X-MAP:URI="init.mp4"',
  ...Array.from({ length: 1000 }, (_, n) => `#EXTINF:6.000000,\ns${n}.m4s`),
  "#EXT-X-ENDLIST",
].join("\n");

test("Safari's silent refusal of a stream counts against the codec when the segment that failed answers", async () => {
  asSafari("ac-3");
  const output = {
    segments: "fmp4",
    video: { codec: "h264", copied: true, tone_mapped: false },
    audio: { codec: "ac3", copied: true, channels: 6 },
  };
  let n = 0;
  let segment = 404;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 200,
      body: { ...decision, session: `s${++n}`, url: "/api/v1/streams/k3y/main.m3u8", output },
    }),
    "GET /api/v1/streams/k3y/main.m3u8": () => ({ status: 200, raw: MASTER }),
    "GET /api/v1/streams/k3y/v0/index.m3u8": () => ({ status: 200, raw: MEDIA }),
    "HEAD /api/v1/streams/k3y/v0/init.mp4": () => ({ status: 200 }),
    "HEAD /api/v1/streams/k3y/v0/s0.m4s": () => ({ status: 200 }),
    // 125 s in, where it starts: the 21st segment's.
    "HEAD /api/v1/streams/k3y/v0/s20.m4s": () => ({ status: segment }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const profile = (body: unknown) => (body as { profile: { audio_decode: string[] } }).profile;
  // The segment didn't load: nothing is left out.
  const first = await streaming();
  refuseSilently(first);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(profile(plays(sent)[1]).audio_decode).toContain("ac3");
  // It loads, so its decoder refused it: the stream's AC-3 goes.
  segment = 200;
  refuseSilently(await streaming(first));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(profile(plays(sent)[2]).audio_decode).not.toContain("ac3");
  expect(sent.filter((s) => s.route === "HEAD /api/v1/streams/k3y/v0/s20.m4s")).toHaveLength(2);
  expect(sent.some((s) => s.route.includes("/k3y/v1/"))).toBe(false);
});

test("a stream sought before it played isn't asked about: what failed may be what it read before", async () => {
  asSafari("ac-3");
  // Sought before its file is read: the seek waits for it.
  vi.spyOn(HTMLMediaElement.prototype, "readyState", "get").mockImplementation(() => 0);
  const output = {
    segments: "fmp4",
    video: { codec: "h264", copied: true, tone_mapped: false },
    audio: { codec: "ac3", copied: true, channels: 6 },
  };
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 200,
      body: { ...decision, session: `s${++n}`, url: "/api/v1/streams/k3y/main.m3u8", output },
    }),
    "GET /api/v1/streams/k3y/main.m3u8": () => ({ status: 200, raw: MASTER }),
    "GET /api/v1/streams/k3y/v0/index.m3u8": () => ({ status: 200, raw: MEDIA }),
    "HEAD /api/v1/streams/k3y/v0/init.mp4": () => ({ status: 200 }),
    "HEAD /api/v1/streams/k3y/v0/s0.m4s": () => ({ status: 200 }),
    "HEAD /api/v1/streams/k3y/v0/s22.m4s": () => ({ status: 200 }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await streaming();
  await user.keyboard("l");
  expect(said()).toBe("2:15");
  refuseSilently(video());
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(sent.some((s) => s.route.includes("/streams/"))).toBe(false);
  // It plays again from where it was sought to.
  expect((plays(sent)[1] as { start_ms: number }).start_ms).toBe(135_000);
  expect((plays(sent)[1] as { profile: { audio_decode: string[] } }).profile.audio_decode).toContain("ac3");
});

test("a stream of several sizes isn't asked about once it has played, nor one with no codec to count against", async () => {
  asSafari("ac-3");
  const copied = {
    segments: "fmp4",
    video: { codec: "h264", copied: true, tone_mapped: false },
    audio: { codec: "ac3", copied: true, channels: 6 },
  };
  const converted = {
    segments: "fmp4",
    video: { codec: "h264", copied: false, tone_mapped: false },
    audio: { codec: "aac", copied: false, channels: 2 },
  };
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 200,
      body: {
        ...decision,
        session: `s${++n}`,
        url: "/api/v1/streams/k3y/main.m3u8",
        adaptive: true,
        output: n === 1 ? copied : converted,
      },
    }),
    "GET /api/v1/streams/k3y/main.m3u8": () => ({ status: 200, raw: MASTER }),
    "GET /api/v1/streams/k3y/v0/index.m3u8": () => ({ status: 200, raw: MEDIA }),
    "HEAD /api/v1/streams/k3y/v0/init.mp4": () => ({ status: 200 }),
    "HEAD /api/v1/streams/k3y/v0/s20.m4s": () => ({ status: 200 }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  // Copied, but it played: the segment that failed may be another size's.
  const first = await streaming();
  first.dispatchEvent(new Event("playing"));
  refuseSilently(first);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  // Converted to H.264 and AAC: nothing it could count against.
  refuseSilently(await streaming(first));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(sent.some((s) => s.route.includes("/streams/"))).toBe(false);
  const profile = (body: unknown) => (body as { profile: { audio_decode: string[] } }).profile;
  expect(profile(plays(sent)[2]).audio_decode).toContain("ac3");
});

/**
 * Plays a work on a server that sends 5.1 as Bosh does (`convert_audio`):
 * `source` as it is where the profile decodes it, else E-AC-3, AC-3 or AAC,
 * the first it decodes; likewise HEVC video, else H.264. The browser
 * refuses what `refuses` says, by `fail`, until it plays or the player
 * gives up: the sound and video sent each time.
 */
async function ladder(
  source: string,
  refuses: (sent: { audio: string; video: string }) => boolean,
  fail: (element: HTMLVideoElement) => void,
) {
  let n = 0;
  const tried: { audio: string; video: string }[] = [];
  const copy = {
    ...heat.copies[0],
    video_codec: "hevc",
    audio_tracks: [{ id: 1, codec: source, language: "eng", channels: 6, default: true }],
  };
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...heat, copies: [copy] } }),
    "POST /api/v1/play": (body) => {
      const { profile } = body as { profile: { audio_decode: string[]; video: { codec: string }[] } };
      const audio = [source, "eac3", "ac3", "aac"].find((codec) => profile.audio_decode.includes(codec))!;
      const video = profile.video.some((v) => v.codec === "hevc") ? "hevc" : "h264";
      tried.push({ audio, video });
      const output = {
        segments: "fmp4",
        video: { codec: video, copied: video === "hevc", tone_mapped: false },
        audio: { codec: audio, copied: audio === source, channels: 6 },
      };
      const url = "/api/v1/streams/k3y/ts.m3u8";
      return { status: 200, body: { ...decision, session: `s${++n}`, start_ms: 0, url, output } };
    },
    "GET /api/v1/streams/k3y/ts.m3u8": () => ({
      status: 200,
      raw: "#EXTM3U\n#EXTINF:6,\na.ts\n#EXTINF:6,\nb.ts\n#EXTINF:6,\nc.ts\n#EXT-X-ENDLIST\n",
    }),
    ...Object.fromEntries(["a", "b", "c"].map((s) => [`HEAD /api/v1/streams/k3y/${s}.ts`, () => ({ status: 200 })])),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  let failing: HTMLVideoElement | null = null;
  const failedFor = () => screen.queryByText(/The stream keeps failing/) !== null;
  // Bounded, so a player that never gives up fails here, not on the test's time limit.
  for (let streams = 1; streams <= 12; streams += 1) {
    failing = await streaming(failing);
    if (!refuses(tried.at(-1)!)) return { tried, plays: true, sent };
    fail(failing);
    await vi.waitFor(() => expect(failedFor() || tried.length > streams).toBe(true));
    if (failedFor()) return { tried, plays: false, sent };
  }
  throw new Error(`it never ended: ${JSON.stringify(tried)}`);
}

const sounds = (tried: { audio: string }[]) => tried.map((t) => t.audio);

test.each([
  ["a decode error", (element: HTMLVideoElement) => decodeError(element, "Media failed to decode")],
  ["Safari's silence", refuseSilently],
])("sound converted to a codec the browser refuses goes on to the next, down to AAC, by %s", async (_, fail) => {
  asSafari("ec-3", "ac-3");
  // DTS, converted: E-AC-3, then AC-3, then AAC, which plays.
  const dts = await ladder("dts", ({ audio }) => audio !== "aac", fail);
  expect(dts.plays).toBe(true);
  expect(sounds(dts.tried)).toEqual(["eac3", "ac3", "aac"]);
  expect(dts.tried.every((t) => t.video === "hevc")).toBe(true);
  cleanup();
  // E-AC-3 taken: nothing more is left out.
  const taken = await ladder("dts", () => false, fail);
  expect(sounds(taken.tried)).toEqual(["eac3"]);
});

test("a track copied, refused, then refused converted to each codec, still gets to AAC", async () => {
  asSafari("ec-3", "ac-3", "flac");
  // Four streams: more than a stream that fails alike is asked for.
  const flac = await ladder("flac", ({ audio }) => audio !== "aac", decodeError);
  expect(flac.plays).toBe(true);
  expect(sounds(flac.tried)).toEqual(["flac", "eac3", "ac3", "aac"]);
  cleanup();
  // The video was what it refused, unsaid: it's found too, and the sound left out meanwhile comes back.
  const hevc = await ladder("dts", ({ video }) => video === "hevc", decodeError);
  expect(hevc.plays).toBe(true);
  expect(sounds(hevc.tried)).toEqual(["eac3", "ac3", "aac", "eac3"]);
  expect(hevc.tried.at(-1)).toEqual({ audio: "eac3", video: "h264" });
});

test("everything refused, the player says the stream keeps failing, and the next title starts afresh", async () => {
  asSafari("ec-3", "ac-3");
  const all = await ladder("dts", () => true, decodeError);
  expect(all.plays).toBe(false);
  // Each codec once with each video, then the last resort as often as any stream that fails.
  expect(all.tried.map((t) => `${t.video} ${t.audio}`)).toEqual([
    ...["hevc eac3", "hevc ac3", "hevc aac"],
    ...["h264 eac3", "h264 ac3", "h264 aac", "h264 aac", "h264 aac"],
  ]);
  cleanup();
  const next = await ladder("dts", () => false, decodeError);
  expect(next.tried).toEqual([{ audio: "eac3", video: "hevc" }]);
});

test("a stream refused in silence just after it began to play counts, once all it had read answers", async () => {
  asSafari("ec-3", "ac-3");
  // Safari shows the picture, then gets to the sound.
  const played = await ladder(
    "ac3",
    ({ audio }) => audio === "ac3",
    (element) => {
      element.dispatchEvent(new Event("playing"));
      refuseSilently(element);
    },
  );
  expect(sounds(played.tried)).toEqual(["ac3", "eac3"]);
  // What it was reading ahead too: the segment after the one it played.
  const asked = played.sent.filter((s) => s.route.startsWith("HEAD ")).map((s) => s.route.split("/").at(-1));
  expect(asked.sort()).toEqual(["a.ts", "b.ts"]);
  cleanup();
  // Played on well past the start, its codec isn't what failed.
  const later = await ladder(
    "ac3",
    () => true,
    (element) => {
      element.currentTime = 9;
      element.dispatchEvent(new Event("playing"));
      refuseSilently(element);
    },
  );
  expect(sounds(later.tried)).toEqual(["ac3", "ac3", "ac3"]);
  expect(later.plays).toBe(false);
  cleanup();
  // Even where the error leaves the browser's time at 0.
  const reset = await ladder(
    "ac3",
    () => true,
    (element) => {
      element.dispatchEvent(new Event("playing"));
      element.currentTime = 9;
      element.dispatchEvent(new Event("timeupdate"));
      element.currentTime = 0;
      refuseSilently(element);
    },
  );
  expect(sounds(reset.tried)).toEqual(["ac3", "ac3", "ac3"]);
  cleanup();
  // The player's own seek to where it starts, said late, isn't the person's.
  const placed = await ladder(
    "ac3",
    ({ audio }) => audio === "ac3",
    (element) => {
      element.dispatchEvent(new Event("playing"));
      element.dispatchEvent(new Event("seeking"));
      refuseSilently(element);
    },
  );
  expect(sounds(placed.tried)).toEqual(["ac3", "eac3"]);
  cleanup();
  // Nor sought with the browser's own controls: what it had read isn't known.
  const moved = await ladder(
    "ac3",
    () => true,
    (element) => {
      element.dispatchEvent(new Event("playing"));
      element.currentTime = 2;
      element.dispatchEvent(new Event("seeking"));
      refuseSilently(element);
    },
  );
  expect(sounds(moved.tried)).toEqual(["ac3", "ac3", "ac3"]);
});

test("a stream refused in silence before it plays is asked about as far as it had loaded", async () => {
  asSafari("ec-3", "ac-3");
  // Waiting for a press, it loads on.
  const waited = await ladder(
    "ac3",
    ({ audio }) => audio === "ac3",
    (element) => {
      Object.defineProperty(element, "buffered", { value: { length: 1, start: () => 0, end: () => 10 } });
      element.dispatchEvent(new Event("progress"));
      refuseSilently(element);
    },
  );
  expect(sounds(waited.tried)).toEqual(["ac3", "eac3"]);
  const asked = waited.sent.filter((s) => s.route.startsWith("HEAD ")).map((s) => s.route.split("/").at(-1));
  expect(asked.sort()).toEqual(["a.ts", "b.ts", "c.ts"]);
});

test.each([
  ["stays out once the stream without it has played on", false, "h264 aac"],
  ["may yet come back where the person only skipped ahead", true, "h264 eac3"],
])("sound left out on a guess %s", async (_, skipped, then) => {
  asSafari("ec-3", "ac-3");
  let streams = 0;
  const { tried } = await ladder(
    "dts",
    ({ video }) => video === "hevc",
    (element) => {
      streams += 1;
      if (streams === 3) {
        element.dispatchEvent(new Event("playing"));
        element.currentTime = 40;
        if (skipped) element.dispatchEvent(new Event("seeking"));
        element.dispatchEvent(new Event("timeupdate"));
      }
      decodeError(element);
    },
  );
  expect(tried.map((t) => `${t.video} ${t.audio}`)).toEqual(["hevc eac3", "hevc ac3", "hevc aac", then]);
});

test("sound left out on a guess comes back when the browser then names the video", async () => {
  asSafari("ec-3", "ac-3");
  let streams = 0;
  const { tried } = await ladder(
    "dts",
    ({ video }) => video === "hevc",
    (element) => decodeError(element, (streams += 1) === 1 ? "" : "video decoder reinitialization failed"),
  );
  expect(tried.map((t) => `${t.video} ${t.audio}`)).toEqual(["hevc eac3", "hevc ac3", "h264 eac3"]);
});

test("what failed is asked for again in the stream's first rendition: its init section and the segments there", async () => {
  serve({
    "GET /s/main.m3u8": () => ({ status: 200, raw: MASTER }),
    "GET /s/v0/index.m3u8": () => ({ status: 200, raw: MEDIA }),
    "GET /s/ts.m3u8": () => ({ status: 200, raw: "#EXTM3U\n#EXTINF:6,\na.ts\n#EXTINF:6,\nb.ts\n#EXT-X-ENDLIST\n" }),
    "GET /s/parts.m3u8": () => ({
      status: 200,
      raw: [
        "#EXTM3U",
        ...['#EXT-X-MAP:URI="p1.mp4"', "#EXTINF:6,", "a.m4s", "#EXTINF:6,", "b.m4s"],
        ...["#EXT-X-DISCONTINUITY", '#EXT-X-MAP:URI="p2.mp4"', "#EXTINF:6,", "c.m4s", "#EXT-X-ENDLIST"],
      ].join("\n"),
    }),
  });
  const signal = new AbortController().signal;
  const base = "http://localhost/s/";
  const files = async (playlist: string, loaded: Loaded) =>
    (await segmentsOf(base + playlist, loaded, signal)).map((file) => file.slice(base.length));
  const at = (seconds: number) => ({ from: seconds * 1000, to: seconds * 1000, ahead: false });
  expect(await files("main.m3u8", at(0))).toEqual(["v0/init.mp4", "v0/s0.m4s"]);
  expect(await files("main.m3u8", at(125))).toEqual(["v0/init.mp4", "v0/s0.m4s", "v0/s20.m4s"]);
  // All it had loaded, and the one after, which it was reading.
  expect(await files("main.m3u8", { from: 125_000, to: 133_000, ahead: true })).toEqual([
    "v0/init.mp4",
    "v0/s0.m4s",
    "v0/s20.m4s",
    "v0/s21.m4s",
    "v0/s22.m4s",
    "v0/s23.m4s",
  ]);
  // Loaded to a segment's end, give or take: it was reading the next, not the one after.
  for (const to of [5_999.9, 6_000, 6_016])
    expect(await files("parts.m3u8", { from: 0, to, ahead: true })).toEqual(["p1.mp4", "a.m4s", "b.m4s"]);
  // Parts joined: the init section of those loaded only.
  expect(await files("parts.m3u8", at(0))).toEqual(["p1.mp4", "a.m4s"]);
  expect(await files("parts.m3u8", at(13))).toEqual(["p1.mp4", "a.m4s", "p2.mp4", "c.m4s"]);
  // A media playlist of its own, of TS segments: no init section; loaded to its end, none after.
  expect(await files("ts.m3u8", { from: 7_000, to: 12_000, ahead: true })).toEqual(["a.ts", "b.ts"]);
  // Past its end, or a playlist that doesn't answer: nothing to ask.
  expect(await files("ts.m3u8", at(12))).toEqual([]);
  await expect(files("gone.m3u8", at(0))).rejects.toThrow();
});

test("what failed is waited for 5 s at most, and no longer once the player lets it go", async () => {
  const asked: Request[] = [];
  // A server that never answers, until the request is given up.
  vi.stubGlobal(
    "fetch",
    (request: Request) =>
      new Promise((_, reject) => {
        asked.push(request);
        request.signal.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
      }),
  );
  vi.useFakeTimers();
  try {
    const open = new AbortController();
    const timed = answers("http://localhost/file.mp4", null, open.signal);
    await vi.advanceTimersByTimeAsync(4_999);
    expect(asked[0]!.signal.aborted).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(await timed).toBe(false);
    expect(asked[0]!.signal.aborted).toBe(true);
    // Given up for time: the player's own signal isn't touched.
    expect(open.signal.aborted).toBe(false);
    // Let go sooner: given up at once.
    const stop = new AbortController();
    const closed = answers("http://localhost/main.m3u8", { from: 0, to: 0, ahead: false }, stop.signal);
    await vi.advanceTimersByTimeAsync(100);
    stop.abort();
    expect(await closed).toBe(false);
    expect(asked[1]!.signal.aborted).toBe(true);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});

test("one segment that fails settles it, without waiting for another still being made", async () => {
  const playlist = "#EXTM3U\n#EXTINF:6,\na.ts\n#EXTINF:6,\nb.ts\n#EXT-X-ENDLIST\n";
  let given = false;
  vi.stubGlobal("fetch", (request: Request) => {
    if (request.url.endsWith(".m3u8")) return Promise.resolve(new Response(playlist));
    if (request.url.endsWith("a.ts")) return Promise.resolve(new Response(null, { status: 404 }));
    return new Promise((_, reject) =>
      request.signal.addEventListener("abort", () => {
        given = true;
        reject(new DOMException("aborted", "AbortError"));
      }),
    );
  });
  vi.useFakeTimers();
  try {
    const loaded = { from: 0, to: 6_000, ahead: true };
    expect(await answers("http://localhost/main.m3u8", loaded, new AbortController().signal)).toBe(false);
    expect(given).toBe(true);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});

test("a player closed while Safari's refusal is asked about gives the question up", async () => {
  claims(['video/mp4; codecs="avc1', 'audio/mp4; codecs="mp4a', 'audio/mp4; codecs="ac-3"']);
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const server = globalThis.fetch;
  const heads: Request[] = [];
  vi.stubGlobal("fetch", (request: Request) => {
    if (request.method !== "HEAD") return server(request);
    heads.push(request);
    return new Promise(() => {});
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  refuseSilently(await streaming());
  await vi.waitFor(() => expect(heads).toHaveLength(1));
  expect(heads[0]!.signal.aborted).toBe(false);
  cleanup();
  expect(heads[0]!.signal.aborted).toBe(true);
  expect(plays(sent)).toHaveLength(1);
});

test("video a decoder refused, copied into a stream, is left out of the profile; AAC and H.264 never are", async () => {
  asSafari();
  const output = {
    segments: "fmp4",
    video: { codec: "hevc", copied: true, tone_mapped: false },
    audio: { codec: "aac", copied: true, channels: 2 },
  };
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => {
      n += 1;
      // Converted once HEVC is left out.
      const out = n === 1 ? output : { ...output, video: { codec: "h264", copied: false, tone_mapped: false } };
      return { status: 200, body: { ...decision, session: `s${n}`, output: out } };
    },
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const decoders = (body: unknown) =>
    (body as { profile: { video: { codec: string }[] } }).profile.video.map((v) => v.codec);
  const first = await streaming();
  decodeError(first, "PIPELINE_ERROR_DECODE: video decoder failed");
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(decoders(plays(sent)[0])).toEqual(["h264", "hevc"]);
  expect(decoders(plays(sent)[1])).toEqual(["h264"]);
  // Failing again on the copied AAC, or the converted H.264, leaves nothing more out.
  decodeError(await streaming(first), "audio renderer error");
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  const third = plays(sent)[2] as { profile: { audio_decode: string[] } };
  expect(decoders(third)).toEqual(["h264"]);
  expect(third.profile.audio_decode).toContain("aac");
});

test("played again after it kept failing, any copy may play, from where it was", async () => {
  // A session of its own each time, as the server gives, so each stream has a video of its own.
  let n = 0;
  const sent = signedIn({ "POST /api/v1/play": () => ({ status: 200, body: { ...direct, session: `s${++n}` } }) });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", copy: "c1", resume: true } });
  let failing: HTMLVideoElement | null = null;
  // Bounded, so a player that never gives up fails below, not on the test's time limit.
  for (let failed = 1; failed <= 10; failed += 1) {
    failing = await streaming(failing);
    expect(plays(sent)).toHaveLength(failed);
    failing.dispatchEvent(new Event("error"));
    // A failure either asks for the stream again or, once it keeps failing, offers to play again.
    const offered = () => screen.queryByRole("button", { name: /^Play again from/ }) !== null;
    await vi.waitFor(() => expect(offered() || plays(sent).length > failed).toBe(true));
    if (offered()) break;
  }
  expect(screen.getByRole("alert").textContent).toMatch(/The stream keeps failing/);
  const before = plays(sent).length;
  await user.click(screen.getByRole("button", { name: "Play again from 2:05" }));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(before + 1));
  expect(plays(sent).at(-1)).toMatchObject({ copy: null, start_ms: 125_000 });
});

test("the quality menu lists what the copy offers, and a pick takes over once its stream is ready", async () => {
  let n = 0;
  const sent = signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      if (n === 1) return { status: 200, body: direct };
      return {
        status: 200,
        body: {
          ...decision,
          session: "s2",
          url: "/api/v1/streams/n3w/master.m3u8",
          method: "transcode",
          quality: { ...decision.quality, chosen: "4m", playing: "4m" },
          reasons: ["quality"],
        },
      };
    },
  });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await user.click(settings());
  expect(screen.getByRole("button", { name: /^Quality/ }).textContent).toMatch(/Automatic · Original/);
  await user.click(screen.getByRole("button", { name: /^Quality/ }));
  const radios = screen.getAllByRole("radio") as HTMLInputElement[];
  expect(radios.map((r) => r.closest("label")?.querySelector("span:last-child")?.firstChild?.textContent)).toEqual([
    "Original",
    "Automatic · Original",
    "4 Mbps 720p",
    "2 Mbps 480p",
  ]);
  expect((screen.getByRole("radio", { name: /^Automatic/ }) as HTMLInputElement).checked).toBe(true);
  expect((plays(sent)[0] as { quality: unknown }).quality).toBeNull();

  await user.click(screen.getByRole("radio", { name: /^4 Mbps 720p/ }));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  expect(plays(sent)[1]).toMatchObject({
    quality: "4m",
    copy: "c1",
    replaces: "s1",
    keep_previous: true,
    start_ms: 125_000,
  });
  // The new stream loads beside the one playing, which plays on; the choices wait for it, the one chosen keeping the focus.
  expect(video().src).toBe(`${location.origin}/api/v1/streams/k3y/file.mp4`);
  expect(screen.getAllByRole<HTMLInputElement>("radio").map((r) => r.disabled)).toEqual([true, true, false, true]);
  await takeOver();
  expect((screen.getByRole("radio", { name: /^4 Mbps 720p/ }) as HTMLInputElement).checked).toBe(true);
  await user.click(screen.getByRole("button", { name: "Back to settings" }));
  await user.click(
    within(screen.getByRole("dialog", { name: "Settings" })).getByRole("button", { name: /How it plays/ }),
  );
  expect(screen.getByText("A lower quality was chosen.")).toBeTruthy();
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/report")?.body).toMatchObject({ state: "stopped" }),
  );
});

test("How it plays, drawn afresh for a new stream, leaves focus on a control in use", () => {
  const props = {
    copy: undefined,
    picture: undefined,
    audio: null,
    subtitles: null,
    lastStep: null,
    loadedAhead: null,
    frames: null,
  };
  const player = (drawn: number) => (
    <section className="player">
      <button type="button">Pause</button>
      <Details key={drawn} decision={decision as never} waiting={false} onClose={() => {}} {...props} />
    </section>
  );
  const { rerender } = render(player(1));
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close details" }));
  screen.getByText("Pause").focus();
  rerender(player(2));
  expect(document.activeElement).toBe(screen.getByText("Pause"));
});

test("the badge says how it plays, opens How it plays, and follows a new stream", async () => {
  const converted = {
    ...decision,
    session: "s2",
    url: "/api/v1/streams/n3w/master.m3u8",
    method: "transcode",
    quality: { ...decision.quality, chosen: "4m", playing: "4m" },
    reasons: ["quality"],
    output: {
      video: {
        copied: false,
        codec: "h264",
        width: 1280,
        height: 720,
        kbps: 3_808,
        dynamic_range: "sdr",
        tone_mapped: true,
      },
      audio: { copied: false, codec: "aac", channels: 6 },
      segments: "fmp4",
    },
  };
  let n = 0;
  signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      return { status: 200, body: n === 1 ? direct : converted };
    },
  });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  const badge = () => screen.getByRole("button", { name: /^How it plays: / });
  expect(badge().textContent).toBe("Direct Play");
  await user.click(badge());
  const details = screen.getByRole("complementary", { name: "How it plays" });
  expect(badge().getAttribute("aria-expanded")).toBe("true");
  const out = () =>
    [...within(screen.getByRole("complementary", { name: "How it plays" })).getAllByRole("row")]
      .slice(1)
      .map((r) => r.lastElementChild?.textContent);
  expect(out()).toEqual(["Direct Play", "Direct Play", "—", "Direct Play, by byte ranges"]);
  await user.click(within(details).getByRole("button", { name: "Close details" }));
  expect(document.activeElement).toBe(badge());

  await pickQuality(user, /^4 Mbps 720p/);
  await takeOver();
  await vi.waitFor(() => expect(badge().textContent).toBe("Video and Audio Transcoding"));
  await user.click(badge());
  expect(out()).toEqual(["H.264 · 720p · 3.8 Mbps · HDR to SDR", "AAC · 5.1", "—", "HLS, fMP4 segments"]);
});

test("each way of playing has its own words on the badge", async () => {
  const { modeWords } = await import("./playbackWords");
  const copied = {
    copied: true,
    codec: "hevc",
    width: 1920,
    height: 1080,
    kbps: null,
    dynamic_range: null,
    tone_mapped: false,
  };
  const audio = (converted: boolean) => ({ copied: !converted, codec: converted ? "aac" : "ac3", channels: 6 });
  const output = (videoCopied: boolean, audioConverted: boolean) => ({
    video: videoCopied ? copied : { ...copied, copied: false, codec: "h264", kbps: 11_808, dynamic_range: "sdr" },
    audio: audio(audioConverted),
    segments: "ts" as const,
  });
  const as = (method: string, out: ReturnType<typeof output> | null) =>
    modeWords({ ...decision, method, output: out } as never);
  expect(as("direct", null)).toBe("Direct Play");
  expect(as("remux", output(true, false))).toBe("Direct Stream");
  expect(as("audio", output(true, true))).toBe("Direct Stream · Audio Transcoding");
  expect(as("transcode", output(false, false))).toBe("Video Transcoding");
  expect(as("transcode", output(false, true))).toBe("Video and Audio Transcoding");
  // A way of playing a newer server has: no words, and no badge.
  expect(as("direct_stream", output(true, false))).toBe("");
  // A copy the transcoder fell back to converting.
  expect(as("remux", output(false, false))).toBe("Video Transcoding");
});

test("the Out column names a size by its lines, whichever way it stands", async () => {
  const { outWords } = await import("./playbackWords");
  const video = (width: number, height: number, kbps: number) => ({
    ...decision,
    method: "transcode",
    output: {
      video: { copied: false, codec: "h264", width, height, kbps, dynamic_range: "sdr", tone_mapped: false },
      audio: null,
      segments: "ts",
    },
  });
  expect(outWords(video(1080, 1920, 11_808) as never)?.video).toBe("H.264 · 1080p · 11.8 Mbps");
  expect(outWords(video(854, 480, 1_808) as never)?.video).toBe("H.264 · 480p · 1.8 Mbps");
  expect(outWords(video(854, 358, 1_808) as never)?.video).toBe("H.264 · 480p · 1.8 Mbps");
  expect(outWords(video(1920, 800, 11_950) as never)?.video).toBe("H.264 · 1080p · 12 Mbps");
  expect(outWords(video(1920, 1080, 11_808) as never)?.audio).toBe("—");
});

test("a start below the Original from the network's memory says so, not that it was lowered", async () => {
  signedIn({
    "POST /api/v1/play": () => ({
      status: 200,
      body: {
        ...decision,
        method: "transcode",
        quality: { ...decision.quality, playing: "4m" },
        reasons: ["started_network"],
      },
    }),
  });
  const user = userEvent.setup();
  start("/play/w1");
  await user.click(await screen.findByRole("button", { name: /^How it plays: / }));
  const details = screen.getByRole("complementary", { name: "How it plays" });
  expect(within(details).getByText("Started lower, as this network was slow last time.")).toBeTruthy();
  expect(within(details).getByText("Started at 4 Mbps 720p, what this network carried last time.")).toBeTruthy();
  expect(within(details).queryByText(/None yet/)).toBeNull();
  expect(within(details).queryByText("Lowered for your connection.")).toBeNull();
});

test("subtitles in picture in picture are sized from its window, and back after", async () => {
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  start("/play/w1");
  await streaming();
  const player = screen.getByRole("main");
  expect(within(player).getByRole("heading", { level: 1 })).toBeTruthy();
  expect(player.style.getPropertyValue("--p-cue-size")).toBe("");
  // Each time a track is drawn anew, the size it's drawn at.
  const drawn: string[] = [];
  const track = Object.defineProperty({}, "mode", {
    get: () => "showing",
    set: (mode) => mode === "showing" && drawn.push(player.style.getPropertyValue("--p-cue-size")),
  });
  Object.defineProperty(video(), "textTracks", { value: [track, { mode: "disabled" }] });
  const window = Object.assign(new EventTarget(), { width: 480, height: 270 });
  const enter = Object.assign(new Event("enterpictureinpicture"), { pictureInPictureWindow: window });
  act(() => {
    video().dispatchEvent(enter);
  });
  // Medium: 5.5 % of 270 px.
  expect(player.style.getPropertyValue("--p-cue-size")).toBe("15px");
  act(() => {
    window.height = 540;
    window.dispatchEvent(new Event("resize"));
  });
  expect(player.style.getPropertyValue("--p-cue-size")).toBe("30px");
  act(() => {
    window.height = 120;
    window.dispatchEvent(new Event("resize"));
  });
  expect(player.style.getPropertyValue("--p-cue-size")).toBe("12px");
  act(() => {
    video().dispatchEvent(new Event("leavepictureinpicture"));
  });
  expect(player.style.getPropertyValue("--p-cue-size")).toBe("");
  expect(player.classList.contains("p-in-pip")).toBe(false);
  // The one showing took each size as it came, not only the next.
  expect(drawn).toEqual(["15px", "30px", "12px"]);
});

test("subtitles in picture in picture aren't drawn larger for a TV's zoomed page", () => {
  const css = readFileSync(fileURLToPath(import.meta.url).replace(/player\.test\.tsx$/, "player.css"), "utf8");
  const said = (selector: string, property: string) =>
    declarations(css).find((d) => d.within.at(-1) === selector && d.property === property)?.value;
  // Drawn at the size times the zoom, which is one in that window; the video's own zoom is undone either way.
  expect(said(".player video::cue", "font")).toContain("calc(var(--p-cue-size) * var(--p-cue-zoom))");
  expect(said(".player.p-in-pip video", "--p-cue-zoom")).toBe("1");
  expect(said(".player video", "zoom")).toBe("calc(1 / var(--tv-zoom, 1))");
});

test("a new stream taking over in picture in picture gives subtitles back the player's sizes", async () => {
  let n = 0;
  signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      return {
        status: 200,
        body:
          n === 1
            ? direct
            : {
                ...decision,
                session: "s2",
                url: "/api/v1/streams/n3w/file.mp4",
                method: "direct",
                quality: { ...decision.quality, chosen: "4m", playing: "4m" },
              },
      };
    },
  });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  const player = document.querySelector(".player") as HTMLElement;
  const window = Object.assign(new EventTarget(), { width: 480, height: 270 });
  act(() => {
    video().dispatchEvent(Object.assign(new Event("enterpictureinpicture"), { pictureInPictureWindow: window }));
  });
  expect(player.style.getPropertyValue("--p-cue-size")).toBe("15px");
  await pickQuality(user, /^4 Mbps 720p/);
  await takeOver();
  await vi.waitFor(() => expect(player.style.getPropertyValue("--p-cue-size")).toBe(""));
  expect(player.classList.contains("p-in-pip")).toBe(false);
});

test("a step of Automatic in a report's answer plays again at Automatic, and says it went down", async () => {
  const sent = signedIn({
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: { change: { quality: "4m", reason: "network" } } }),
  });
  start("/play/w1");
  await streaming();
  video().dispatchEvent(new Event("playing"));
  expect(await screen.findByText("Quality lowered to 4 Mbps 720p.")).toBeTruthy();
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(plays(sent)[1]).toMatchObject({ quality: "auto", replaces: "s1", keep_previous: true });
  // Kept as what happened, worded as it's drawn: a change of language redraws it (#206).
  await inOtherWords("player", "ui.lowered", "Lowered: {{label}}.", () =>
    expect(screen.getByText("Lowered: 4 Mbps 720p.")).toBeTruthy(),
  );
});

test("a stream the browser won't play with sound plays muted, and says so: the first, and one taking over", async () => {
  let n = 0;
  signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      return { status: 200, body: { ...direct, session: `s${n}` } };
    },
  });
  // Safari, the press that asked long past (a slow answer): no sound without a gesture.
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(function (this: HTMLMediaElement) {
    return this.muted ? Promise.resolve() : Promise.reject(new DOMException("No gesture", "NotAllowedError"));
  });
  const user = userEvent.setup();
  start("/play/w1");
  const first = (await screen.findByLabelText("Video")) as HTMLVideoElement;
  expect(await screen.findByText("Playing without sound. Turn it on with the speaker button.")).toBeTruthy();
  expect(first.muted).toBe(true);
  // Turned on again, then the stream fails, and is asked for again replacing it.
  await user.click(screen.getByRole("button", { name: "Unmute" }));
  expect(first.muted).toBe(false);
  first.dispatchEvent(new Event("error"));
  expect(await screen.findByText("The sound was turned off to play on: turn it on in the player.")).toBeTruthy();
  expect(video().muted).toBe(true);
  expect(screen.getByRole("button", { name: "Unmute" })).toBeTruthy();
});

const subtitleTracks = [
  {
    id: 2,
    codec: "subrip",
    language: "eng",
    title: null,
    forced: false,
    default: false,
    hearing_impaired: true,
    picture: false,
    external: false,
    label_marks: ["hearing_impaired"],
  },
  {
    id: 3,
    codec: "hdmv_pgs_subtitle",
    language: "fre",
    title: null,
    forced: true,
    default: false,
    hearing_impaired: false,
    picture: true,
    external: false,
    label_marks: ["forced"],
  },
];

test("the subtitles menu lists the copy's tracks, and text chosen comes beside the stream, in the person's timing", async () => {
  const { cues, track } = textTracks();
  let n = 0;
  const sent = signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      if (n === 1) return { status: 200, body: { ...direct, subtitle_tracks: subtitleTracks } };
      return {
        status: 200,
        body: {
          ...direct,
          session: `s${n}`,
          url: "/api/v1/streams/n3w/file.mp4",
          subtitle_tracks: subtitleTracks,
          subtitles: { track: 2, delivery: "beside", url: "/api/v1/streams/n3w/subtitles.vtt" },
        },
      };
    },
    "GET /api/v1/streams/n3w/subtitles.vtt": () => ({
      status: 200,
      raw: "WEBVTT\n\n00:00:01.000 --> 00:00:02.500\nHello\n\n00:03.000 --> 00:04.000 align:start\n<i>there</i>\n\n00:03.000 --> 00:04.000\nHARBOR\n",
      headers: { "Content-Type": "text/vtt", "X-Bosh-Complete": "1" },
    }),
    "POST /api/v1/playback/s3/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await user.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  const list = screen.getByRole("group", { name: "Subtitles" });
  expect(
    within(list)
      .getAllByRole("radio")
      .map((r) => r.closest("label")?.textContent),
  ).toEqual(["Off", "English · SDH", "French · Forced"]);
  expect((within(list).getByRole("radio", { name: "Off" }) as HTMLInputElement).checked).toBe(true);
  // Timing moves only text the player draws.
  expect(screen.queryByRole("button", { name: /Subtitle timing/ })).toBeNull();
  expect(plays(sent)[0]).not.toHaveProperty("subtitles");

  await user.click(within(list).getByRole("radio", { name: "English · SDH" }));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  expect(plays(sent)[1]).toMatchObject({ subtitles: 2, replaces: "s1", keep_previous: true, copy: "c1" });
  await takeOver();
  await vi.waitFor(() => expect(cues.map((c) => c.text)).toEqual(["Hello", "<i>there</i>", "HARBOR"]));
  expect(track.mode).toBe("showing");
  expect((screen.getByRole("radio", { name: "English · SDH" }) as HTMLInputElement).checked).toBe(true);

  // Later by half a second, twice: the cues move.
  await user.click(screen.getByRole("button", { name: /Subtitle timing/ }));
  await user.click(screen.getByRole("button", { name: "Subtitles 0.5 seconds later" }));
  await user.click(screen.getByRole("button", { name: "Subtitles 0.5 seconds later" }));
  expect(screen.getByText("+1.0 s")).toBeTruthy();
  expect(cues.map((c) => [c.startTime, c.endTime])).toEqual([
    [2, 3.5],
    [4, 5],
    [4, 5],
  ]);
  await user.click(screen.getByRole("button", { name: "Reset to the file's timing" }));
  expect(cues[0]?.startTime).toBe(1);

  // A quality changed later keeps the track picked.
  await user.keyboard("{Escape}{Escape}");
  await pickQuality(user, /^4 Mbps 720p/);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(plays(sent)[2]).toMatchObject({ quality: "4m", subtitles: 2 });
});

test("subtitles the server refused aren't asked for again", async () => {
  const tracks = [subtitleTracks[0]];
  let n = 0;
  const sent = signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      if (n === 2) return { status: 429, body: { code: "too_many", message: "The transcoder is busy." } };
      return { status: 200, body: { ...direct, session: `s${n}`, subtitle_tracks: tracks } };
    },
  });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await user.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  await user.click(screen.getByRole("radio", { name: "English · SDH" }));
  await screen.findByText(/That can't change now/);
  expect((screen.getByRole("radio", { name: "Off" }) as HTMLInputElement).checked).toBe(true);

  await user.keyboard("{Escape}");
  await pickQuality(user, /^4 Mbps 720p/);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(plays(sent)[2]).not.toHaveProperty("subtitles");
});

test("subtitles the server left out aren't asked for again", async () => {
  const tracks = [{ ...subtitleTracks[1], id: 5, language: "eng", forced: false, label_marks: [] }];
  let n = 0;
  const sent = signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      const reasons = n === 2 ? ["subtitles_left_out"] : [];
      return { status: 200, body: { ...direct, session: `s${n}`, reasons, subtitle_tracks: tracks } };
    },
  });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await user.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  await user.click(screen.getByRole("radio", { name: "English" }));
  await takeOver();
  expect((screen.getByRole("radio", { name: "Off" }) as HTMLInputElement).checked).toBe(true);

  await user.keyboard("{Escape}");
  await pickQuality(user, /^4 Mbps 720p/);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(plays(sent)[2]).not.toHaveProperty("subtitles");
});

test("other audio is a new stream, and stays with its copy", async () => {
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": (body) => {
      n += 1;
      const audio = (body as { audio: number | null }).audio ?? 1;
      return { status: 200, body: { ...direct, session: `s${n}`, audio } };
    },
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  await user.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  const audio = screen.getByRole("group", { name: "Audio" });
  expect((within(audio).getByRole("radio", { name: "English 5.1" }) as HTMLInputElement).checked).toBe(true);
  await user.click(within(audio).getByRole("radio", { name: "English Stereo · Commentary" }));
  await takeOver();
  expect(plays(sent)[1]).toMatchObject({ audio: 2, copy: "c1", keep_previous: true });
  expect((screen.getByRole("radio", { name: "English Stereo · Commentary" }) as HTMLInputElement).checked).toBe(true);
  // Played again from a failure, the audio picked stays.
  video().dispatchEvent(new Event("error"));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(plays(sent)[2]).toMatchObject({ audio: 2, copy: "c1" });
});

test("the speed and the subtitles' look are set from their menus, and the look is kept", async () => {
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await user.click(settings());
  await user.click(screen.getByRole("button", { name: /^Playback speed/ }));
  await user.click(screen.getByRole("radio", { name: "1.5×" }));
  expect(video().playbackRate).toBe(1.5);
  // A part's next file starts at it too.
  expect(video().defaultPlaybackRate).toBe(1.5);
  await user.click(screen.getByRole("button", { name: "Back to settings" }));
  expect(screen.getByRole("button", { name: /^Playback speed/ }).textContent).toMatch(/1\.5×/);

  await user.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  await user.click(screen.getByRole("button", { name: /^Subtitle style/ }));
  await user.click(screen.getByRole("radio", { name: "Large" }));
  await user.click(screen.getByRole("radio", { name: "Yellow" }));
  await user.click(screen.getByRole("radio", { name: "Box" }));
  const player = document.querySelector("section.player") as HTMLElement;
  expect(player.dataset).toMatchObject({ subSize: "Large", subColor: "Yellow", subBack: "Box" });
  expect(JSON.parse(localStorage.getItem("bosh.player.subtitles") ?? "{}")).toEqual({
    size: "Large",
    color: "Yellow",
    back: "Box",
  });
  // Escape steps back a view, then closes the panel, focus back on its button.
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: /^Subtitle style/ }).textContent).toMatch(/Large, yellow/);
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Audio and subtitles" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Audio and subtitles" }));
  // Its button closes it too: Safari leaves focus in the panel at a click.
  await user.keyboard("{Enter}");
  screen.getByRole("button", { name: /^Subtitle style/ }).focus();
  await act(async () => screen.getByRole("button", { name: "Audio and subtitles" }).click());
  expect(screen.queryByRole("dialog", { name: "Audio and subtitles" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Audio and subtitles" }));
  // ? from within a panel closes it: closing the keys gives focus back to its button.
  await user.keyboard("{Enter}");
  const style = screen.getByRole("button", { name: /^Subtitle style/ });
  style.focus();
  await user.keyboard("?");
  expect(style.isConnected).toBe(false);
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Keyboard shortcuts" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Audio and subtitles" }));
  // From elsewhere with a panel open, to where it was.
  await user.keyboard("{Enter}");
  settings().focus();
  await user.keyboard("?{Escape}");
  expect(document.activeElement).toBe(settings());
});

test("the player's keys play, seek, change the volume and speed, and list themselves", async () => {
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.resolve());
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await streaming();
  await vi.waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe("Play"));
  play.mockClear();

  await user.keyboard("k");
  expect(play).toHaveBeenCalled();
  await user.keyboard("j");
  expect(said()).toBe("1:55");
  await user.keyboard("l");
  expect(said()).toBe("2:05");
  await user.keyboard("{ArrowRight}");
  expect(said()).toBe("2:10");
  await user.keyboard("3");
  expect(said()).toBe("30:00");
  await user.keyboard("{ArrowDown}");
  expect(said()).toBe("Volume 95%");
  expect(video().volume).toBeCloseTo(0.95);
  await user.keyboard("m");
  expect(said()).toBe("Muted");
  expect(video().muted).toBe(true);
  await user.keyboard("m");
  expect(said()).toBe("Sound on");
  await user.keyboard(">");
  expect(said()).toBe("Speed: 1.25×");
  expect(video().playbackRate).toBe(1.25);
  await user.keyboard("<<");
  expect(said()).toBe("Speed: 0.75×");
  await user.keyboard("c");
  expect(said()).toBe("This has no subtitles");
  await user.keyboard("n");
  expect(said()).toBe("Nothing comes next");

  // ? lists the keys; Escape closes the list, then leaves to the small player.
  await user.keyboard("?");
  const help = screen.getByRole("dialog", { name: "Keyboard shortcuts" });
  expect(within(help).getByText("Back or forward 10 seconds")).toBeTruthy();
  expect(within(help).getByRole("heading", { level: 2 })).toBeTruthy();
  expect(document.activeElement).toBe(within(help).getByRole("button", { name: "Close keyboard shortcuts" }));
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Keyboard shortcuts" })).toBeNull();
  await user.keyboard("{Escape}");
  expect(at.current).toBe("/works/w1");
  expect(await screen.findByRole("button", { name: "Open the player" })).toBeTruthy();
});

test("the seek bar seeks by its keys, and says where it is", async () => {
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  const bar = screen.getByRole("slider", { name: "Seek" });
  // The bar follows the stream once the stream has taken over, a render or two after its file is set.
  await vi.waitFor(() => expect(bar.getAttribute("aria-valuetext")).toBe("2 minutes 5 seconds of 1 hour 40 minutes"));
  bar.focus();
  await user.keyboard("{PageUp}");
  expect(bar.getAttribute("aria-valuenow")).toBe("185");
  await user.keyboard("{Home}");
  expect(bar.getAttribute("aria-valuenow")).toBe("0");
  await user.keyboard("{PageUp}{PageUp}");
  // Sought before the file was read, it starts there once it is.
  video().dispatchEvent(new Event("loadedmetadata"));
  expect(video().currentTime).toBe(120);
});

test("a cancelled drag on the seek bar doesn't seek; one let go seeks there", async () => {
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  start("/play/w1");
  await streaming();
  const bar = screen.getByRole("slider", { name: "Seek" });
  await vi.waitFor(() => expect(bar.getAttribute("aria-valuenow")).toBe("125"));
  vi.spyOn(bar, "getBoundingClientRect").mockReturnValue({
    left: 0,
    width: 1000,
    top: 0,
    height: 32,
    right: 1000,
    bottom: 32,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  });
  const pointer = (type: string, clientX: number) =>
    act(() => void bar.dispatchEvent(new PointerEvent(type, { bubbles: true, clientX, pointerId: 1 })));
  // jsdom has no pointer capture.
  bar.setPointerCapture = () => undefined;
  pointer("pointerdown", 500);
  expect(bar.getAttribute("aria-valuenow")).toBe("3000");
  pointer("pointercancel", 0);
  expect(bar.getAttribute("aria-valuenow")).toBe("125");
  pointer("pointerdown", 500);
  pointer("pointermove", 250);
  pointer("pointerup", 250);
  expect(bar.getAttribute("aria-valuenow")).toBe("1500");
});

test("keys are pressed as their fields keep them", () => {
  const nowhere = { inField: false, onButton: false, inPanel: false };
  expect(commandFor(" ", nowhere)).toBe("toggle");
  // A button presses itself with Space; a radio moves with the arrows.
  expect(commandFor(" ", { ...nowhere, onButton: true })).toBeNull();
  expect(commandFor("ArrowLeft", { ...nowhere, inField: true })).toBeNull();
  expect(commandFor("k", { ...nowhere, inField: true })).toBe("toggle");
  // Up and Down move through a panel's choices, not the volume.
  expect(commandFor("ArrowUp", { ...nowhere, inPanel: true })).toBeNull();
  expect(commandFor("N", nowhere)).toBe("previous");
  expect(commandFor("7", nowhere)).toEqual({ jump: 7 });
  expect(commandFor("x", nowhere)).toBeNull();
  // S skips the intro, from a field too, as the player's other letters do.
  expect(commandFor("s", nowhere)).toBe("skipIntro");
  expect(commandFor("S", { ...nowhere, inField: true })).toBe("skipIntro");
});

test("the system's media controls get the title and drive the player", async () => {
  const handlers = new Map<string, ((details: { seekTime?: number }) => void) | null>();
  const session = {
    metadata: null as unknown,
    setActionHandler: (name: string, handler: (() => void) | null) => handlers.set(name, handler),
  };
  vi.stubGlobal("navigator", { ...navigator, mediaSession: session });
  vi.stubGlobal(
    "MediaMetadata",
    class {
      constructor(readonly init: { title: string; artwork: unknown[] }) {}
    },
  );
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await streaming();
  await vi.waitFor(() => expect((session.metadata as { init: { title: string } } | null)?.init.title).toBe("Heat"));
  act(() => handlers.get("seekforward")?.({}));
  expect(said()).toBe("2:15");
  act(() => handlers.get("seekto")?.({ seekTime: 600 }));
  expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuenow")).toBe("600");
  // Played to its end, the system's Play doesn't start it again behind the card.
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.resolve());
  video().dispatchEvent(new Event("ended"));
  await screen.findByRole("heading", { name: "You've finished Heat" });
  act(() => handlers.get("play")?.({}));
  expect(play).not.toHaveBeenCalled();
  cleanup();
  expect(handlers.get("play")).toBeNull();
});

test("opened without being told where to start, the player asks", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...heat, resume: { position_ms: 3_734_000, duration_ms: 6_000_000 } },
    }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const user = userEvent.setup();
  start("/play/w1");
  expect(await screen.findByRole("heading", { name: "Resume Heat?" })).toBeTruthy();
  expect(screen.getByText("You stopped at 1:02:14, with 38 min left.")).toBeTruthy();
  expect(plays(sent)).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Resume from 1:02:14" }));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(1));
  expect(plays(sent)[0]).toMatchObject({ start_ms: 3_734_000 });
  cleanup();

  start("/play/w1");
  await user.click(await screen.findByRole("button", { name: "Start over" }));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(plays(sent)[1]).toMatchObject({ start_ms: 0 });
});

test("a work every copy of which is offline says so, and tries again", async () => {
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => {
      n += 1;
      return n === 1
        ? {
            status: 503,
            body: {
              code: "unavailable",
              message: "This can't play now: every copy's location is offline.",
              details: { why: "offline" },
            },
          }
        : { status: 200, body: direct };
    },
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const card = await screen.findByRole("alert");
  expect(within(card).getByRole("heading", { name: "Heat is unavailable" })).toBeTruthy();
  expect(within(card).getByText(/Nothing has been removed/)).toBeTruthy();
  await user.click(within(card).getByRole("button", { name: "Try again" }));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(plays(sent)[1]).toMatchObject({ start_ms: 0 });
  await streaming();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("the cards say what stops it playing, and who can change it", async () => {
  let answer: ReturnType<Handler> = {
    status: 503,
    body: {
      code: "unavailable",
      message: "This can't play now: the transcoder isn't running.",
      details: { why: "transcoder_down" },
    },
  };
  const routes = { "POST /api/v1/play": () => answer };
  signedIn(routes);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(await screen.findByRole("heading", { name: "Heat can't start right now" })).toBeTruthy();
  expect(screen.getByText(/the transcoder isn't answering/)).toBeTruthy();
  cleanup();

  answer = {
    status: 429,
    body: {
      code: "limit_reached",
      message: "You're playing as many things as you may at once. Stop one to play this.",
      details: { limit: "streams", sessions: [] },
    },
  };
  signedIn(routes);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(await screen.findByRole("heading", { name: "Too many streams" })).toBeTruthy();
  expect(screen.getByText(/as many things as you may at once/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  cleanup();

  // The server converts no video: an administrator gets the setting, a member who can.
  answer = {
    status: 429,
    body: {
      code: "limit_reached",
      message: "This server doesn't convert video.",
      details: { limit: "no_video_conversion", sessions: [] },
    },
  };
  signedIn(routes);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(await screen.findByRole("heading", { name: "This can't play in this browser" })).toBeTruthy();
  expect(
    screen.getByRole("link", { name: "Turn on video conversion in Settings → Playback" }).getAttribute("href"),
  ).toBe("/settings/playback");
  cleanup();

  signedIn(routes, { ...me, profile: { ...me.profile, role: "member" } });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(await screen.findByText("The person who runs this server can turn video conversion on.")).toBeTruthy();
  expect(screen.queryByRole("link", { name: /Settings → Playback/ })).toBeNull();
  cleanup();

  // Who runs the server is named, where the server says.
  signedIn(routes, { ...me, profile: { ...me.profile, role: "member" }, server: { owner: "Simon" } });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(await screen.findByText("Simon, who runs this server, can turn video conversion on.")).toBeTruthy();
  // Back goes to the work's page, and closes the player.
  await userEvent.setup().click(screen.getByRole("button", { name: "Back to Heat" }));
  expect(at.current).toBe("/works/w1");
});

test("a work that can't be reached says nothing has been removed, and tries again", async () => {
  let gets = 0;
  const offline = { ...heat, available: false, copies: heat.copies.map((c) => ({ ...c, available: false })) };
  signedIn({
    "GET /api/v1/works/w1": () => {
      gets += 1;
      return { status: 200, body: offline };
    },
  });
  const user = userEvent.setup();
  start("/works/w1");
  expect(await screen.findByText("Can't play right now.")).toBeTruthy();
  expect(screen.getByText(/Nothing has been removed: it plays again when the folder is back/)).toBeTruthy();
  expect(screen.getByRole("link", { name: "See the locations in Settings" }).getAttribute("href")).toBe(
    "/settings/libraries",
  );
  expect(screen.getByRole("button", { name: "Play" }).getAttribute("aria-describedby")).toBe("w1-unavailable");
  const before = gets;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("Still can't play: the folder is still out of reach.")).toBeTruthy();
  expect(gets).toBe(before + 1);
  cleanup();

  signedIn(
    { "GET /api/v1/works/w1": () => ({ status: 200, body: offline }) },
    { ...me, profile: { ...me.profile, role: "member" } },
  );
  start("/works/w1");
  expect(await screen.findByText("Can't play right now.")).toBeTruthy();
  expect(screen.queryByRole("link", { name: "See the locations in Settings" })).toBeNull();
});

const credits: Markers = {
  ...NO_MARKERS,
  intros: [{ start_ms: 52_000, end_ms: 130_000 }],
  credits_ms: 100_000,
};

const nextEntry: Entry = {
  id: "e2",
  work: "w2",
  kind: "episode",
  title: "The next one",
  show: "Slow Horses",
  season: 1,
  episode: 2,
};
const nextUp = (more: Partial<NextUp> = {}): NextUp => ({
  entry: nextEntry,
  from_source: true,
  autoplay: true,
  count_s: 10,
  still_watching: false,
  ...more,
});

test("Up next counts down from what the server says, plays what's next, or stays", () => {
  const go = vi.fn();
  const next = nextUp();
  const { result, rerender } = renderHook(({ time, n }) => useUpNext(n, time, true, true, go), {
    initialProps: { time: 90_000, n: null as NextUp | null },
  });
  expect(result.current).toMatchObject({ card: false, counting: false });
  rerender({ time: 100_000, n: next });
  expect(result.current).toMatchObject({ card: true, counting: true, left: 10 });
  rerender({ time: 104_000, n: next });
  expect(result.current.left).toBe(6);
  rerender({ time: 110_000, n: next });
  expect(go).toHaveBeenCalledWith(nextEntry);
  expect(go).toHaveBeenCalledTimes(1);

  // Staying leaves a pill; seeking back before the count counts afresh.
  const stay = renderHook(({ time, n }) => useUpNext(n, time, true, true, go), {
    initialProps: { time: 101_000, n: next as NextUp | null },
  });
  act(() => stay.result.current.stay());
  expect(stay.result.current).toMatchObject({ card: false, counting: false, pill: true });
  stay.rerender({ time: 50_000, n: null });
  stay.rerender({ time: 100_500, n: next });
  expect(stay.result.current).toMatchObject({ counting: true, left: 10 });
});

test("Up next waits with Autoplay off, and asks Still watching? without counting", () => {
  const go = vi.fn();
  const off = renderHook(() => useUpNext(nextUp(), 120_000, true, false, go));
  expect(off.result.current).toMatchObject({ card: true, counting: false, asking: false });
  const serverOff = renderHook(() => useUpNext(nextUp({ autoplay: false }), 120_000, true, true, go));
  expect(serverOff.result.current).toMatchObject({ card: true, counting: false });
  const asking = renderHook(() => useUpNext(nextUp({ still_watching: true }), 120_000, true, true, go));
  expect(asking.result.current).toMatchObject({ card: true, counting: false, asking: true });
  // Not live (ended, or another device): nothing shows.
  expect(renderHook(() => useUpNext(nextUp(), 120_000, false, true, go)).result.current.card).toBe(false);
  expect(go).not.toHaveBeenCalled();
});

test("Up next's card counts with Play now, Stay and Queue; waits; or asks Still watching?", async () => {
  const user = userEvent.setup();
  const play = vi.fn();
  const stay = vi.fn();
  const queue = vi.fn();
  const card = (more: Partial<Parameters<typeof UpNext>[0]>) =>
    render(
      <UpNext
        title="S1 E2 · The next one"
        from="Next in Slow Horses"
        left={6.2}
        seconds={10}
        paused={false}
        counting
        asking={false}
        onPlay={play}
        onStay={stay}
        onQueue={queue}
        {...more}
      />,
    );
  card({});
  expect(screen.getByRole("heading", { name: "S1 E2 · The next one" })).toBeTruthy();
  expect(screen.getByText("Next in Slow Horses · in 7 s")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Play now" }));
  await user.click(screen.getByRole("button", { name: "Stay" }));
  await user.click(screen.getByRole("button", { name: "Queue" }));
  expect(play).toHaveBeenCalled();
  expect(stay).toHaveBeenCalled();
  expect(queue).toHaveBeenCalled();
  cleanup();

  card({ paused: true });
  expect(screen.getByText("Next in Slow Horses · paused")).toBeTruthy();
  cleanup();

  card({ counting: false });
  expect(screen.getByText("Next in Slow Horses. Autoplay is off.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Play" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Not now" })).toBeTruthy();
  cleanup();

  card({ counting: false, asking: true });
  expect(screen.getByRole("heading", { name: "Still watching?" })).toBeTruthy();
  expect(screen.getByText("Next: S1 E2 · The next one")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Keep watching" })).toBeTruthy();
});

test("Skip intro shows in the intro", () => {
  expect(inIntro(credits, 60_000)).toEqual({ start_ms: 52_000, end_ms: 130_000 });
  expect(inIntro(credits, 129_500)).toBeNull();
  expect(inIntro(NO_MARKERS, 60_000)).toBeNull();
});

test("the play answer's markers: every intro, the last credits in the second half, chapters in order", () => {
  const from = markersFrom(
    [
      { kind: "credits", start_ms: 1_000, end_ms: 2_000 },
      { kind: "intro", start_ms: 10_000, end_ms: 70_000 },
      { kind: "intro", start_ms: 900_000, end_ms: 950_000 },
      { kind: "credits", start_ms: 2_500_000, end_ms: 2_700_000 },
    ],
    [
      { start_ms: 600_000, name: "Middle" },
      { start_ms: 0, name: "Start" },
      { start_ms: 900_000, name: "" },
      { start_ms: 1_200_000, name: "Chapter 07" },
    ],
    2_700_000,
    null,
    (n) => `Chapter ${n}`,
  );
  expect(from.intros).toEqual([
    { start_ms: 10_000, end_ms: 70_000 },
    { start_ms: 900_000, end_ms: 950_000 },
  ]);
  expect(inIntro(from, 920_000)).toEqual({ start_ms: 900_000, end_ms: 950_000 });
  expect(from.credits_ms).toBe(2_500_000);
  // Every credits range is drawn, the early one too; only the last in the second half marks the end.
  expect(from.credits).toEqual([
    { start_ms: 1_000, end_ms: 2_000 },
    { start_ms: 2_500_000, end_ms: 2_700_000 },
  ]);
  // A chapter the file doesn't name is called by its place; one it numbers keeps the file's name (for the list).
  expect(from.chapters.map((c) => c.name)).toEqual(["Start", "Middle", "Chapter 3", "Chapter 07"]);
  expect(from.chapters.map((c) => !!c.numbered)).toEqual([false, false, true, false]);
  // Credits past the end don't hide those before.
  expect(
    markersFrom(
      [
        { kind: "credits", start_ms: 2_400_000, end_ms: 2_500_000 },
        { kind: "credits", start_ms: 2_660_000, end_ms: 2_700_000 },
      ],
      [],
      2_650_000,
      null,
    ).credits_ms,
  ).toBe(2_400_000);
  // Credits only early on (a cold open's) aren't the end.
  expect(markersFrom([{ kind: "credits", start_ms: 1_000, end_ms: 2_000 }], [], 2_700_000, null).credits_ms).toBeNull();
  expect(markersFrom(undefined, undefined, 0, null)).toEqual(NO_MARKERS);
  // What's next is named from the credits, else 30 s before the end, never later.
  expect(nextFrom(from, 2_700_000)).toBe(2_500_000);
  expect(nextFrom(NO_MARKERS, 2_700_000)).toBe(2_670_000);
  expect(nextFrom({ ...from, credits_ms: 2_690_000 }, 2_700_000)).toBe(2_670_000);
});

test("Skip intro comes from the play answer, skips to the intro's end, and takes the focus on a TV", async () => {
  document.documentElement.classList.add("tv");
  try {
    const intro = { kind: "intro", start_ms: 100_000, end_ms: 190_000 };
    signedIn({
      "POST /api/v1/play": () => ({
        status: 200,
        body: { ...direct, markers: [intro], chapters: [{ start_ms: 0, name: "Opening" }] },
      }),
    });
    start("/play/w1", { state: { title: "Heat", start_ms: 125_000 } });
    await streaming();
    video().dispatchEvent(new Event("loadedmetadata"));
    const skip = await screen.findByRole("button", { name: "Skip intro" });
    await vi.waitFor(() => expect(document.activeElement).toBe(skip));
    await userEvent.setup().click(skip);
    expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuenow")).toBe("190");
    expect(said()).toBe("Intro skipped");
  } finally {
    document.documentElement.classList.remove("tv");
  }
});

test("Skip intro's 8 seconds by itself start as an intro is entered, once it can be seen, and again on entering it anew", () => {
  vi.useFakeTimers();
  try {
    expect(SKIP_ALONE_MS).toBe(8_000);
    const { result, rerender } = renderHook(({ entered, showable, known }) => useSkipAlone(entered, showable, known), {
      initialProps: { entered: null as string | null, showable: true, known: true },
    });
    expect(result.current).toBe(false);
    // Entered while a card covers the picture: the count waits for it to go.
    rerender({ entered: "w1:100000", showable: false, known: true });
    act(() => void vi.advanceTimersByTime(20_000));
    expect(result.current).toBe(true);
    rerender({ entered: "w1:100000", showable: true, known: true });
    act(() => void vi.advanceTimersByTime(5_000));
    // A stream that failed, asked again: nothing known meanwhile, and the count waits.
    rerender({ entered: null, showable: true, known: false });
    expect(result.current).toBe(false);
    act(() => void vi.advanceTimersByTime(20_000));
    rerender({ entered: "w1:100000", showable: true, known: true });
    expect(result.current).toBe(true);
    // Small, or in picture in picture: it waits too, with its 3 seconds left.
    rerender({ entered: "w1:100000", showable: false, known: true });
    act(() => void vi.advanceTimersByTime(20_000));
    rerender({ entered: "w1:100000", showable: true, known: true });
    act(() => void vi.advanceTimersByTime(2_900));
    expect(result.current).toBe(true);
    act(() => void vi.advanceTimersByTime(200));
    expect(result.current).toBe(false);
    // Out of it and back in: a fresh count.
    rerender({ entered: null, showable: true, known: true });
    rerender({ entered: "w1:100000", showable: true, known: true });
    expect(result.current).toBe(true);
    act(() => void vi.advanceTimersByTime(8_000));
    expect(result.current).toBe(false);
    // The next title's intro is entered anew, at the same time or not.
    rerender({ entered: "w2:100000", showable: true, known: true });
    expect(result.current).toBe(true);
  } finally {
    vi.useRealTimers();
  }
});

describe("Skip intro, as it plays", () => {
  const intro = { kind: "intro", start_ms: 100_000, end_ms: 190_000 };
  /** The pill in the page, shown or faded out. */
  const pill = () => screen.queryByRole("button", { name: "Skip intro" });
  /** The pill as it shows: null while it's out of sight. */
  const skip = () => {
    const shown = pill();
    return shown && !shown.classList.contains("is-out") ? shown : null;
  };
  const idle = () => document.querySelector(".player")!.classList.contains("p-idle");
  const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms));
  /** The playhead moves to `seconds`, by a seek or by playing. */
  const reach = (seconds: number) =>
    act(() => {
      video().currentTime = seconds;
      video().dispatchEvent(new Event("timeupdate"));
    });
  const moveMouse = () => act(() => void fireEvent.pointerMove(document.querySelector(".player")!));

  /** Playing from the start, before the intro: the controls' hiding and Skip's count both on the fake clock. */
  async function playing() {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "performance"] });
    vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockReturnValue(false);
    return signedIn({
      "POST /api/v1/play": () => ({ status: 200, body: { ...direct, start_ms: 0, markers: [intro] } }),
    });
  }
  async function playingFromStart() {
    const sent = await playing();
    start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
    await streaming();
    act(() => {
      video().dispatchEvent(new Event("loadedmetadata"));
      video().dispatchEvent(new Event("playing"));
    });
    reach(30);
    expect(skip()).toBeNull();
    return sent;
  }

  afterEach(() => vi.useRealTimers());

  test("shows by itself for 8 seconds, then hides while the controls do", async () => {
    await playingFromStart();
    reach(101);
    moveMouse();
    expect(skip()).not.toBeNull();
    // The controls hide after 3 seconds; Skip intro stays by itself.
    wait(3_500);
    expect(idle()).toBe(true);
    expect(skip()).not.toBeNull();
    wait(4_000);
    expect(skip()).not.toBeNull();
    // Past 8 seconds, gone with the controls: faded out, out of Tab's way,
    // but still there for a screen reader's browse mode.
    wait(1_000);
    expect(idle()).toBe(true);
    expect(skip()).toBeNull();
    expect(pill()!.tabIndex).toBe(-1);
    // Pressed from there (browse mode), it skips.
    act(() => void fireEvent.click(pill()!));
    expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuenow")).toBe("190");
  });

  test("its 8 seconds wait while it can't be seen, and go on from where they were", async () => {
    await playingFromStart();
    reach(101);
    wait(5_000);
    expect(skip()).not.toBeNull();
    // A background tab: the count stops with 3 seconds left.
    const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    act(() => void document.dispatchEvent(new Event("visibilitychange")));
    wait(20_000);
    hidden.mockReturnValue("visible");
    act(() => void document.dispatchEvent(new Event("visibilitychange")));
    expect(skip()).not.toBeNull();
    wait(2_900);
    expect(skip()).not.toBeNull();
    wait(200);
    expect(idle()).toBe(true);
    expect(skip()).toBeNull();
  });

  test("after its 8 seconds, shows with the controls and hides with them", async () => {
    await playingFromStart();
    reach(101);
    wait(9_000);
    expect(skip()).toBeNull();
    moveMouse();
    expect(idle()).toBe(false);
    expect(skip()).not.toBeNull();
    wait(3_500);
    expect(idle()).toBe(true);
    expect(skip()).toBeNull();
    // Pressing it still skips to the intro's end, and says so.
    moveMouse();
    act(() => void fireEvent.click(skip()!));
    expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuenow")).toBe("190");
    expect(said()).toBe("Intro skipped");
  });

  test("stays while the mouse is over it or it has the focus, and gives the bars' hover back as it goes", async () => {
    await playingFromStart();
    reach(101);
    wait(9_000);
    moveMouse();
    act(() => void fireEvent.pointerOver(skip()!));
    // Playing renders it again as time moves on, which the hiding reads.
    reach(102);
    wait(5_000);
    expect(skip()).not.toBeNull();
    act(() => void fireEvent.pointerOut(skip()!, { relatedTarget: document.querySelector(".p-frame") }));
    act(() => skip()!.focus());
    wait(5_000);
    expect(idle()).toBe(true);
    expect(skip()).not.toBeNull();
    // The window losing the focus leaves it on the pill, which stays.
    act(() => void skip()!.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    wait(5_000);
    expect(skip()).not.toBeNull();
    act(() => skip()!.blur());
    expect(skip()).toBeNull();
    // Back in the window with the focus moved elsewhere meanwhile, and no blur: it goes.
    moveMouse();
    act(() => skip()!.focus());
    act(() => void skip()!.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    vi.spyOn(document, "activeElement", "get").mockReturnValue(document.body);
    act(() => void globalThis.dispatchEvent(new FocusEvent("focus")));
    wait(3_500);
    expect(skip()).toBeNull();
    // Resting on the seek bar's bar as the intro ends: the controls stay.
    moveMouse();
    act(() => void fireEvent.pointerOver(document.querySelector(".p-bottom")!));
    reach(195);
    reach(196);
    wait(5_000);
    expect(idle()).toBe(false);
  });

  test("on a TV takes the focus only in its 8 seconds, then gives it back to Play", async () => {
    document.documentElement.classList.add("tv");
    try {
      await playingFromStart();
      reach(101);
      expect(document.activeElement).toBe(skip());
      wait(8_500);
      expect(document.activeElement).toBe(document.querySelector(".p-bottom .p-play"));
      // Shown again with the controls, it's reached from them, not given the focus.
      moveMouse();
      expect(skip()).not.toBeNull();
      expect(document.activeElement).not.toBe(skip());
    } finally {
      document.documentElement.classList.remove("tv");
    }
  });

  test("S skips the intro, shown or not, and does nothing outside one", async () => {
    const sent = await playingFromStart();
    const press = (key: string, more: KeyboardEventInit = {}) => {
      const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more });
      act(() => void (document.activeElement ?? document.body).dispatchEvent(event));
      return event;
    };
    // Outside an intro: left alone.
    expect(press("s").defaultPrevented).toBe(false);
    expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuenow")).toBe("30");
    // In the intro, after its 8 seconds, with the pill gone with the controls.
    reach(101);
    wait(9_000);
    expect(skip()).toBeNull();
    // A modified S is someone else's.
    expect(press("s", { ctrlKey: true }).defaultPrevented).toBe(false);
    const focused = screen.getByRole("slider", { name: "Seek" });
    act(() => focused.focus());
    expect(press("S").defaultPrevented).toBe(true);
    expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuenow")).toBe("190");
    expect(said()).toBe("Intro skipped");
    // The focus stays where it was: S is pressed from anywhere, an open panel among them.
    expect(document.activeElement).toBe(focused);
    // A key pressed, it counts against Still watching?
    wait(30_000);
    await act(async () => {});
    expect(
      sent
        .filter((s) => s.route === "POST /api/v1/playback/s1/report")
        .some((s) => (s.body as { touched?: boolean }).touched),
    ).toBe(true);
  });

  test("on a TV, after its 8 seconds, Up from Play reaches it by the seek bar, and OK skips", async () => {
    const { startTv, stopTv } = await import("../shell/tv");
    window.history.replaceState(null, "", "/?tv");
    startTv();
    // Laid out as a 1920×1080 screen draws them: Play under the seek bar, Skip intro above its right end.
    const places: [string, number, number, number, number][] = [
      [".p-bottom .p-play", 40, 960, 84, 84],
      [".p-bottom .p-bar", 40, 900, 1840, 24],
      [".p-skip-intro", 1700, 790, 180, 48],
    ];
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const [, left, top, width, height] = places.find(([at]) => this.matches(at)) ?? ["", 0, 0, 0, 0];
      return {
        left,
        top,
        width,
        height,
        right: left + width,
        bottom: top + height,
        x: left,
        y: top,
        toJSON: () => ({}),
      } as DOMRect;
    });
    const press = (key: string) =>
      act(
        () =>
          void document.activeElement!.dispatchEvent(
            new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
          ),
      );
    try {
      await playingFromStart();
      reach(101);
      wait(9_000);
      expect(document.activeElement).toBe(document.querySelector(".p-bottom .p-play"));
      expect(skip()).toBeNull();
      // Up shows the controls, Skip intro with them, and goes to the seek bar; Up again, to Skip intro.
      press("ArrowUp");
      expect(document.activeElement).toBe(document.querySelector(".p-bottom .p-bar"));
      press("ArrowUp");
      expect(document.activeElement).toBe(skip());
      // OK presses it.
      act(() => void fireEvent.click(document.activeElement!));
      expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuenow")).toBe("190");
      expect(said()).toBe("Intro skipped");
    } finally {
      stopTv();
      sessionStorage.clear();
      window.history.replaceState(null, "", "/");
    }
  });

  test("entering the intro again gives a fresh 8 seconds; a seek inside it doesn't", async () => {
    await playingFromStart();
    reach(101);
    wait(5_000);
    // A seek within the intro: the count goes on from when it was entered.
    reach(150);
    expect(skip()).not.toBeNull();
    wait(3_500);
    expect(idle()).toBe(true);
    expect(skip()).toBeNull();
    // Seeking out and back in: 8 seconds afresh, with the controls hidden.
    reach(300);
    reach(120);
    expect(skip()).not.toBeNull();
    wait(7_500);
    expect(skip()).not.toBeNull();
    wait(1_000);
    expect(skip()).toBeNull();
    // Back before it, and played up to it again: afresh too.
    reach(90);
    reach(100.5);
    expect(skip()).not.toBeNull();
    wait(8_500);
    expect(skip()).toBeNull();
  });
});

test("signing out stops what plays in the corner", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "POST /api/v1/auth/sign-out": () => ({ status: 204 }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  await user.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  await user.click(await screen.findByRole("button", { name: "User menu for Sam" }));
  await user.click(screen.getByRole("button", { name: "Sign out" }));
  await vi.waitFor(() => expect(at.current).toBe("/sign-in"));
  expect(screen.queryByLabelText("Video")).toBeNull();
  await vi.waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/playback/s1/report")?.body).toMatchObject({ state: "stopped" }),
  );
});

test("a switch of profile in another tab stops what plays here, and the player says it's idle (#221)", async () => {
  const sockets = remoteSockets();
  let who: unknown = me;
  const sent = signedIn({
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(sockets.length).toBe(1));
  const socket = sockets[0]!;
  socket.accept();
  socket.say({ type: "announced", id: "me-1", at_ms: 0 });
  await streaming();
  // Another tab switched the session to Kid: the socket says so.
  who = { ...me, profile: { id: "kid", name: "Kid", role: "member" } };
  socket.sent.length = 0;
  socket.say({ type: "profile", profile: "kid" });
  // This player is idle as the new profile, never playing Sam's title.
  await vi.waitFor(() =>
    expect(socket.sent.filter((m) => m.type === "state").at(-1)).toMatchObject({ state: { playing: "idle" } }),
  );
  await vi.waitFor(() => expect(screen.queryByLabelText("Video")).toBeNull());
  expect(sent.filter((s) => s.route === "GET /api/v1/me").length).toBeGreaterThan(1);
});

test("a switch made in another tab, found by asking who's signed in again, stops what plays here (#221)", async () => {
  let who: unknown = me;
  signedIn({
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
  const { client } = start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  who = { ...me, profile: { id: "kid", name: "Kid", role: "member" } };
  // The window's focus asks again, before the socket says anything.
  await act(async () => {
    await client.invalidateQueries({ queryKey: ["me"] });
  });
  await vi.waitFor(() => expect(screen.queryByLabelText("Video")).toBeNull());
});

test("the socket telling of a switch made here leaves what plays since alone (#221)", async () => {
  const sockets = remoteSockets();
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await vi.waitFor(() => expect(sockets.length).toBe(1));
  const socket = sockets[0]!;
  socket.accept();
  socket.say({ type: "announced", id: "me-1", at_ms: 0 });
  await streaming();
  const playing = video();
  // The same profile as shown (a switch this page made, taken up already): what plays goes on,
  // and the player says so again once that's known.
  socket.sent.length = 0;
  socket.say({ type: "profile", profile: "p" });
  await vi.waitFor(() => {
    const said = socket.sent.filter((m) => m.type === "state").at(-1);
    expect(said).toBeDefined();
    expect(said).not.toMatchObject({ state: { playing: "idle" } });
  });
  expect(video()).toBe(playing);
});

test("in StrictMode, as the dev server runs it, Play asks to play once (#415)", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  start("/play/w1", { strict: true, state: { title: "Heat", start_ms: 0 } });
  await streaming();
  expect(plays(sent)).toHaveLength(1);
  expect(screen.queryByText(/Playback stopped/)).toBeNull();
});

test("one event stream serves the player and the pages, kept as the player is left (#355)", async () => {
  const stream = events();
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  await vi.waitFor(() => expect(stream.opened.length).toBe(1));
  await user.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
  expect(at.current).toBe("/works/w1");
  await screen.findByRole("button", { name: "Open the player" });
  await user.click(screen.getByRole("button", { name: "Open the player" }));
  expect(at.current).toBe("/play/w1");
  // Never let go between them: nothing sent meanwhile is missed.
  expect(stream.opened.length).toBe(1);
  expect(stream.opened[0]!.readyState).toBe(1);
});

test("a converted stream says so until its first picture comes, and not while its play waits for a tap", async () => {
  const converted = { ...decision, method: "transcode", url: "/api/v1/streams/k3y/master.m3u8" };
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: converted }) });
  // Playing is asked for, and nothing has come yet.
  let paused = false;
  let readyState = 0;
  vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockImplementation(() => paused);
  vi.spyOn(HTMLMediaElement.prototype, "readyState", "get").mockImplementation(() => readyState);
  const pause = vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(await screen.findByText("Converting the video for this browser. This takes a few seconds.")).toBeTruthy();
  // Pausing still works meanwhile; nothing else does.
  // Its Back isn't focused, so Space pauses rather than going back.
  expect(document.activeElement).not.toBe(screen.getByRole("button", { name: /Cancel and go back/ }));
  await user.keyboard("k");
  expect(pause).toHaveBeenCalled();
  pause.mockClear();
  await user.keyboard(" ");
  expect(pause).toHaveBeenCalled();
  expect(screen.getByText(/Converting the video/)).toBeTruthy();
  await user.keyboard("l");
  expect(said()).toBe("");
  readyState = 2;
  act(() => void video().dispatchEvent(new Event("loadeddata")));
  expect(screen.queryByText(/Converting the video/)).toBeNull();
  // A seek or a stall later waits under the spinner, not the card.
  readyState = 1;
  act(() => void video().dispatchEvent(new Event("waiting")));
  expect(screen.queryByText(/Converting the video/)).toBeNull();
  cleanup();

  // Refused without a tap (an iPhone): the card goes, so Play can be pressed.
  paused = true;
  readyState = 0;
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: converted }) });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect((await screen.findAllByRole("button", { name: "Play" })).length).toBeGreaterThan(0);
  await screen.findByLabelText("Video");
  expect(screen.queryByText(/Converting the video/)).toBeNull();
});

test("a stream of the file's own video says it's getting ready until its first picture; a file played as it is doesn't", async () => {
  const remuxed = { ...decision, url: "/api/v1/streams/k3y/master.m3u8" };
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: remuxed }) });
  let readyState = 0;
  vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockImplementation(() => false);
  vi.spyOn(HTMLMediaElement.prototype, "readyState", "get").mockImplementation(() => readyState);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(await screen.findByText("Getting the video ready for this browser.")).toBeTruthy();
  readyState = 2;
  act(() => void video().dispatchEvent(new Event("loadeddata")));
  expect(screen.queryByText("Getting the video ready for this browser.")).toBeNull();
  cleanup();

  readyState = 0;
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await screen.findByLabelText("Video");
  expect(screen.queryByText("Getting the video ready for this browser.")).toBeNull();
  expect(screen.queryByText(/Starting/)).toBeNull();
});

test("the place offered is the one the server has now, not what a page had before", async () => {
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({
      status: 200,
      body: { ...heat, resume: { position_ms: 2_400_000, duration_ms: 6_000_000 } },
    }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // The work's page had it at 10:00, before it was watched to 40:00.
  client.setQueryData(["work", "w1"], { ...heat, resume: { position_ms: 600_000, duration_ms: 6_000_000 } });
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/play/w1"]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  expect(await screen.findByRole("button", { name: "Resume from 40:00" })).toBeTruthy();
  expect(plays(sent)).toHaveLength(0);
  cleanup();

  // Asking now fails: the old place isn't offered; the server's plays.
  const failing = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 500, body: { code: "internal", message: "Not now." } }),
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
  });
  const stale = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  stale.setQueryData(["work", "w1"], { ...heat, resume: { position_ms: 600_000, duration_ms: 6_000_000 } });
  render(
    <QueryClientProvider client={stale}>
      <MemoryRouter initialEntries={["/play/w1"]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  await vi.waitFor(() => expect(plays(failing)).toHaveLength(1));
  expect(plays(failing)[0]).toMatchObject({ start_ms: null });
  expect(screen.queryByRole("button", { name: /Resume from/ })).toBeNull();
});

test("left while it finds out whether to ask, the player goes to the corner, and plays there", async () => {
  // Without a place, from the start; with one, from it: there's nobody to ask.
  for (const [work, from] of [
    [heat, null],
    [{ ...heat, resume: { position_ms: 2_400_000, duration_ms: 6_000_000 } }, 2_400_000],
  ] as const) {
    let release = () => {};
    const sent = signedIn({
      "GET /api/v1/works/w1": () => ({ status: 200, body: work }),
      "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
      "POST /api/v1/play": () => ({ status: 200, body: direct }),
    });
    const served = globalThis.fetch;
    let gets = 0;
    vi.stubGlobal("fetch", async (request: Request) => {
      if (request.method === "GET" && new URL(request.url).pathname === "/api/v1/works/w1" && ++gets === 1) {
        await new Promise<void>((resolve) => (release = resolve));
      }
      return served(request);
    });
    const user = userEvent.setup();
    start("/play/w1");
    await screen.findByRole("button", { name: "Leave the player (it keeps playing)" });
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("button", { name: "Open the player" })).toBeTruthy();
    release();
    await vi.waitFor(() => expect(plays(sent)).toHaveLength(1));
    expect(plays(sent)[0]).toMatchObject({ start_ms: from });
    expect(screen.getByRole("button", { name: "Open the player" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Resume from/ })).toBeNull();
    act(() => closePlayer());
    cleanup();
  }
});

test("a length the server doesn't know doesn't send seeks to the start", async () => {
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: { ...direct, duration_ms: null } }) });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await streaming();
  await vi.waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe("Play"));
  await user.keyboard("l");
  expect(said()).toBe("2:15");
  // A tenth of the way of a length not known is nowhere.
  await user.keyboard("5");
  expect(said()).toBe("2:15");
});

test("a copy of several parts says which plays, until a stream of one takes over", async () => {
  const parts = [
    { url: "/api/v1/streams/k3y/part1.mkv", start_ms: 0, duration_ms: 3_000_000 },
    { url: "/api/v1/streams/k3y/part2.mkv", start_ms: 3_000_000, duration_ms: 3_000_000 },
  ];
  let n = 0;
  signedIn({
    "POST /api/v1/play": () => {
      n += 1;
      if (n === 1) return { status: 200, body: { ...direct, start_ms: 3_500_000, parts } };
      return {
        status: 200,
        body: { ...decision, session: "s2", method: "transcode", parts: [{ start_ms: 0, duration_ms: 6_000_000 }] },
      };
    },
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", resume: true } });
  expect(await screen.findByText("Part 2 of 2")).toBeTruthy();
  await pickQuality(user, /^4 Mbps 720p/);
  await takeOver();
  // The stream taking over says so once it's the one playing, a render after the other goes.
  await vi.waitFor(() => expect(screen.queryByText(/Part \d of/)).toBeNull());
});

test("of several parts joined into one stream, How it plays says what the one playing sends", async () => {
  asSafari();
  const converted = {
    segments: "ts",
    video: {
      codec: "h264",
      copied: false,
      width: 1280,
      height: 720,
      kbps: 4_000,
      dynamic_range: "sdr",
      tone_mapped: false,
    },
    audio: { codec: "aac", copied: false, channels: 2 },
  };
  const copied = {
    segments: "ts",
    video: { codec: "h264", copied: true, tone_mapped: false },
    audio: { codec: "aac", copied: false, channels: 2 },
  };
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 200,
      body: {
        ...decision,
        method: "audio",
        start_ms: 0,
        output: copied,
        parts: [
          { url: null, start_ms: 0, duration_ms: 3_000_000, output: copied },
          // Its copy fell back to converting.
          { url: null, start_ms: 3_000_000, duration_ms: 3_000_000, output: converted },
        ],
      },
    }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const element = await streaming();
  await userEvent.click(await screen.findByRole("button", { name: "How it plays: Direct Stream · Audio Transcoding" }));
  const panel = screen.getByRole("complementary", { name: "How it plays" });
  expect(within(panel).getByRole("row", { name: /^Video/ }).textContent).toMatch(/SDRDirect Stream$/);
  act(() => void element.dispatchEvent(new Event("playing")));
  // Into the second part: what that one sends.
  element.currentTime = 3_100;
  act(() => void element.dispatchEvent(new Event("timeupdate")));
  expect(within(panel).getByRole("row", { name: /^Video/ }).textContent).toMatch(/H\.264 · 720p · 4 Mbps$/);
  expect(screen.getByRole("button", { name: "How it plays: Video and Audio Transcoding" })).toBeTruthy();
  // And back in the first.
  element.currentTime = 10;
  act(() => void element.dispatchEvent(new Event("timeupdate")));
  expect(within(panel).getByRole("row", { name: /^Video/ }).textContent).toMatch(/SDRDirect Stream$/);
});

/** A file's own video and sound, as the server says them of a part. */
const file = (codec: string, height: number, audio: string, channels: number) => ({
  container: "mkv",
  kbps: 8_000,
  video: { codec, width: (height * 16) / 9, height, dynamic_range: "sdr", dv_profile: null },
  audio: { codec: audio, channels, language: "eng" },
});

test("of several parts, How it plays' In is the file of the one playing, joined or played one after the other", async () => {
  const sources = [
    file("h264", 1080, "ac3", 6),
    file("hevc", 2160, "mp3", 2),
    { ...file("h264", 480, "", 0), audio: null },
  ];
  for (const joined of [true, false]) {
    asSafari("ac-3");
    const parts = sources.map((source, i) => ({
      url: joined ? null : `/api/v1/streams/k3y/part${i + 1}.mkv`,
      start_ms: i * 3_000_000,
      duration_ms: 3_000_000,
      source,
    }));
    signedIn({
      "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
      "POST /api/v1/play": () => ({ status: 200, body: { ...(joined ? decision : direct), start_ms: 0, parts } }),
    });
    start("/play/w1", { state: { title: "Heat", resume: true } });
    const element = await streaming();
    await userEvent.click(await screen.findByRole("button", { name: /^How it plays/ }));
    const panel = screen.getByRole("complementary", { name: "How it plays" });
    const into = (row: RegExp) => within(panel).getByRole("row", { name: row }).querySelector("td")!.textContent;
    await vi.waitFor(() => expect(into(/^Audio/)).toBe("English 5.1"));
    expect(into(/^Video/)).toBe("1920×1080 · SDR");
    act(() => void element.dispatchEvent(new Event("playing")));
    if (joined) element.currentTime = 3_100;
    act(() => void element.dispatchEvent(new Event(joined ? "timeupdate" : "ended")));
    await vi.waitFor(() => expect(into(/^Video/)).toBe("3840×2160 · SDR"));
    expect(into(/^Audio/)).toBe("English Stereo");
    // One without sound says none, not the first's.
    if (joined) element.currentTime = 6_100;
    act(() => void element.dispatchEvent(new Event(joined ? "timeupdate" : "ended")));
    await vi.waitFor(() => expect(into(/^Audio/)).toBe("—"));
    act(() => closePlayer());
    cleanup();
  }
});

/** What the browser has read of `element`'s stream, from its start to `end`, in seconds. */
function readTo(element: HTMLVideoElement, end: number) {
  Object.defineProperty(element, "buffered", {
    configurable: true,
    value: { length: 1, start: () => 0, end: () => end },
  });
}

/** What two parts joined into one stream send, half an hour each. */
const joinedParts = (...codecs: { video: string; audio: string }[]) =>
  codecs.map(({ video, audio }, i) => ({
    url: null,
    start_ms: i * 1_800_000,
    duration_ms: 1_800_000,
    output: {
      segments: "fmp4",
      video: { codec: video, copied: true, tone_mapped: false },
      audio: { codec: audio, copied: true, channels: 2 },
    },
  }));

type Takes = { profile: { audio_decode: string[]; video: { codec: string }[] } };

test("a codec refused in the next part, read while this one plays, is the one left out", async () => {
  asSafari("ac-3", "flac");
  const parts = joinedParts({ video: "h264", audio: "aac" }, { video: "hevc", audio: "flac" });
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 200,
      body: { ...decision, session: `s${++n}`, start_ms: 0, output: parts[0]!.output, parts },
    }),
  });
  const takes = () => {
    const { profile } = plays(sent).at(-1) as Takes;
    return [profile.audio_decode.includes("flac"), profile.video.some((v) => v.codec === "hevc")];
  };
  start("/play/w1", { state: { title: "Heat", resume: true } });
  let element = await streaming();
  expect(takes()).toEqual([true, true]);
  // Playing the first, with the second still far off: neither codec was read, so nothing's left out.
  element.dispatchEvent(new Event("playing"));
  readTo(element, 60);
  decodeError(element);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(takes()).toEqual([true, true]);
  // Read up to the join: what failed is the second's sound, then its video.
  const says = "CHUNK_DEMUXER_ERROR_APPEND_FAILED";
  for (const left of [
    [false, true],
    [true, false],
  ]) {
    element = await streaming(element);
    element.currentTime = 1_790;
    element.dispatchEvent(new Event("playing"));
    readTo(element, 1_800);
    decodeError(element, says);
    await vi.waitFor(() => expect(takes()).toEqual(left));
    // From where it was, not from the join.
    expect(plays(sent).at(-1)).toMatchObject({ start_ms: 1_790_000 });
  }
  // Left out already, the same failures again count until the player says so.
  for (let i = 0; i < 4 && !screen.queryByText(/The stream keeps failing/); i += 1) {
    element = await streaming(element);
    readTo(element, 1_800);
    decodeError(element, says);
    await act(async () => {});
  }
  expect(screen.getByText(/The stream keeps failing/)).toBeTruthy();
});

test("sound the part playing sends too isn't guessed at, and a guess at the next part's holds until it's reached", async () => {
  asSafari("ac-3", "flac");
  const saysNo = "CHUNK_DEMUXER_ERROR_APPEND_FAILED";
  for (const [first, left] of [
    // Part one plays FLAC, so it's the video.
    ["flac", ["flac"]],
    // It might be the FLAC; played on, but not as far as part two, that isn't known yet.
    ["aac", ["flac"]],
  ] as const) {
    const parts = joinedParts({ video: "h264", audio: first }, { video: "hevc", audio: "flac" });
    let n = 0;
    const sent = signedIn({
      "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
      "POST /api/v1/play": () => ({
        status: 200,
        body: { ...decision, session: `s${++n}`, start_ms: 0, output: parts[0]!.output, parts },
      }),
    });
    start("/play/w1", { state: { title: "Heat", resume: true } });
    let element: HTMLVideoElement | null = null;
    const hevc = () => (plays(sent).at(-1) as Takes).profile.video.some((v) => v.codec === "hevc");
    for (let tries = 0; tries < 3 && (n === 0 || hevc()); tries += 1) {
      element = await streaming(element);
      element.dispatchEvent(new Event("playing"));
      element.currentTime = 40;
      element.dispatchEvent(new Event("timeupdate"));
      readTo(element, 1_800);
      const asked = plays(sent).length;
      decodeError(element, saysNo);
      await vi.waitFor(() => expect(plays(sent)).toHaveLength(asked + 1));
    }
    expect(hevc()).toBe(false);
    expect((plays(sent).at(-1) as Takes).profile.audio_decode).toEqual(expect.arrayContaining([...left]));
    expect(plays(sent)).toHaveLength(first === "flac" ? 2 : 3);
    act(() => closePlayer());
    cleanup();
  }
});

test("a guess at the next part's sound holds once that part has played without it", async () => {
  asSafari("flac");
  const parts = joinedParts(
    { video: "h264", audio: "aac" },
    { video: "h264", audio: "flac" },
    { video: "hevc", audio: "aac" },
  );
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 200,
      body: { ...decision, session: `s${++n}`, start_ms: 0, output: parts[0]!.output, parts },
    }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const flac = () => (plays(sent).at(-1) as Takes).profile.audio_decode.includes("flac");
  let element = await streaming();
  element.dispatchEvent(new Event("playing"));
  readTo(element, 1_800);
  decodeError(element);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect(flac()).toBe(false);
  // Played on through the first part and well into the second, then the third's video is refused.
  element = await streaming(element);
  element.dispatchEvent(new Event("playing"));
  for (const at of [40, 1_840, 3_590]) {
    element.currentTime = at;
    element.dispatchEvent(new Event("timeupdate"));
  }
  readTo(element, 3_600);
  decodeError(element);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect((plays(sent)[2] as Takes).profile.video.map((v) => v.codec)).toEqual(["h264"]);
  expect(flac()).toBe(false);
});

test("after a seek, what had loaded since still says the next part was read", async () => {
  asSafari();
  const parts = joinedParts({ video: "h264", audio: "aac" }, { video: "hevc", audio: "aac" });
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, start_ms: 0, output: parts[0]!.output, parts } }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const element = await streaming();
  element.dispatchEvent(new Event("playing"));
  element.currentTime = 1_700;
  element.dispatchEvent(new Event("seeking"));
  readTo(element, 1_800);
  element.dispatchEvent(new Event("progress"));
  // The error leaves the browser saying nothing of what it had.
  Object.defineProperty(element, "buffered", { configurable: true, value: { length: 0 } });
  decodeError(element);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect((plays(sent)[1] as Takes).profile.video.map((v) => v.codec)).toEqual(["h264"]);
});

test("under hls.js, what's refused is the part's whose segment it was adding", async () => {
  claims(['video/mp4; codecs="avc1', 'video/mp4; codecs="hvc1', 'audio/mp4; codecs="mp4a']);
  const parts = joinedParts({ video: "h264", audio: "aac" }, { video: "hevc", audio: "aac" });
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...decision, start_ms: 0, output: parts[0]!.output, parts } }),
  });
  hlsErrors.length = 0;
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await vi.waitFor(() => expect(hlsErrors.length).toBeGreaterThan(0));
  Object.defineProperty(video(), "error", { configurable: true, value: { code: 3, message: "" } });
  act(() =>
    hlsErrors.at(-1)!("hlsError", {
      fatal: true,
      details: "bufferAppendError",
      sourceBufferName: "audiovideo",
      frag: { start: 1_800 },
    }),
  );
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  expect((plays(sent)[1] as Takes).profile.video.map((v) => v.codec)).toEqual(["h264"]);
});

test("of files played one after the other, a codec refused is the one playing's", async () => {
  claims([
    'video/mp4; codecs="avc1',
    'audio/mp4; codecs="mp4a',
    'audio/mp4; codecs="ac-3"',
    'audio/mp4; codecs="flac"',
  ]);
  const parts = [file("h264", 1080, "ac3", 6), file("h264", 1080, "flac", 2)].map((source, i) => ({
    url: `/api/v1/streams/k3y/part${i + 1}.mkv`,
    start_ms: i * 3_000_000,
    duration_ms: 3_000_000,
    source,
  }));
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({ status: 200, body: { ...direct, start_ms: 3_500_000, parts } }),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const element = await streaming();
  expect(await screen.findByText("Part 2 of 2")).toBeTruthy();
  decodeError(element);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
  const { audio_decode } = (plays(sent)[1] as Takes).profile;
  expect(audio_decode).toContain("ac3");
  expect(audio_decode).not.toContain("flac");
});

test("audio picked whose stream didn't get ready is asked for again, and kept once it plays", async () => {
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": (body) => {
      n += 1;
      const audio = (body as { audio: number | null }).audio ?? 1;
      return { status: 200, body: { ...direct, session: `s${n}`, audio } };
    },
    "POST /api/v1/playback/s3/report": () => ({ status: 200, body: {} }),
  });
  const user = userEvent.setup();
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  await user.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  await user.click(await screen.findByRole("radio", { name: "English Stereo · Commentary" }));
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  // The stream beside fails: it's asked for again, outright.
  const beside = [...document.querySelectorAll("video")].find((v) => v.getAttribute("aria-hidden") === "true")!;
  beside.dispatchEvent(new Event("error"));
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(3));
  expect(plays(sent)[2]).toMatchObject({ audio: 2, keep_previous: false });
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(1));
  await user.keyboard("{Escape}");
  await pickQuality(user, /^4 Mbps 720p/);
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(4));
  expect(plays(sent)[3]).toMatchObject({ quality: "4m", audio: 2 });
});

test("the menus wait while a change is asked for, and say only what was done", async () => {
  let release = () => {};
  const sent = signedIn({
    "POST /api/v1/play": () => ({ status: 200, body: { ...direct, subtitle_tracks: subtitleTracks } }),
  });
  const served = globalThis.fetch;
  let n = 0;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.method === "POST" && new URL(request.url).pathname === "/api/v1/play" && ++n === 2) {
      await new Promise<void>((resolve) => (release = resolve));
    }
    return served(request);
  });
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await pickQuality(user, /^4 Mbps 720p/);
  // Asked, not yet answered: the choices wait.
  expect((screen.getByRole("radio", { name: /^2 Mbps/ }) as HTMLInputElement).disabled).toBe(true);
  await user.keyboard("c");
  expect(said()).not.toMatch(/Subtitles/);
  release();
  await vi.waitFor(() => expect(plays(sent)).toHaveLength(2));
});

test("the same work opened again plays on, unless something else was chosen", () => {
  const { result } = renderHook(() => usePlaying());
  const first = { title: "Heat", start_ms: 0 };
  act(() => openPlayer("w1", first));
  let key = result.current?.key;
  // The same opening again (an effect run twice), Resume, or the corner's button: it plays on.
  act(() => openPlayer("w1", first));
  act(() => openPlayer("w1", { title: "Heat", resume: true }));
  act(() => openPlayer("w1", { title: "Heat" }));
  expect(result.current?.key).toBe(key);
  // The copy it was opened with, picked again: it plays on.
  act(() => openPlayer("w1", { title: "Heat", start_ms: 0, copy: "c2" }));
  const second = result.current?.key;
  act(() => openPlayer("w1", { title: "Heat", resume: true, copy: "c2" }));
  expect(result.current?.key).toBe(second);
  key = second;
  // Tracks changed in the player since: the opening's own are now other.
  act(() => openPlayer("w1", { title: "Heat", start_ms: 0, audio: 2 }));
  key = result.current!.key;
  act(() => notePlaying("w1", { copy: "c2", audio: 1, subtitles: null }));
  act(() => openPlayer("w1", { title: "Heat", resume: true, audio: 1 }));
  expect(result.current?.key).toBe(key);
  act(() => openPlayer("w1", { title: "Heat", resume: true, audio: 2 }));
  expect(result.current?.key).not.toBe(key);
  key = result.current!.key;
  // Other audio, or from the start: afresh.
  act(() => openPlayer("w1", { title: "Heat", resume: true, audio: 3 }));
  expect(result.current?.key).not.toBe(key);
  act(() => closePlayer());
  expect(result.current).toBeNull();
});

test("a list that starts with the title playing plays it on, unless it ended or other tracks were chosen", () => {
  const { result } = renderHook(() => usePlaying());
  act(() => openPlayer("w1", { title: "Heat", start_ms: 0 }));
  const key = result.current?.key;
  const shuffled = { title: "Heat", start_ms: 0, then: ["w2"] };
  noteSession("s1");
  act(() => openPlayer("w1", shuffled));
  expect(result.current).toMatchObject({ key, list: shuffled });
  // The same opening again (an effect run twice) is the same list.
  const listed = result.current;
  act(() => openPlayer("w1", shuffled));
  expect(result.current).toBe(listed);
  // In another order than its own, with nothing after it: what followed goes all the same.
  act(() => openPlayer("w1", { title: "Heat", resume: true, then: [] }));
  expect(result.current).toMatchObject({ key, list: { then: [] } });
  act(() => openPlayer("w1", { ...shuffled, audio: 2 }));
  expect(result.current?.key).not.toBe(key);
  const again = result.current?.key;
  // Played to its end: it plays again.
  forgetSession("s1");
  act(() => openPlayer("w1", { ...shuffled }));
  expect(result.current?.key).not.toBe(again);
  act(() => closePlayer());
});

test("a list started with the title playing plays it if it's paused, and says why its rest couldn't follow", async () => {
  const sent = signedIn({
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "POST /api/v1/playback/s1/queue": () => ({
      status: 429,
      body: { code: "too_many_requests", message: "Too many changes at once." },
    }),
  });
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  start("/play/w1");
  await streaming();
  play.mockClear();
  act(() => openPlayer("w1", { title: "Heat", start_ms: 0, then: ["w2"] }));
  expect(play.mock.contexts).toEqual([video()]);
  expect(await screen.findByText("Too many changes at once.")).toBeTruthy();
  expect(plays(sent)).toHaveLength(1);
});

test("a list started while the title playing changes stream follows the stream that takes over", async () => {
  let n = 0;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => {
      n += 1;
      return { status: 200, body: { ...direct, session: `s${n}` } };
    },
  });
  const added = () => sent.filter((s) => /^POST .*\/queue$/.test(s.route));
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await pickQuality(user, /^4 Mbps 720p/);
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  await act(async () => openPlayer("w1", { title: "Heat", start_ms: 0, then: ["w2"] }));
  // The queue is the new stream's already: the old one's would be refused.
  expect(added()).toHaveLength(0);
  await takeOver();
  await vi.waitFor(() =>
    expect(added()).toEqual([
      expect.objectContaining({ route: "POST /api/v1/playback/s2/queue", body: { works: ["w2"], at: "then" } }),
    ]),
  );
  expect(plays(sent)).toHaveLength(2);
});

// An administrator is refused with 403, whether or not there's such a session.
test.each([
  ["before the new stream takes over", 404],
  ["just as it does", 404],
  ["once it has", 404],
  ["once it has", 403],
])("a list sent just as the stream changes is taken by the new one: refused %s, with %i", async (refused, status) => {
  let n = 0;
  let refuse = () => {};
  const gone = new Promise<void>((done) => (refuse = done));
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => {
      n += 1;
      return { status: 200, body: { ...direct, session: `s${n}` } };
    },
    // On its way as the new stream is asked for, which has the queue by the time it's there.
    "POST /api/v1/playback/s1/queue": async () => {
      await gone;
      return { status, body: { code: status === 404 ? "not_found" : "forbidden", message: "Refused there." } };
    },
    "POST /api/v1/playback/s2/queue": () => ({ status: 200, body: {} }),
  });
  const added = () => sent.filter((s) => /^POST .*\/queue$/.test(s.route));
  const user = userEvent.setup();
  start("/play/w1");
  await streaming();
  await act(async () => openPlayer("w1", { title: "Heat", start_ms: 0, then: ["w2"] }));
  await vi.waitFor(() => expect(added()).toHaveLength(1));
  await pickQuality(user, /^4 Mbps 720p/);
  await vi.waitFor(() => expect(document.querySelectorAll("video").length).toBe(2));
  if (refused === "once it has") await takeOver();
  await act(async () => {
    // Ready, but drawn only once this is over, with the refusal read.
    if (refused === "just as it does") {
      const beside = [...document.querySelectorAll("video")].find((v) => v.getAttribute("aria-hidden") === "true")!;
      beside.dispatchEvent(new Event("canplay"));
    }
    refuse();
    await new Promise((read) => setTimeout(read));
  });
  if (refused === "before the new stream takes over") {
    expect(added(), "it waits for the new stream").toHaveLength(1);
    await takeOver();
  }
  await vi.waitFor(() =>
    expect(added().map((s) => [s.route, s.body])).toEqual([
      ["POST /api/v1/playback/s1/queue", { works: ["w2"], at: "then" }],
      ["POST /api/v1/playback/s2/queue", { works: ["w2"], at: "then" }],
    ]),
  );
  expect(screen.queryByText("Refused there.")).toBeNull();
  expect(plays(sent)).toHaveLength(2);
});

test("a hidden work's player link answers Nothing here, without its title, and goes Home", async () => {
  // The profile doesn't see it: the server answers as for one that doesn't exist.
  signedIn({}, { ...me, profile: { ...me.profile, role: "member" } });
  const user = userEvent.setup();
  start("/play/hidden");
  const card = await screen.findByRole("alert");
  expect(within(card).getByRole("heading", { name: "Nothing here" })).toBeTruthy();
  expect(within(card).getByText("This address doesn't lead to anything in your libraries.")).toBeTruthy();
  // Neutral, not a failure.
  expect(card.querySelector(".p-error-mark.is-trouble")).toBeTruthy();
  expect(within(card).queryByRole("button", { name: "Try again" })).toBeNull();
  await user.click(within(card).getByRole("link", { name: "Go to Home" }));
  expect(at.current).toBe("/");
  await vi.waitFor(() => expect(document.querySelector("section.player")).toBeNull());
});

test("an unavailable work's card is neutral, with the offline icon, and tells a watcher who can bring it back", async () => {
  const routes = {
    "GET /api/v1/works/w1": () => ({ status: 200, body: heat }),
    "POST /api/v1/play": () => ({
      status: 503,
      body: { code: "unavailable", message: "This can't play now.", details: { why: "offline" } },
    }),
  };
  signedIn(routes, { ...me, profile: { ...me.profile, role: "member" } });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const card = await screen.findByRole("alert");
  expect(within(card).getByRole("heading", { name: "Heat is unavailable" })).toBeTruthy();
  expect(within(card).getByText(/the person who runs this server can bring it back/)).toBeTruthy();
  expect(card.querySelector(".p-error-mark.is-trouble")).toBeTruthy();
  cleanup();

  // Named, where the server says who runs it.
  signedIn(routes, { ...me, profile: { ...me.profile, role: "member" }, server: { owner: "Simon" } });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  expect(
    within(await screen.findByRole("alert")).getByText(/: Simon, who runs this server, can bring it back\.$/),
  ).toBeTruthy();
  cleanup();

  // An administrator is the one who can: not told to ask.
  signedIn(routes);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  const own = await screen.findByRole("alert");
  expect(within(own).queryByText(/who runs this server/)).toBeNull();
});

test("a cached work gone since shows Nothing here once it's read again, not the server's words first (#192)", async () => {
  let reads = 0;
  let asked = 0;
  let release = () => {};
  const held = new Promise<void>((done) => (release = done));
  signedIn({
    "GET /api/v1/works/w1": () =>
      reads++ === 0
        ? { status: 200, body: heat }
        : { status: 404, body: { code: "not_found", message: "There's nothing here." } },
    "POST /api/v1/play": () => ({ status: 404, body: { code: "not_found", message: "That copy is gone." } }),
  });
  // The work read again as the player opens comes after the stream's answer.
  const answer = globalThis.fetch;
  let refused = false;
  vi.stubGlobal("fetch", async (request: Request) => {
    const { pathname } = new URL(request.url);
    if (pathname === "/api/v1/works/w1" && asked++ > 0) await held;
    const response = await answer(request);
    if (pathname === "/api/v1/play") {
      const text = response.text.bind(response);
      response.text = () => text().finally(() => (refused = true));
    }
    return response;
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "Play" }));
  await vi.waitFor(() => expect(document.querySelector("section.player")).toBeTruthy());
  // The stream has answered; the work hasn't yet.
  await vi.waitFor(() => expect(asked).toBe(2));
  await vi.waitFor(() => expect(refused, "the player has read the stream's answer").toBe(true));
  // What it does with it is done before a timer set now, and drawn by `act`.
  await act(() => new Promise((heard) => setTimeout(heard, 0)));
  expect(screen.queryByText("That copy is gone.")).toBeNull();
  release();
  const card = await screen.findByRole("alert");
  expect(within(card).getByRole("heading", { name: "Nothing here" })).toBeTruthy();
  expect(screen.queryByText("That copy is gone.")).toBeNull();
});

test("a play an administrator stopped says who stopped it, and their message", async () => {
  signedIn({
    "POST /api/v1/play": () => ({ status: 200, body: direct }),
    "POST /api/v1/playback/s1/report": () => ({
      status: 410,
      body: { code: "gone", message: "Sam stopped this.", details: { stopped_by: "Sam", message: "Time for bed." } },
    }),
  });
  start("/play/w1");
  await streaming();
  video().dispatchEvent(new Event("playing"));
  expect(await screen.findByRole("heading", { name: "Sam stopped this" })).toBeTruthy();
  expect(document.querySelector(".p-card-message")?.textContent).toBe("“Time for bed.”");
});

test("a stop the event stream says ends the play at once", async () => {
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: direct }) });
  start("/play/w1");
  await streaming();
  act(() => {
    globalThis.dispatchEvent(
      new CustomEvent(STOPPED_EVENT, { detail: { session: "s1", by: "Jordan", message: null } }),
    );
  });
  expect(await screen.findByRole("heading", { name: "Jordan stopped this" })).toBeTruthy();
  expect(screen.getByText("You can play it again from where it stopped.")).toBeTruthy();
});

const previews = {
  width: 320,
  height: 134,
  interval_ms: 10_000,
  columns: 10,
  rows: 10,
  count: 200,
  sheets: ["/api/v1/streams/k3y/previews/0.jpg?v=1", "/api/v1/streams/k3y/previews/1.jpg?v=1"],
};

test("a time's seek preview is its thumbnail's column and row in the sheet it's on", () => {
  const at = spriteFrom(previews)!;
  // 0 s: the first sheet's corner; 1,234 s: thumbnail 123, the second sheet's 23rd.
  expect(at(0)).toEqual({ url: previews.sheets[0], column: 0, row: 0, columns: 10, rows: 10, ratio: 320 / 134 });
  expect(at(1_234_000)).toMatchObject({ url: previews.sheets[1], column: 3, row: 2 });
  // Past the last thumbnail, the last; and a sheet the answer doesn't list, none.
  expect(at(99_000_000)).toMatchObject({ url: previews.sheets[1], column: 9, row: 9 });
  expect(spriteFrom({ ...previews, count: 300 })!(2_500_000)).toBeNull();
  expect(spriteFrom(null)).toBeNull();
  expect(spriteFrom({ ...previews, sheets: [] })).toBeNull();
});

test("a chapter only numbered isn't named by the file", () => {
  expect(namedChapter("Chapter 6")).toBeNull();
  expect(namedChapter("12")).toBeNull();
  expect(namedChapter("The heist")).toBe("The heist");
});

// A film's timeline: an intro inside a named chapter, a numbered chapter,
// and the credits starting with their own chapter.
const film = markersFrom(
  [
    { kind: "intro", start_ms: 120_000, end_ms: 200_000 },
    { kind: "credits", start_ms: 5_400_000, end_ms: 6_000_000 },
  ],
  [
    { start_ms: 0, name: "The Heist" },
    { start_ms: 1_000_000, name: "Chapter 2" },
    { start_ms: 3_000_000, name: "The Getaway" },
    { start_ms: 5_400_000, name: "End Credits" },
  ],
  6_000_000,
  null,
  (n) => `Chapter ${n}`,
);

test("what's at a time: the intro or credits, then the chapter by its name or its place", () => {
  const named = (name: string, place: number) => ({ name, place });
  const placed = (place: number) => ({ name: null, place });
  expect(placeAt(film, 60_000)).toEqual({ marker: null, chapter: named("The Heist", 1) });
  // Numbered by the file ("Chapter 2", or " 07 " there instead): by its place.
  expect(placeAt(film, 1_500_000)).toEqual({ marker: null, chapter: placed(2) });
  const odd = { ...film, chapters: film.chapters.map((c, i) => (i === 1 ? { ...c, name: " 07 " } : c)) };
  expect(placeAt(odd, 1_500_000)).toEqual({ marker: null, chapter: placed(2) });
  expect(placeAt(film, 3_500_000)).toEqual({ marker: null, chapter: named("The Getaway", 3) });
  // In the intro, a chapter the file names that began well before it shows beside it.
  expect(placeAt(film, 150_000)).toEqual({ marker: "intro", chapter: named("The Heist", 1) });
  // In the credits, their own chapter (starting with them) doesn't repeat them.
  expect(placeAt(film, 5_500_000)).toEqual({ marker: "credits", chapter: null });
  // Nor one named for them, a little off the marker (set by the owner, or Plex's).
  const off = { ...film, credits: [{ start_ms: 5_300_000, end_ms: 6_000_000 }] };
  expect(placeAt(off, 5_500_000)).toEqual({ marker: "credits", chapter: null });
  // The very end is in credits that run to it.
  expect(placeAt(film, 6_000_000, 6_000_000)).toEqual({ marker: "credits", chapter: null });
  // A numbered chapter never joins a marker.
  const numbered = { ...film, intros: [{ start_ms: 1_200_000, end_ms: 1_300_000 }] };
  expect(placeAt(numbered, 1_250_000)).toEqual({ marker: "intro", chapter: null });
  // No chapters: no chapter. One chapter only numbered: no "Chapter 1".
  expect(placeAt({ ...film, chapters: [] }, 60_000)).toEqual({ marker: null, chapter: null });
  const one = markersFrom([], [{ start_ms: 0, name: "" }], 6_000_000, null, (n) => `Chapter ${n}`);
  expect(placeAt(one, 60_000)).toEqual({ marker: null, chapter: null });
  expect(placeAt({ ...one, chapters: [{ start_ms: 0, name: "Chapter 1" }] }, 60_000).chapter).toBeNull();
  // One chapter the file names keeps its name, trimmed.
  const single = markersFrom([], [{ start_ms: 0, name: " Feature " }], 6_000_000, null);
  expect(placeAt(single, 60_000)).toEqual({ marker: null, chapter: named("Feature", 1) });
});

function bar(markers: Markers = NO_MARKERS) {
  const onSeek = vi.fn();
  render(
    <SeekBar
      time={60_000}
      length={6_000_000}
      loadedTo={null}
      markers={markers}
      seekable
      onSeek={onSeek}
      onDragging={() => {}}
    />,
  );
  const slider = screen.getByRole("slider", { name: "Seek" });
  vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({
    left: 0,
    width: 1000,
    top: 0,
    height: 32,
    right: 1000,
    bottom: 32,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  });
  slider.setPointerCapture = () => undefined;
  const pointer = (type: string, clientX: number, pointerType = "mouse") =>
    act(() => void slider.dispatchEvent(new PointerEvent(type, { bubbles: true, clientX, pointerId: 1, pointerType })));
  return { slider, pointer, onSeek };
}
const preview = () => screen.queryByTestId("seek-preview");

test("the seek preview shows the sheet's picture over the pointer, with the time, and a hairline where it is", () => {
  const { slider, pointer } = bar({ ...NO_MARKERS, preview: spriteFrom(previews) });
  pointer("pointermove", 500);
  const shown = preview()!;
  expect(shown.getAttribute("aria-hidden")).toBe("true");
  expect(shown.querySelector("strong")?.textContent).toBe("50:00");
  const art = shown.querySelector<HTMLElement>(".p-preview-art")!;
  // 3,000 s is thumbnail 300: the second sheet's 100th, its last.
  expect(art.style.backgroundImage).toBe(`url("${previews.sheets[1]}")`);
  expect(art.style.backgroundSize).toBe("1000% 1000%");
  expect(art.style.backgroundPosition).toBe("100% 100%");
  expect(art.style.aspectRatio).toMatch(new RegExp(`^${320 / 134}`));
  expect(slider.className).toContain("hovering");
  expect(slider.style.getPropertyValue("--hover")).toBe("50%");
});

test("the seek preview names what's under the pointer: the intro, the credits, or the chapter", () => {
  const { pointer } = bar(film);
  const name = () => preview()?.querySelector("small")?.textContent ?? null;
  // 6,000 s across 1,000 px: 6 s a pixel.
  pointer("pointermove", 10);
  expect(name()).toBe("The Heist");
  pointer("pointermove", 25);
  expect(name()).toBe("Intro · The Heist");
  pointer("pointermove", 250);
  expect(name()).toBe("Chapter 2");
  pointer("pointermove", 600);
  expect(name()).toBe("The Getaway");
  pointer("pointermove", 950);
  expect(name()).toBe("Credits");
  // No chapters and no markers: the time alone.
  cleanup();
  bar().pointer("pointermove", 500);
  expect(preview()?.querySelector("small")).toBeNull();
});

test("the seek bar draws the intro and the credits as ranges of their own", () => {
  bar(film);
  const intro = document.querySelector<HTMLElement>(".p-range:not(.p-range-credits)")!;
  const credits = document.querySelector<HTMLElement>(".p-range-credits")!;
  expect(intro.style.left).toBe("2%");
  expect(parseFloat(intro.style.width)).toBeCloseTo(1.333, 2);
  expect(credits.style.left).toBe("90%");
  expect(parseFloat(credits.style.width)).toBeCloseTo(10, 5);
  expect(document.querySelectorAll(".p-range")).toHaveLength(2);
});

test("the seek bar's value text says what's there, as the preview does", () => {
  const at = (time: number, markers: Markers) => {
    cleanup();
    render(
      <SeekBar
        time={time}
        length={6_000_000}
        loadedTo={null}
        markers={markers}
        seekable
        onSeek={() => {}}
        onDragging={() => {}}
      />,
    );
    return screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuetext");
  };
  expect(at(150_000, film)).toBe("2 minutes 30 seconds of 1 hour 40 minutes, Intro, The Heist");
  expect(at(5_500_000, film)).toBe("1 hour 31 minutes 40 seconds of 1 hour 40 minutes, Credits");
  expect(at(1_500_000, film)).toBe("25 minutes of 1 hour 40 minutes, Chapter 2");
  expect(at(3_500_000, film)).toBe("58 minutes 20 seconds of 1 hour 40 minutes, The Getaway");
  expect(at(60_000, NO_MARKERS)).toBe("1 minute of 1 hour 40 minutes");
});

test("before previews are made the preview is the time alone: no empty box", () => {
  const { pointer } = bar();
  pointer("pointermove", 250);
  expect(preview()?.querySelector("strong")?.textContent).toBe("25:00");
  expect(preview()?.querySelector(".p-preview-art")).toBeNull();
});

test("a finger shows the preview only while it drags, never on a tap; the keyboard shows it over the thumb", async () => {
  const { slider, pointer, onSeek } = bar({ ...NO_MARKERS, preview: spriteFrom(previews) });
  pointer("pointerdown", 400, "touch");
  expect(preview()).toBeNull();
  pointer("pointerup", 400, "touch");
  expect(onSeek).toHaveBeenLastCalledWith(2_400_000);
  // Tapped, the bar has focus, and still no preview.
  expect(preview()).toBeNull();
  pointer("pointerdown", 400, "touch");
  pointer("pointermove", 600, "touch");
  expect(preview()?.querySelector("strong")?.textContent).toBe("1:00:00");
  pointer("pointerup", 600, "touch");
  expect(preview()).toBeNull();
  // The keyboard (or a TV's remote): over the thumb, without the hairline.
  act(() => slider.blur());
  await userEvent.tab();
  expect(document.activeElement).toBe(slider);
  expect(preview()?.querySelector("strong")?.textContent).toBe("1:00");
  expect(slider.className).not.toContain("hovering");
});

test("seek previews made while it plays come on the event stream, and the seek bar shows them unannounced", async () => {
  const stream = events();
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: { ...direct, previews: null } }) });
  start("/play/w1");
  await streaming();
  const seek = screen.getByRole("slider", { name: "Seek" });
  vi.spyOn(seek, "getBoundingClientRect").mockReturnValue({
    left: 0,
    width: 1000,
    top: 0,
    height: 32,
    right: 1000,
    bottom: 32,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  });
  const hover = () =>
    act(
      () =>
        void seek.dispatchEvent(
          new PointerEvent("pointermove", { bubbles: true, clientX: 500, pointerId: 1, pointerType: "mouse" }),
        ),
    );
  hover();
  expect(preview()?.querySelector(".p-preview-art")).toBeNull();
  // Another session's previews aren't this one's.
  stream.send("previews_ready", { session: "s9", previews });
  hover();
  expect(preview()?.querySelector(".p-preview-art")).toBeNull();
  stream.send("previews_ready", { session: "s1", previews });
  hover();
  expect(preview()?.querySelector<HTMLElement>(".p-preview-art")?.style.backgroundImage).toBe(
    `url("${previews.sheets[1]}")`,
  );
  expect(said()).not.toMatch(/preview/i);
});

test("previews in the play answer show from the start", async () => {
  signedIn({ "POST /api/v1/play": () => ({ status: 200, body: { ...direct, previews } }) });
  start("/play/w1");
  await streaming();
  const seek = screen.getByRole("slider", { name: "Seek" });
  vi.spyOn(seek, "getBoundingClientRect").mockReturnValue({
    left: 0,
    width: 1000,
    top: 0,
    height: 32,
    right: 1000,
    bottom: 32,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  });
  act(
    () =>
      void seek.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 10, pointerId: 1, pointerType: "mouse" }),
      ),
  );
  expect(preview()?.querySelector<HTMLElement>(".p-preview-art")?.style.backgroundImage).toBe(
    `url("${previews.sheets[0]}")`,
  );
});

test("a click on a bar that can't seek shows no preview over the thumb", () => {
  render(
    <SeekBar
      time={60_000}
      length={6_000_000}
      loadedTo={null}
      markers={NO_MARKERS}
      seekable={false}
      onSeek={() => {}}
      onDragging={() => {}}
    />,
  );
  const slider = screen.getByRole("slider", { name: "Seek" });
  act(() => {
    slider.dispatchEvent(
      new PointerEvent("pointerdown", { bubbles: true, clientX: 10, pointerId: 1, pointerType: "mouse" }),
    );
    slider.focus();
  });
  expect(screen.queryByTestId("seek-preview")).toBeNull();
});
