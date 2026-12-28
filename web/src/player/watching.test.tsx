// The player as it's watched: its controls hiding, a seek before the video
// is read, someone there said to the server, a stream's code not coming,
// and the small player's Play.
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { held } from "../forms/testing";
import * as format from "../format";
import * as subtitles from "../subtitles";
import { inOtherWords, me, serve, start, type Answer, type Route } from "../testing";
import * as code from "./notLoaded";
import { closePlayer } from "./store";
import { noteListening, streaming, takeOver, video } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

// Its code comes only while it `loads`: else importing it fails, as a browser's import does.
const hls = {
  loads: true,
  importing: vi.fn<() => Promise<void>>(),
  opened: [] as string[],
  startLoad: vi.fn(),
  main: { state: "FRAG_LOADING", frag: { start: 132, duration: 4, sn: 33, loader: {} } },
};

// Each test needs a fresh import, even if a previous one loaded the player successfully.
beforeEach(() => {
  localStorage.clear();
  noteListening();
  Object.assign(hls, { loads: true, opened: [] });
  hls.importing.mockReset();
  hls.startLoad.mockClear();
  hls.main.state = "FRAG_LOADING";
  hls.main.frag.start = 132;
  vi.doMock("hls.js", async () => {
    await hls.importing();
    if (!hls.loads) throw new TypeError("Failed to fetch dynamically imported module");
    return {
      default: class {
        static Events = { ERROR: "hlsError" };
        hasEnoughToStart = true;
        config = { maxFragLookUpTolerance: 0.25 };
        inFlightFragments = { main: hls.main };
        startLoad = hls.startLoad;
        on() {}
        loadSource(url: string) {
          hls.opened.push(url);
        }
        attachMedia() {}
        destroy() {}
      },
    };
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const direct = {
  session: "s1",
  copy: "c1",
  method: "direct",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 0,
  duration_ms: 6_000_007,
  audio: 1,
  quality: {
    chosen: "auto",
    playing: "original",
    offered: [{ id: "4m", kbps: 4_000, lines: 720 }],
    server_choice: "original",
  },
  adaptive: false,
  original_only: false,
  reasons: [],
  subtitles: null,
  subtitle_tracks: [],
  parts: [],
};
const stream = { ...direct, method: "remux", url: "/api/v1/streams/k3y/index.m3u8", start_ms: 125_000 };

type Report = { position_ms: number; state: string; touched?: boolean };

/** A signed-in server that plays `decision`, and what it was sent. */
function plays(decision: unknown, routes: Record<string, Route> = {}) {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "0.1.0" } }),
    "POST /api/v1/play": () => ({ status: 200, body: decision }),
    "POST /api/v1/playback/s1/report": () => ({ status: 200, body: {} }),
    "POST /api/v1/playback/s2/report": () => ({ status: 200, body: {} }),
    ...routes,
  });
  const bodies = (route: string) => sent.filter((s) => s.route === route).map((s) => s.body);
  return {
    asked: () => bodies("POST /api/v1/play") as Record<string, unknown>[],
    reports: () => bodies("POST /api/v1/playback/s1/report") as Report[],
  };
}

const leave = () => fireEvent.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
const player = () => document.querySelector(".player")!;

describe("the controls hide 3 seconds after they're last needed", () => {
  const idle = () => player().classList.contains("p-idle");
  const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms));

  /** Playing, with the controls' wait on the fake clock. */
  async function playing(routes: Record<string, Route> = {}) {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "performance"] });
    // A video plays unless it was let go.
    vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockImplementation(function (this: HTMLMediaElement) {
      return !this.isConnected;
    });
    const sent = plays(direct, routes);
    start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
    await streaming();
    act(() => void video().dispatchEvent(new Event("playing")));
    return sent;
  }

  test("after a change of quality made in the panel, once it's closed", async () => {
    let session = 0;
    await playing({ "POST /api/v1/play": () => ({ status: 200, body: { ...direct, session: `s${++session}` } }) });
    fireEvent.click(screen.getByRole("button", { name: "Settings: quality, speed and details" }));
    fireEvent.click(await vi.waitFor(() => screen.getByRole("button", { name: /^Quality/ })));
    fireEvent.click(screen.getByRole("radio", { name: /720p/ }));
    await takeOver();
    // Open, the panel keeps them, however long.
    wait(10_000);
    expect(idle()).toBe(false);
    fireEvent.keyDown(document.body, { key: "Escape" });
    if (screen.queryByRole("dialog", { name: "Settings" })) fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Settings" })).toBeNull();
    wait(2_900);
    expect(idle()).toBe(false);
    wait(200);
    expect(idle()).toBe(true);
  });

  test("on coming back from the small player, left by its button", async () => {
    await playing();
    fireEvent.pointerEnter(document.querySelector(".p-top")!);
    leave();
    // The bar went from under the pointer: no pointerleave comes.
    fireEvent.click(await vi.waitFor(() => screen.getByRole("button", { name: "Open the player" })));
    expect(player().classList.contains("mini")).toBe(false);
    wait(2_900);
    expect(idle()).toBe(false);
    wait(200);
    expect(idle()).toBe(true);
  });

  test("not while they're pointed at, or it's paused", async () => {
    await playing();
    const bar = document.querySelector(".p-bottom")!;
    fireEvent.pointerEnter(bar);
    wait(10_000);
    expect(idle()).toBe(false);
    fireEvent.pointerLeave(bar);
    wait(3_100);
    expect(idle()).toBe(true);
    vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockReturnValue(true);
    act(() => void video().dispatchEvent(new Event("pause")));
    wait(10_000);
    expect(idle()).toBe(false);
  });
});

test("starting and seeking reuse track labels until the words or tracks change", async () => {
  const audio = vi.spyOn(format, "audioLabel");
  const text = vi.spyOn(subtitles, "subtitleLabel");
  const counts = () => [audio.mock.calls.length, text.mock.calls.length];
  const track = { id: 1, language: "eng", channels: 2, label_marks: [] };
  const work = { title: "Heat", copies: [{ id: "c1", audio_tracks: [track] }] };
  const captions = { id: 2, language: "eng", codec: "subrip", label_marks: ["hearing_impaired"] };
  const sent = plays(
    { ...direct, subtitle_tracks: [captions] },
    {
      "GET /api/v1/works/w1": () => ({ status: 200, body: work }),
    },
  );
  const { client } = start("/play/w1");
  const film = await streaming();
  Object.defineProperty(film, "readyState", { value: HTMLMediaElement.HAVE_CURRENT_DATA });
  fireEvent.loadedData(film);
  fireEvent.canPlay(film);
  fireEvent.playing(film);
  expect(counts()).toEqual([1, 1]);
  fireEvent.keyDown(document.body, { key: "1" });
  fireEvent.seeking(film);
  fireEvent.seeked(film);
  await waitFor(() => expect(sent.reports().at(-1)?.position_ms).toBe(600_001));
  expect(counts()).toEqual([1, 1]);
  expect(sent.asked()).toHaveLength(1);

  fireEvent.click(screen.getByRole("button", { name: "Audio and subtitles" }));
  expect(screen.getByRole("radio", { name: "English Stereo" })).toBeTruthy();
  expect(screen.getByRole("radio", { name: "English · SDH" })).toBeTruthy();
  await inOtherWords("common", "subtitles.sdh", "Captions", () => {
    expect(screen.getByRole("radio", { name: "English · Captions" })).toBeTruthy();
  });
  act(() => {
    client.setQueryData(["work", "w1"], {
      ...work,
      copies: [{ id: "c1", audio_tracks: [{ ...track, language: "fre" }] }],
    });
  });
  expect(await screen.findByRole("radio", { name: "French Stereo" })).toBeTruthy();
});

test("direct resume keeps the opening frame out of view until the initial seek finishes", async () => {
  const sent = plays({ ...direct, start_ms: 68_000 });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const film = await streaming();
  const seeking = vi.spyOn(film, "seeking", "get").mockReturnValue(true);
  expect(film.style.opacity).toBe("");
  fireEvent.loadedMetadata(film);
  expect(film.currentTime).toBe(68);
  expect(film.style.opacity).toBe("0");
  fireEvent.pause(film);
  await waitFor(() => expect(sent.reports()[0]).toMatchObject({ state: "paused", position_ms: 68_000 }));
  seeking.mockReturnValue(false);
  fireEvent.seeked(film);
  expect(film.style.opacity).toBe("");
  // A later seek keeps the picture that's already playing.
  seeking.mockReturnValue(true);
  fireEvent.seeking(film);
  expect(film.style.opacity).toBe("");
});

test("a resume into a second file seeks within that file, and a new part clears the wait", async () => {
  const parts = [0, 60_000].map((start_ms) => ({ start_ms, duration_ms: 60_000, url: `/part${start_ms}.mp4` }));
  plays({ ...direct, parts, start_ms: 68_000 });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const film = await streaming();
  vi.spyOn(film, "seeking", "get").mockReturnValue(true);
  fireEvent.loadedMetadata(film);
  expect(film.currentTime).toBe(8);
  expect(film.style.opacity).toBe("0");
  fireEvent.keyDown(document.body, { key: "0" });
  expect(film.src).toMatch(/part0\.mp4$/);
  expect(film.style.opacity).toBe("");
});

test("a seek made before the video is read is reported in whole milliseconds", async () => {
  const sent = plays(direct);
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  // A tenth of a length that doesn't divide by ten.
  fireEvent.keyDown(document.body, { key: "1" });
  video().dispatchEvent(new Event("pause"));
  await vi.waitFor(() => expect(sent.reports()).toHaveLength(1));
  expect(sent.reports()[0]!.position_ms).toBe(600_001);
});

test.each([
  ["refused", (): Promise<Answer> => Promise.resolve({ status: 503, body: { code: "busy", message: "Not now." } })],
  ["lost on the way", (): Promise<Answer> => Promise.reject(new TypeError("Failed to fetch"))],
])("a key pressed is said again after a report %s, and once only", async (_, fails) => {
  let answers = false;
  const sent = plays(direct, {
    "POST /api/v1/playback/s1/report": () => (answers ? Promise.resolve({ status: 200, body: {} }) : fails()),
  });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  const report = async (n: number) => {
    await act(async () => void video().dispatchEvent(new Event("playing")));
    await vi.waitFor(() => expect(sent.reports()).toHaveLength(n));
    // Its answer is heard before the next.
    await act(() => new Promise((done) => setTimeout(done, 0)));
  };
  fireEvent.keyDown(document.body, { key: "m" });
  await report(1);
  answers = true;
  await report(2);
  await report(3);
  expect(sent.reports().map((r) => r.touched)).toEqual([true, true, undefined]);
});

const playlist = () => document.head.querySelector<HTMLLinkElement>('link[rel="preload"][href$=".m3u8"]');

test.each([
  { adaptive: false, close: false },
  { adaptive: false, close: true },
  { adaptive: false, close: true, fails: true },
  { adaptive: true, close: false },
])(
  "only a single rendition preloads its playlist ($adaptive, close early $close) %#",
  async ({ adaptive, close, fails }) => {
    const probe = vi.spyOn(code, "whyNotLoaded");
    hls.loads = !fails;
    let release!: () => void;
    hls.importing.mockReturnValueOnce(new Promise<void>((resolve) => (release = resolve)));
    onTestFinished(release);
    const sent = plays({ ...stream, adaptive });
    start("/play/w1", { state: { title: "Heat", resume: true } });
    const url = new URL(stream.url, location.origin).href;
    await waitFor(() => expect(hls.importing).toHaveBeenCalledOnce());
    if (adaptive) expect(playlist()).toBeNull();
    else {
      expect(playlist()?.href).toBe(url);
      expect(playlist()?.as).toBe("fetch");
      expect(playlist()?.crossOrigin).toBe("");
    }
    expect(hls.opened).toEqual([]);
    if (close) {
      act(() => closePlayer());
      expect(playlist()).toBeNull();
      await waitFor(() =>
        expect(sent.reports().at(-1)).toMatchObject({ state: "stopped", position_ms: stream.start_ms }),
      );
    }
    release();
    await vi.dynamicImportSettled();
    expect(hls.opened).toEqual(close ? [] : [url]);
    expect(probe).not.toHaveBeenCalled();
    expect(playlist()).toBeNull();
  },
);

test("a stream whose code doesn't come says so, and Try again fetches it again and plays from the same place", async () => {
  hls.loads = false;
  let reached = false;
  const sent = plays(stream, {
    "GET /api/v1/server": () =>
      reached
        ? Promise.resolve({ status: 200, body: { version: "0.1.0" } })
        : Promise.reject(new TypeError("Failed to fetch")),
  });
  start("/play/w1", { state: { title: "Heat", resume: true } });
  const why = (says: RegExp) =>
    waitFor(() => {
      const card = screen.getByRole("alert");
      expect(playlist()).toBeNull();
      expect(within(card).getByRole("heading", { name: "This can't play now" })).toBeTruthy();
      expect(within(card).getByText(says)).toBeTruthy();
    });
  const tryAgain = () => userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await why(/^Can't reach the server\./);
  // It isn't tried again by itself.
  expect(sent.asked()).toHaveLength(1);
  reached = true;
  await tryAgain();
  await why(/^Part of the player couldn't load\./);
  hls.loads = true;
  await tryAgain();
  await waitFor(() => expect(hls.opened).toHaveLength(1));
  expect(sent.asked()).toHaveLength(3);
  expect(sent.asked()[2]).toMatchObject({ work: "w1", start_ms: 125_000 });
  expect(screen.queryByRole("alert")).toBeNull();
});

test("the small player's Play says it does nothing until the server answers", async () => {
  const asked = held();
  plays(direct, { "POST /api/v1/play": asked.route });
  start("/play/w1", { state: { title: "Heat", start_ms: 0 } });
  await screen.findByRole("heading", { name: "Starting Heat" });
  leave();
  const play = await screen.findByRole("button", { name: "Play" });
  expect(play.getAttribute("aria-disabled")).toBe("true");
  await asked.answer({ status: 200, body: direct });
  await waitFor(() => expect(play.getAttribute("aria-disabled")).toBeNull());
});

async function bufferedStream(decision: typeof stream, ranges: [number, number][]) {
  const sent = plays(decision);
  start("/play/w1", { state: { title: "Heat", resume: true } });
  await waitFor(() => expect(hls.opened).toHaveLength(1));
  const film = video();
  Object.defineProperties(film, {
    readyState: { value: HTMLMediaElement.HAVE_ENOUGH_DATA },
    buffered: {
      value: { length: ranges.length, start: (i: number) => ranges[i]![0], end: (i: number) => ranges[i]![1] },
    },
  });
  film.currentTime = 125;
  fireEvent.loadedData(film);
  fireEvent.playing(film);
  return { film, sent };
}

test.each([false, true])(
  "a backward seek skips a later download only in a single rendition (adaptive %s)",
  async (adaptive) => {
    const { film, sent } = await bufferedStream({ ...stream, adaptive }, [[112, 132]]);
    const seek = (key: string) => {
      fireEvent.keyDown(document.body, { key });
      fireEvent.seeking(film);
      fireEvent.seeked(film);
    };
    seek("j");
    expect(film.currentTime).toBe(115);
    expect(hls.startLoad).not.toHaveBeenCalled();
    seek("j");
    expect(film.currentTime).toBe(105);
    if (adaptive) expect(hls.startLoad).not.toHaveBeenCalled();
    else expect(hls.startLoad).toHaveBeenCalledExactlyOnceWith(105, true);
    await waitFor(() => expect(sent.reports().at(-1)?.position_ms).toBe(105_000));

    // Within the segment lookup tolerance, the request may already be the right one.
    hls.main.frag.start = 95.1;
    seek("j");
    expect(film.currentTime).toBe(95);
    hls.main.frag.start = 132;
    seek("l");
    hls.main.state = "FRAG_LOADING_WAITING_RETRY";
    seek("j");
    expect(hls.startLoad).toHaveBeenCalledTimes(adaptive ? 0 : 1);
    expect(sent.asked()).toHaveLength(1);
  },
);

test.each([
  { end: 118.5, loading: 132, method: "remux", adaptive: false, restart: true },
  { end: 119, loading: 132, method: "remux", adaptive: false, restart: false },
  { end: 118.5, loading: 118.6, method: "remux", adaptive: false, restart: false },
  { end: 118.5, loading: 132, method: "audio", adaptive: false, restart: false },
  { end: 118.5, loading: 132, method: "transcode", adaptive: true, restart: false },
])(
  "seeking back to a short buffered range only redirects a remux past a gap ($method, end $end, loading $loading)",
  async ({ end, loading, method, adaptive, restart }) => {
    const { film } = await bufferedStream({ ...stream, method, adaptive }, [
      [112, end],
      [124, 132],
    ]);
    hls.main.frag.start = loading;
    fireEvent.keyDown(document.body, { key: "j" });
    expect(film.currentTime).toBe(115);
    if (restart) expect(hls.startLoad).toHaveBeenCalledExactlyOnceWith(115, true);
    else expect(hls.startLoad).not.toHaveBeenCalled();
  },
);
