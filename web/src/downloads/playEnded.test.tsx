// A play that ends has this device check in (specs/web.md#offline-downloads):
// the downloads kept here then start, with Bosh out of reach, where the
// server says since.
import { act, cleanup, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pages } from "../ahead";
import { deviceId } from "../profile";
import { STOPPED_EVENT } from "../shell/events";
import { noteListening, streaming, takeOver, video } from "../player/testing";
import { at, serve, start, type Handler, noFacts } from "../testing";
import { checkIn, forgetCollecting, leaveHere, playEnded, startCollecting } from "./collector";
import { sha256 } from "./chunks";
import { forgetStored, keptDownload, storeKept, stored } from "./testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.player();

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual()));
vi.mock("./background", () => ({
  FILED: "bosh-download-filed",
  handOver: async () => false,
  inBackground: async () => false,
  stopBackground: async () => undefined,
}));
// A browser that keeps downloads: the shell collects.
vi.mock("./device", async (actual) => ({
  ...(await actual<typeof import("./device")>()),
  keepsNone: () => false,
  useKeeps: () => ({ keeps: true, why: null }),
}));

const me = {
  account: { id: "a", name: "Sam" },
  profile: { id: "p", name: "Sam", role: "owner", main: true, downloads: true },
  server: { owner: "Sam" },
} as unknown as Parameters<typeof startCollecting>[0];

const HERE = `/api/v1/devices/${deviceId()}`;
const CHECK_IN = `GET ${HERE}/downloads`;

const film = {
  id: "w9",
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
  copies: [{ id: "c9", available: true, audio: 1, audio_tracks: [], subtitle_tracks: [], subtitles: null }],
  ...noFacts,
};
const stream = (session: string) => ({
  session,
  copy: "c9",
  method: "direct",
  url: "/api/v1/streams/k3y/file.mp4",
  seekable: true,
  start_ms: 0,
  duration_ms: 6_000_000,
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
});

/** Whether the server makes an old rewatch of the place in the download: once the play's stop is in. */
let old = false;
const listed = (more: object = {}) => ({
  id: "d1",
  work: "w1",
  copy: "c1",
  title: "Episode 2",
  device: deviceId(),
  size: "720p",
  state: "on_device",
  removing: false,
  asked: 1,
  ...more,
});
const viewing = () => ({ resume_ms: 200_000, watched: true, watched_from_ms: null, begins_in_turn: old });
const checkedIn = (...downloads: object[]) => ({
  status: 200,
  body: { downloads, others: [], play_until: null, offline_days: null, remove_watched: false },
});

const serveAll = (more: Record<string, Handler> = {}) => {
  let sessions = 0;
  const stop: Handler = (body) => {
    if ((body as { state: string }).state === "stopped") old = true;
    return { status: 200, body: {} };
  };
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/works/w9": () => ({ status: 200, body: film }),
    "POST /api/v1/play": () => ({ status: 200, body: stream(`s${++sessions}`) }),
    ...Object.fromEntries([1, 2, 3, 4, 5, 6].map((n) => [`POST /api/v1/playback/s${n}/report`, stop])),
    [`PUT ${HERE}`]: () => ({ status: 200, body: {} }),
    [CHECK_IN]: () => checkedIn({ download: listed(), action: "keep", viewing: viewing() }),
    ...more,
  });
};

let stop = () => {};
beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("bosh.device", HERE.split("/").pop()!);
  old = false;
  noteListening();
  storeKept(keptDownload({ watched: true, resumeMs: 200_000 }));
});
afterEach(() => {
  stop();
  cleanup();
  forgetCollecting();
  forgetStored();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

type Sent = ReturnType<typeof serve>;
const checkIns = (sent: Sent) => sent.filter((s) => s.route === CHECK_IN).length;

/** The film in the full player, opened at its address: no page behind it has checked in. */
async function playing(sent: Sent) {
  start("/play/w9", { state: { title: "Heat", start_ms: 0 } });
  await streaming();
  expect(checkIns(sent)).toBe(0);
}
const heard = () => vi.waitFor(() => expect(stored.kept.get("d1")?.oldRewatch).toBe(true));

describe("a stream that ends", () => {
  it("has the device check in once as it plays to its end, the player still open, and collects nothing there", async () => {
    const file = { url: "/key/file", bytes: 1, chunk_bytes: 1, chunks: ["00"], subtitles: [], key_expires: 1 };
    const sent = serveAll({
      [CHECK_IN]: () =>
        checkedIn(
          { download: listed({ id: "d2", work: "w2", state: "ready" }), action: "collect", file },
          { download: listed(), action: "keep", viewing: viewing() },
        ),
    });
    await playing(sent);
    act(() => void video().dispatchEvent(new Event("ended")));
    await heard();
    await screen.findByText(/^The end|Play again/);
    expect(at.current).toBe("/play/w9");
    expect(checkIns(sent)).toBe(1);
    expect([...stored.kept.keys()]).toEqual(["d1"]);
  });

  it("has it check in as it's closed in the corner, once the page behind has checked in", async () => {
    const sent = serveAll();
    await playing(sent);
    await userEvent.click(screen.getByRole("button", { name: "Leave the player (it keeps playing)" }));
    await vi.waitFor(() => expect(stored.kept.get("d1")?.oldRewatch).toBe(false));
    const before = checkIns(sent);
    await userEvent.click(await screen.findByRole("button", { name: "Stop and close the player" }));
    await heard();
    expect(checkIns(sent)).toBe(before + 1);
  });

  it("has it check in where the server ended it", async () => {
    const sent = serveAll();
    await playing(sent);
    old = true;
    act(() => {
      globalThis.dispatchEvent(
        new CustomEvent(STOPPED_EVENT, { detail: { session: "s1", by: "Alex", message: null } }),
      );
    });
    await heard();
  });

  it("has it check in once it fails for good, not at each try", async () => {
    const sent = serveAll();
    await playing(sent);
    old = true;
    let failed = null as HTMLVideoElement | null;
    while (!screen.queryByText(/keeps failing/)) {
      const now = await streaming(failed);
      Object.defineProperty(now, "error", { configurable: true, value: { code: 2, message: "network" } });
      failed = now;
      const plays = sent.filter((s) => s.route === "POST /api/v1/play").length;
      act(() => void now.dispatchEvent(new Event("error")));
      await vi.waitFor(() =>
        expect(
          !!screen.queryByText(/keeps failing/) || sent.filter((s) => s.route === "POST /api/v1/play").length > plays,
        ).toBe(true),
      );
    }
    await heard();
    expect(checkIns(sent)).toBe(1);
  });

  it("has it check in where another can't be had in its place", async () => {
    let refused = false;
    const sent = serveAll({
      "POST /api/v1/play": () =>
        refused
          ? { status: 404, body: { code: "not_found", message: "There's nothing here." } }
          : { status: 200, body: stream("s1") },
    });
    await playing(sent);
    old = refused = true;
    const now = video();
    Object.defineProperty(now, "error", { configurable: true, value: { code: 2, message: "network" } });
    act(() => void now.dispatchEvent(new Event("error")));
    await heard();
    expect(checkIns(sent)).toBe(1);
  });

  it("doesn't as another stream takes over from it", async () => {
    const sent = serveAll();
    await playing(sent);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /^Settings:/ }));
    await user.click(await screen.findByRole("button", { name: /^Quality/ }));
    await user.click(await screen.findByRole("radio", { name: /720p/ }));
    await takeOver();
    await vi.waitFor(() => expect(old).toBe(true));
    // The one that took over, ended: heard of once.
    act(() => void video().dispatchEvent(new Event("ended")));
    await heard();
    expect(checkIns(sent)).toBe(1);
  });
});

const as = (id: string) => ({ ...me, profile: { ...me.profile, id } });
describe("a play's end", () => {
  it("asks nothing for another profile, nor where nothing is kept here", async () => {
    const sent = serveAll();
    stop = startCollecting(me);
    await vi.waitFor(() => expect(checkIns(sent)).toBe(1));
    await checkIn();
    const before = sent.length;
    await playEnded(as("p2"));
    await playEnded(undefined);
    forgetStored();
    await playEnded(as("p"));
    expect(sent).toHaveLength(before);
  });

  it("asks nothing while the account signs out here, whose downloads all go", async () => {
    const sent = serveAll();
    let ended: Promise<void> | undefined;
    await leaveHere("a", async () => {
      ended = playEnded(as("p"));
      await ended;
    });
    expect(checkIns(sent)).toBe(0);
    expect(stored.kept.size).toBe(0);
    // Signing out failed: heard of again.
    storeKept(keptDownload());
    await expect(leaveHere("a", () => Promise.reject(new Error("offline")))).rejects.toThrow("offline");
    await playEnded(as("p"));
    expect(checkIns(sent)).toBe(1);
  });

  it("fails nothing with Bosh out of reach", async () => {
    const sent = serveAll();
    stop = startCollecting(me);
    await vi.waitFor(() => expect(checkIns(sent)).toBe(1));
    await checkIn();
    vi.stubGlobal("fetch", async () => Promise.reject(new TypeError("offline")));
    await expect(playEnded(as("p"))).resolves.toBeUndefined();
    expect(stored.kept.get("d1")?.resumeMs).toBe(200_000);
  });

  it("is checked in between a file's chunks, the file then going on where it was", async () => {
    const bytes = new Uint8Array([1, 2, 3, 4, 5, 6]);
    const chunks = await Promise.all([0, 2, 4].map((n) => sha256(bytes.slice(n, n + 2))));
    const file = {
      url: "/key/file",
      bytes: 6,
      chunk_bytes: 2,
      chunks,
      subtitles: [],
      key_expires: Date.now() + 1e6,
    };
    const about = { duration_ms: 6_000, show: null, picture: null, show_poster: null };
    let state = "ready";
    const sent = serveAll({
      [CHECK_IN]: () =>
        checkedIn(
          { download: listed(), action: "keep", viewing: viewing() },
          state === "on_device"
            ? { download: listed({ id: "d2", work: "w2", state }), action: "keep" }
            : { download: listed({ id: "d2", work: "w2", state }), action: "collect", file, about },
        ),
      [`PUT ${HERE}/downloads/d2`]: (body) => {
        state = (body as { state: string }).state;
        return { status: 204 };
      },
    });
    const served = globalThis.fetch;
    const ranges: string[] = [];
    // The play ends while the first chunk is on its way.
    let ending: Promise<void> | undefined;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      if (input !== file.url) return served(input, init);
      const range = new Headers(init?.headers).get("Range")!;
      ranges.push(`${range} after ${checkIns(sent)}`);
      if (!ending) {
        old = true;
        ending = playEnded(as("p"));
        await vi.waitFor(() => expect(stored.kept.has("d2")).toBe(true));
        await Promise.resolve();
      }
      const [from, to] = range.slice(6).split("-").map(Number) as [number, number];
      return new Response(bytes.slice(from, to + 1), { status: 206 });
    });
    stop = startCollecting(me);
    await vi.waitFor(() => expect(stored.kept.get("d2")?.state).toBe("on_device"));
    await ending;
    expect(stored.kept.get("d1")?.oldRewatch).toBe(true);
    // No chunk twice: the rest came after the check-in for the play's end.
    expect(ranges).toEqual(["bytes=0-1 after 1", "bytes=2-3 after 2", "bytes=4-5 after 2"]);
  });
});
