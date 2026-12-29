import { renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forgetTakenUp, isDropped, onSwitchedElsewhere, PROFILE, SWITCHED, takeUp } from "../askedAs";
import { serve } from "../testing";
import type { Here } from "./collector";
import type { Download } from "./data";
import type { Kept } from "./kept";
import { forgetStored, keptDownload, stored as store } from "./testing";

// What this device keeps, in memory (testing.ts).
vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));
vi.mock("./background", () => ({
  FILED: "bosh-download-filed",
  handOver: async () => handedOver(),
  inBackground: async () => false,
  stopBackground: async (id: string) => void stopped.push(id),
}));
/** What handing a file to the browser comes to, and the downloads it was told to stop fetching. */
let handedOver = async () => false;
const stopped: string[] = [];

const { collectChunks, Gone, Mismatch, sha256, span } = await import("./chunks");
const {
  checkIn,
  forgetCollecting,
  leaveHere,
  readHere,
  removeHere,
  signedInHere,
  startCollecting,
  TELL_AGAIN_MS,
  useHere,
} = await import("./collector");
const { burnsIn, estimate, forHere, likeMade, seen, sizesFor, sizeWords, spokenAs, suggest } = await import("./data");
const { locked } = await import("./kept");
const { playableHere } = await import("../downloads/OfflinePlayer");
const { lastHere, noteLastHere } = await import("./device");
const { deviceId } = await import("../profile");

const DAY = 86_400_000;

const kept = (over: Partial<Kept> = {}): Kept =>
  keptDownload({
    account: "a1",
    profile: "p1",
    title: "Tenet",
    bytes: 10,
    chunkBytes: 4,
    chunks: [],
    have: 0,
    ...over,
  });

function download(over: Partial<Download> = {}): Download {
  return {
    id: "d1",
    work: "w1",
    title: "Tenet",
    copy: "c1",
    device: deviceId(),
    size: "720p",
    state: "queued",
    progress: null,
    bytes: null,
    error: null,
    removing: false,
    asked: 1,
    ready: null,
    collected: null,
    ...over,
  };
}

const nothingHere: Here = {
  kept: [],
  all: [],
  byProfile: new Map(),
  room: new Map(),
  collecting: null,
  free: null,
  used: 0,
  persisted: null,
  read: true,
  profile: "p1",
};

beforeEach(() => {
  forgetStored();
  forgetCollecting();
  noteLastHere(null);
  handedOver = async () => false;
  stopped.length = 0;
});
afterEach(() => vi.unstubAllGlobals());

describe("sizes", () => {
  it("are estimated from the ladder's bitrates and the length", () => {
    // 720p: 4,000 kbit/s and its sound's 192, for an hour.
    expect(estimate("720p", 3_600_000)).toBe(1_886_400_000);
  });

  it("are said by their lines, the original by its copy's picture", () => {
    expect(sizeWords("original", "1080p")).toBe("Original · 1080p");
    expect(sizeWords("original")).toBe("Original");
    expect(sizeWords("720p", "1080p")).toBe("720p");
    // A season's rest, as large a millisecond as what's made; unsaid before any is.
    expect(likeMade(2_000, 1_000, 3_000)).toBe(6_000);
    expect(likeMade(0, 0, 3_000)).toBeNull();
  });

  it("have subtitles burned in as the server says", () => {
    const copy = {
      download_usual: [
        { audio: null, subtitles: { language: null, forced: false, burned: true } },
        { audio: "ja", subtitles: { language: "en", forced: false, burned: false } },
      ],
      download_subtitles: [
        { language: "en", burned: false },
        { language: "fre", burned: true },
      ],
    };
    // The usual ones, none, text, and pictures.
    const burned = [null, "", "en", "fre"].map((language) => burnsIn(copy, language, null));
    expect(burned).toEqual([true, false, false, true]);
    // The usual ones are those over the audio asked for: none over one the server says nothing of.
    expect(["ja", "de"].map((audio) => burnsIn(copy, null, audio))).toEqual([false, false]);
    // One picked of another copy is this one's of its language, however each file codes it.
    expect(spokenAs("fr", copy.download_subtitles)).toBe("fre");
    expect(spokenAs("de", copy.download_subtitles)).toBeNull();
    // A dub of one region isn't another's, where the copy has both.
    const dubs = [{ language: "pt" }, { language: "pt-BR" }];
    expect(["pt-BR", "pt", "por"].map((language) => spokenAs(language, dubs))).toEqual(["pt-BR", "pt", "pt"]);
  });

  it("are never bigger than the copy", () => {
    expect(sizesFor(1280, 720)).toEqual(["720p", "540p", "360p"]);
    expect(sizesFor(1920, 800)).toEqual(["1080p", "720p", "540p", "360p"]);
    expect(sizesFor(320, 240)).toEqual(["360p"]);
    expect(sizesFor(null, null)).toEqual(["1080p", "720p", "540p", "360p"]);
  });

  it("suggest the largest this screen shows smoothly, a step smaller when few would fit", () => {
    const offered = sizesFor(1920, 1080);
    const smooth = new Set(["720p", "540p", "360p"] as const);
    expect(suggest({ offered, screen: 2560, smooth: null, free: null, durationMs: 0 })).toBe("1080p");
    expect(suggest({ offered, screen: 2560, smooth, free: null, durationMs: 0 })).toBe("720p");
    expect(suggest({ offered, screen: 800, smooth: null, free: null, durationMs: 0 })).toBe("720p");
    const hour = 3_600_000;
    expect(suggest({ offered, screen: 2560, smooth: null, free: estimate("1080p", hour) * 4, durationMs: hour })).toBe(
      "720p",
    );
    expect(suggest({ offered, screen: null, smooth: null, free: null, durationMs: 0, name: "iPhone · Bosh app" })).toBe(
      "720p",
    );
    expect(suggest({ offered, screen: null, smooth: null, free: null, durationMs: 0, name: "Mac · Chrome" })).toBe(
      "1080p",
    );
  });
});

describe("a download as this device sees it", () => {
  it("is this device's when it's for it", () => {
    expect(forHere(download({ device: "me" }), "me")).toBe(true);
    expect(forHere(download({ device: "other" }), "me")).toBe(false);
  });

  it("reads its own collecting and room beside the server's state", () => {
    const part = kept({ state: "collecting", have: 1, chunks: ["a", "b", "c", "d"] });
    const here = { ...nothingHere, kept: [part], all: [part] };
    expect(seen(download({ state: "converting", progress: 0.42 }), here).shown).toBe("converting");
    expect(seen(download({ state: "converting", progress: 0.42 }), here).pct).toBe(42);
    expect(seen(download({ state: "ready" }), here)).toMatchObject({ shown: "collecting", pct: 25, mine: true });
    expect(seen(download({ state: "ready" }), { ...here, room: new Map([["d1", 99]]) })).toMatchObject({
      shown: "room",
      needs: 99,
    });
    // Another device's, ready: waiting for that device to open Bosh; downloading there, as far as the server says.
    expect(seen(download({ state: "ready", device: "other" }), here).shown).toBe("ready");
    expect(
      seen(download({ state: "collecting", device: "other", bytes: 400, fetched_bytes: 100 }), here),
    ).toMatchObject({
      shown: "collecting",
      pct: 25,
      mine: false,
    });
    // Its file cleared before its device came for it.
    expect(seen(download({ state: "waiting" }), here).shown).toBe("waiting");
    expect(seen(download({ state: "failed" }), here).shown).toBe("failed");
  });

  it("finds another profile's collected here, as the device keeps every profile's", () => {
    const theirs = kept({ profile: "p2" });
    const here = { ...nothingHere, all: [theirs] };
    expect(seen(download({ state: "on_device" }), here, { profile: "p2", name: "Alex" })).toMatchObject({
      shown: "on_device",
      kept: theirs,
      owner: { name: "Alex" },
    });
  });

  it("is held once its offline limit ran out, until Bosh is reached", () => {
    expect(locked(kept({ keepUntil: Date.now() - 1 }), Date.now())).toBe(true);
    expect(locked(kept(), Date.now())).toBe(false);
  });
});

describe("the offline player", () => {
  it("plays a playable download, the next of its show kept here coming next", () => {
    const show = (number: number) => ({ id: "s1", title: "Slow Horses", season: 5, number });
    const all = [
      kept({ id: "e3", work: "w3", show: show(3) }),
      kept({ id: "e1", work: "w1", show: show(1) }),
      kept({ id: "e2", work: "w2", show: show(2), keepUntil: Date.now() - 1 }),
      kept({ id: "f1", work: "film" }),
    ];
    expect(playableHere(all, "w1")).toMatchObject({ kept: { id: "e1" }, next: { id: "e3" } });
    expect(playableHere(all, "w3").next).toBeNull();
    // Expired, it doesn't play.
    expect(playableHere(all, "w2").kept).toBeNull();
    expect(playableHere(all, "film").next).toBeNull();
  });
});

/** A file of `bytes`, in chunks of `size`, with its hashes. */
async function fileOf(bytes: Uint8Array, size: number) {
  const chunks: string[] = [];
  for (let at = 0; at < bytes.byteLength; at += size) chunks.push(await sha256(bytes.slice(at, at + size)));
  return chunks;
}

/** A keyed file's address, answering ranges of `bytes`; `spoil` names chunks answered wrong. */
function fileAt(bytes: Uint8Array, options: { spoil?: Set<number>; gone?: boolean } = {}) {
  const asked: string[] = [];
  const get = vi.fn(async (_url: string | URL | Request, init?: RequestInit) => {
    if (options.gone) return new Response(null, { status: 410 });
    const range = new Headers(init?.headers).get("Range") ?? "";
    asked.push(range);
    const [, from, to] = /bytes=(\d+)-(\d+)/.exec(range)!;
    const part = bytes.slice(Number(from), Number(to) + 1);
    if (options.spoil?.has(Number(from))) part[0] = part[0]! ^ 0xff;
    return new Response(part, { status: 206 });
  });
  return { get: get as unknown as typeof fetch, asked };
}

describe("collecting a file", () => {
  const bytes = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);

  it("asks for each chunk in turn, keeping each once its hash matches", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4) });
    store.kept.set("d1", k);
    const file = fileAt(bytes);
    expect(await collectChunks(k, "/key/file", { fetch: file.get })).toBe("done");
    expect(file.asked).toEqual(["bytes=0-3", "bytes=4-7", "bytes=8-9"]);
    expect(store.kept.get("d1")?.have).toBe(3);
    expect(store.files.has("d1/000002.part")).toBe(true);
    expect(span(k, 2)).toEqual([8, 9]);
  });

  it("goes on from the last whole chunk after a cut", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4), have: 2 });
    store.kept.set("d1", k);
    const file = fileAt(bytes);
    await collectChunks(k, "/key/file", { fetch: file.get });
    expect(file.asked).toEqual(["bytes=8-9"]);
  });

  it("asks again for a chunk that doesn't match, and fails after three", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4) });
    store.kept.set("d1", k);
    const file = fileAt(bytes, { spoil: new Set([4]) });
    await expect(collectChunks(k, "/key/file", { fetch: file.get })).rejects.toBeInstanceOf(Mismatch);
    expect(file.asked).toEqual(["bytes=0-3", "bytes=4-7", "bytes=4-7", "bytes=4-7"]);
    // What matched stays.
    expect(k.have).toBe(1);
  });

  it("stops, keeping nothing of it, once the download isn't kept here any more", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4) });
    store.kept.set("d1", k);
    const file = fileAt(bytes);
    const get: typeof fetch = async (...asked) => {
      if (file.asked.length === 1) store.kept.delete("d1");
      return file.get(...asked);
    };
    expect(await collectChunks(k, "/key/file", { fetch: get })).toBe("stopped");
    expect(file.asked).toEqual(["bytes=0-3", "bytes=4-7"]);
    expect([store.kept.size, store.files.size]).toEqual([0, 0]);
  });

  it("stops when its address is gone", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4) });
    store.kept.set("d1", k);
    await expect(collectChunks(k, "/key/file", { fetch: fileAt(bytes, { gone: true }).get })).rejects.toBeInstanceOf(
      Gone,
    );
  });
});

const me = {
  account: { id: "a1" },
  profile: { id: "p1" },
  server: { owner: "Sam" },
} as unknown as Parameters<typeof startCollecting>[0];

/** The routes, and the session still `me`'s. */
const serveMe = (routes: Parameters<typeof serve>[0]) =>
  serve({ "GET /api/v1/me": () => ({ status: 200, body: me }), ...routes });

describe("checking in", () => {
  it("sends what was played offline first, renews what's kept, and removes what the server says", async () => {
    store.kept.set("d1", kept({ watched: true, oldRewatch: true, resumeMs: 5_000 }));
    store.kept.set("d2", kept({ id: "d2", work: "w2" }));
    store.played.set("p1/w1", { profile: "p1", work: "w1", copy: "c1", positionMs: 5_000, playedMs: 4_000, at: 10 });
    const until = Date.now() + 40 * DAY;
    const sent = serveMe({
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
      ["POST /api/v1/devices/" + deviceId() + "/played"]: () => ({ status: 204 }),
      ["GET /api/v1/devices/" + deviceId() + "/downloads"]: () => ({
        status: 200,
        body: {
          downloads: [
            { download: download({ id: "d1", state: "on_device" }), action: "keep" },
            { download: download({ id: "d2", state: "on_device" }), action: "remove" },
          ],
          others: [],
          play_until: until,
          offline_days: 30,
          remove_watched: false,
        },
      }),
      ["PUT /api/v1/devices/" + deviceId() + "/downloads/d2"]: () => ({ status: 204 }),
    });
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(sent.some((s) => s.route.endsWith("/downloads/d2"))).toBe(true));
    await checkIn();
    stop();
    const routes = sent.map((s) => s.route);
    expect(routes.indexOf(`POST /api/v1/devices/${deviceId()}/played`)).toBeLessThan(
      routes.indexOf(`GET /api/v1/devices/${deviceId()}/downloads`),
    );
    expect(sent.find((s) => s.route.endsWith("/played"))?.body).toEqual({
      plays: [{ work: "w1", copy: "c1", position_ms: 5_000, played_ms: 4_000, at: 10 }],
    });
    expect(store.played.size).toBe(0);
    expect(store.kept.get("d1")?.keepUntil).toBe(until);
    // The days the limit gives at a time, as the server says them.
    expect(store.kept.get("d1")?.limitDays).toBe(30);
    // Where it got to here isn't an old rewatch's place, though it's the same one.
    expect(store.kept.get("d1")).toMatchObject({ resumeMs: 5_000, watched: true, oldRewatch: false });
    expect(store.kept.has("d2")).toBe(false);
    expect(sent.find((s) => s.route.endsWith("/downloads/d2"))?.body).toEqual({ state: "removed" });
  });

  it("keeps with a download whether it was watched, and whether its place is an old rewatch's", async () => {
    const file = { bytes: 4, chunk_bytes: 4, chunks: ["00"], url: "/api/v1/downloads/key/file", subtitles: [] };
    const about = { duration_ms: 60_000 };
    const viewing = { resume_ms: 20_000, watched_from_ms: 50_000, watched: true, begins_in_turn: true };
    const answer = { download: download({ state: "ready" }), action: "collect", file, about, viewing };
    serveMe({
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
      ["GET /api/v1/devices/" + deviceId() + "/downloads"]: () => ({
        status: 200,
        body: { downloads: [answer], others: [] },
      }),
      "GET /api/v1/downloads/key/file": () => new Promise(() => {}),
    });
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(store.kept.has("d1")).toBe(true));
    stop();
    const noted = { resumeMs: 20_000, finishedFrom: 50_000, watched: true, oldRewatch: true };
    expect(store.kept.get("d1")).toMatchObject(noted);
  });

  it.each([
    ["kept here", "keep", "on_device"],
    ["still coming in", "collect", "ready"],
  ] as const)("%s, follows what was played elsewhere since, at every check-in", async (_, action, state) => {
    store.kept.set(
      "d1",
      kept({
        resumeMs: 5_000,
        chunks: ["a", "b", "c"],
        watched: false,
        state: action === "keep" ? state : "collecting",
      }),
    );
    const file = {
      bytes: 10,
      chunk_bytes: 4,
      chunks: ["a", "b", "c"],
      url: "/api/v1/downloads/key/file",
      subtitles: [],
    };
    const viewing = { resume_ms: null, watched_from_ms: 50_000, watched: true, begins_in_turn: false };
    serveMe({
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
      ["GET /api/v1/devices/" + deviceId() + "/downloads"]: () => ({
        status: 200,
        body: { downloads: [{ download: download({ state }), action, file, viewing }], others: [] },
      }),
      "GET /api/v1/downloads/key/file": () => new Promise(() => {}),
    });
    const stop = startCollecting(me);
    const noted = { resumeMs: null, finishedFrom: 50_000, watched: true, oldRewatch: false };
    await vi.waitFor(() => expect(store.kept.get("d1")).toMatchObject(noted));
    stop();
  });

  it("keeps one finished offline as watched once its play's sent, though the player was closed from", async () => {
    store.kept.set("d1", kept({ durationMs: 60_000, resumeMs: 5_000 }));
    store.played.set("p1/w1", { profile: "p1", work: "w1", copy: "c1", positionMs: 55_000, playedMs: 4_000, at: 10 });
    serveMe({
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
      ["POST /api/v1/devices/" + deviceId() + "/played"]: () => ({ status: 204 }),
    });
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(store.played.size).toBe(0));
    stop();
    expect(store.kept.get("d1")).toMatchObject({ resumeMs: null, watched: true });
  });

  it.each([
    ["finished, so counted", 55_000, 2_000],
    ["not finished, so not counted yet", 30_000, 6_000],
  ])("sends one played again while its play was being sent, that play %s", async (_, positionMs, left) => {
    store.kept.set("d1", kept({ durationMs: 60_000 }));
    const play = { profile: "p1", work: "w1", copy: "c1", positionMs, playedMs: 4_000, at: 10 };
    store.played.set("p1/w1", play);
    let answer = () => {};
    const sent: number[] = [];
    serveMe({
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
      ["POST /api/v1/devices/" + deviceId() + "/played"]: async (body: unknown) => {
        sent.push((body as { plays: { played_ms: number }[] }).plays[0]?.played_ms ?? 0);
        await new Promise<void>((done) => (answer = done));
        return { status: 204 };
      },
    });
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(sent).toEqual([4_000]));
    // Two seconds more, noted before the server answers.
    store.played.set("p1/w1", { ...play, playedMs: 6_000, at: 20 });
    answer();
    await vi.waitFor(() => expect(store.played.get("p1/w1")?.playedMs).toBe(left));
    stop();
  });

  it("tells the server a removal made offline: canceled, then gone from here", async () => {
    store.kept.set("d1", kept());
    await removeHere(kept(), false);
    expect(store.kept.get("d1")?.state).toBe("removed");
    const sent = serveMe({
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
      ["GET /api/v1/devices/" + deviceId() + "/downloads"]: () => ({
        status: 200,
        body: {
          downloads: [{ download: download({ state: "on_device" }), action: "keep" }],
          others: [],
          play_until: 0,
          remove_watched: false,
        },
      }),
      "DELETE /api/v1/conversions/d1": () => ({ status: 204 }),
      ["PUT /api/v1/devices/" + deviceId() + "/downloads/d1"]: () => ({ status: 204 }),
    });
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(store.kept.has("d1")).toBe(false));
    stop();
    const routes = sent.map((s) => s.route);
    expect(routes.indexOf("DELETE /api/v1/conversions/d1")).toBeLessThan(
      routes.indexOf(`PUT /api/v1/devices/${deviceId()}/downloads/d1`),
    );
  });

  describe("a removal here the server doesn't hear of", () => {
    const device = `/api/v1/devices/${deviceId()}`;
    const cancel = "DELETE /api/v1/conversions/d1";
    /** The server, with d1 on this device, answering the first cancel as `first` says. */
    const house = (
      first: () => { status: number; body?: unknown; raw?: string },
      more: Parameters<typeof serve>[0] = {},
    ) => {
      let there = true;
      let cancels = 0;
      return serveMe({
        [`PUT ${device}`]: () => ({ status: 200, body: {} }),
        [`GET ${device}/downloads`]: () => ({
          status: 200,
          body: {
            downloads: there ? [{ download: download({ state: "on_device" }), action: "keep" }] : [],
            others: [],
          },
        }),
        [cancel]: () => {
          cancels += 1;
          if (cancels === 1) return first();
          there = false;
          return { status: 204 };
        },
        [`PUT ${device}/downloads/d1`]: () => ({ status: 204 }),
        ...more,
      });
    };
    const unheard = {
      "a dropped connection": () => {
        throw new TypeError("Failed to fetch");
      },
      "a server error": () => ({ status: 500, body: { code: "internal", message: "Something went wrong." } }),
      // Bosh's own 404 says it's gone there: this one says nothing of it.
      "a proxy's own 404": () => ({ status: 404, raw: "<h1>Not here</h1>" }),
    };
    afterEach(() => {
      vi.useRealTimers();
      forgetTakenUp();
    });

    it.each(Object.entries(unheard))("by %s, is told at the next check-in, once, though reloaded", async (_, first) => {
      store.kept.set("d1", kept());
      const sent = house(first);
      await removeHere(kept(), true);
      expect(store.kept.get("d1")?.state).toBe("removed");
      // The page loaded again: nothing in memory.
      forgetCollecting();
      const stop = startCollecting(me);
      await vi.waitFor(() => expect(store.kept.has("d1")).toBe(false));
      await checkIn();
      stop();
      expect(sent.filter((s) => s.route === cancel)).toHaveLength(2);
      expect(sent.filter((s) => s.route === `PUT ${device}/downloads/d1`).map((s) => s.body)).toEqual([
        { state: "removed" },
      ]);
    });

    it("is told again by itself, the page still open", async () => {
      vi.useFakeTimers();
      const sent = house(unheard["a server error"]);
      const stop = startCollecting(me);
      await vi.waitFor(() => expect(sent.some((s) => s.route === `GET ${device}/downloads`)).toBe(true));
      await checkIn();
      store.kept.set("d1", kept());
      await removeHere(kept(), true);
      expect(store.kept.get("d1")?.state).toBe("removed");
      await vi.advanceTimersByTimeAsync(TELL_AGAIN_MS);
      await vi.waitFor(() => expect(store.kept.has("d1")).toBe(false));
      stop();
      expect(sent.filter((s) => s.route === cancel)).toHaveLength(2);
    });

    it("is told once the server answers, when the page was loaded again meanwhile", async () => {
      vi.useFakeTimers();
      store.kept.set("d1", kept({ state: "removed" }));
      const sent = house(unheard["a server error"], { [`PUT ${device}`]: unheard["a server error"] });
      const stop = startCollecting(me);
      await vi.advanceTimersByTimeAsync(TELL_AGAIN_MS);
      expect(store.kept.has("d1")).toBe(true);
      await vi.advanceTimersByTimeAsync(TELL_AGAIN_MS);
      stop();
      expect(store.kept.has("d1")).toBe(false);
      expect(sent.filter((s) => s.route === cancel)).toHaveLength(2);
    });

    it("of another profile's by one that manages, collected for it here, is told again too", async () => {
      vi.useFakeTimers();
      // Its copy isn't told to who collected it.
      const theirs = kept({ id: "d9", profile: "p2", copy: "" });
      store.kept.set("d9", theirs);
      let cancels = 0;
      serveMe({
        [`PUT ${device}`]: () => ({ status: 200, body: {} }),
        [`GET ${device}/downloads`]: () => ({
          status: 200,
          body: { downloads: [], others: [{ id: "d9", profile: "p2", work: "w1", size: "720p", action: "keep" }] },
        }),
        "DELETE /api/v1/conversions/d9": () => (++cancels === 1 ? unheard["a server error"]() : { status: 204 }),
        [`PUT ${device}/downloads/d9`]: () => ({ status: 403, body: { code: "not_yours", message: "" } }),
      });
      const stop = startCollecting(me);
      await removeHere(theirs, true, "p1");
      expect(store.kept.get("d9")?.state).toBe("removed");
      await vi.advanceTimersByTimeAsync(TELL_AGAIN_MS);
      stop();
      expect(store.kept.has("d9")).toBe(false);
      expect(cancels).toBe(2);
    });

    it("ends where the server doesn't know the download", async () => {
      store.kept.set("d1", kept());
      house(() => ({ status: 404, body: { code: "not_found", message: "There's nothing here." } }));
      await removeHere(kept(), true);
      expect(store.kept.has("d1")).toBe(false);
    });

    it("as another tab switched, waits for its own profile, and isn't said to be lost", async () => {
      store.kept.set("d1", kept());
      const sent = house(() => ({ status: 409, body: { code: SWITCHED, message: "" } }));
      takeUp("p1");
      const heard = onSwitchedElsewhere(async () => takeUp("p2", true));
      await removeHere(kept(), true);
      heard();
      expect(store.kept.get("d1")?.state).toBe("removed");
      expect(isDropped()).toBe(false);
      expect(sent.map((s) => s.headers.get(PROFILE))).toEqual(["p1"]);
    });

    it("isn't undone, nor told twice, by a check-in under way", async () => {
      store.kept.set("d1", kept());
      let answer!: () => void;
      const slow = new Promise<void>((resolve) => (answer = resolve));
      const cancelled = vi.fn(async () => {
        // The check-in, begun before, reads what's here and what the server says meanwhile.
        await checkIn();
        answer();
        return { status: 204 };
      });
      const sent = house(() => ({ status: 204 }), { [cancel]: cancelled });
      const stop = startCollecting(me);
      await vi.waitFor(() => expect(sent.some((s) => s.route === `GET ${device}/downloads`)).toBe(true));
      await removeHere(kept(), true);
      await slow;
      stop();
      expect(store.kept.has("d1")).toBe(false);
      expect(cancelled).toHaveBeenCalledTimes(1);
      expect(sent.some((s) => JSON.stringify(s.body) === JSON.stringify({ state: "failed" }))).toBe(false);
    });

    it("is told again while another file is still coming, which can take hours", async () => {
      vi.useFakeTimers();
      store.kept.set("d1", kept());
      const film = { bytes: 4, chunk_bytes: 4, chunks: ["00"], url: "/api/v1/downloads/key/file", subtitles: [] };
      const sent = house(unheard["a server error"], {
        [`GET ${device}/downloads`]: () => ({
          status: 200,
          body: {
            downloads: [
              { download: download({ state: "on_device" }), action: "keep" },
              {
                download: download({ id: "d2", work: "w2", state: "ready" }),
                action: "collect",
                file: film,
                about: {},
              },
            ],
            others: [],
          },
        }),
        "GET /api/v1/downloads/key/file": () => new Promise(() => {}),
      });
      const stop = startCollecting(me);
      await vi.waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/downloads/key/file")).toBe(true));
      await removeHere(kept(), true);
      expect(store.kept.get("d1")?.state).toBe("removed");
      await vi.advanceTimersByTimeAsync(TELL_AGAIN_MS);
      stop();
      expect(store.kept.has("d1")).toBe(false);
    });

    it("of another profile's by one that may no longer manage it, stays for one that may", async () => {
      const theirs = kept({ id: "d9", profile: "p2" });
      store.kept.set("d9", theirs);
      serveMe({
        "DELETE /api/v1/conversions/d9": () => ({ status: 404, body: { code: "not_found", message: "" } }),
      });
      await removeHere(theirs, true, "p1");
      expect(store.kept.get("d9")?.state).toBe("removed");
    });

    it("of another profile's by one that may not manage it now, stays for one that may", async () => {
      vi.useFakeTimers();
      store.kept.set("d9", kept({ id: "d9", profile: "p2", state: "removed" }));
      const sent = serveMe({
        [`PUT ${device}`]: () => ({ status: 200, body: {} }),
        [`GET ${device}/downloads`]: () => ({
          status: 200,
          body: { downloads: [], others: [{ id: "d9", profile: "p2", work: "w1", size: "720p", action: "keep" }] },
        }),
      });
      const stop = startCollecting(me);
      await vi.waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/conversions/d9")).toBe(true));
      await checkIn();
      const asked = sent.length;
      await vi.advanceTimersByTimeAsync(TELL_AGAIN_MS);
      stop();
      expect(sent).toHaveLength(asked);
      expect(store.kept.get("d9")?.state).toBe("removed");
    });
  });

  it("keeps what was played offline for its own profile when the session is another's", async () => {
    const play = { profile: "p1", work: "w1", copy: "c1", positionMs: 5_000, playedMs: 4_000, at: 10 };
    store.kept.set("gone", kept({ id: "gone", state: "removed" }));
    store.played.set("p1/w1", play);
    let session = "p1";
    const done: string[] = [];
    const asked = (route: string) => () => {
      done.push(`${session} ${route}`);
      return { status: 204 };
    };
    const played = `POST /api/v1/devices/${deviceId()}/played`;
    serve({
      // Switched in another tab just after it said who it was.
      "GET /api/v1/me": () => {
        const who = session;
        session = "p2";
        return { status: 200, body: { account: { id: "a1" }, profile: { id: who } } };
      },
      [played]: asked("played"),
      "DELETE /api/v1/conversions/gone": asked("cancel"),
      [`GET /api/v1/devices/${deviceId()}/downloads`]: () => ({ status: 200, body: { downloads: [], others: [] } }),
    });
    const answer = globalThis.fetch;
    vi.stubGlobal("fetch", (request: Request) => {
      const named = request.headers.get(PROFILE);
      if (!named || named === session) return answer(request);
      return Promise.resolve(new Response(JSON.stringify({ code: SWITCHED, message: "No." }), { status: 409 }));
    });
    startCollecting({ account: { id: "a1" }, profile: { id: "p1" }, server: {} } as never);
    await checkIn();
    expect(done).toEqual([]);
    expect([...store.played.values()]).toEqual([play]);
    expect(store.kept.has("gone")).toBe(true);
  });

  it("signing out sends what was played, then the account's downloads leave the browser", async () => {
    store.kept.set("d1", kept());
    store.kept.set("d9", kept({ id: "d9", account: "a2", profile: "p9" }));
    store.played.set("p1/w1", { profile: "p1", work: "w1", copy: "c1", positionMs: 5_000, playedMs: 4_000, at: 10 });
    const sent = serveMe({
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 500, body: { code: "x", message: "x" } }),
      ["POST /api/v1/devices/" + deviceId() + "/played"]: () => ({ status: 204 }),
    });
    startCollecting(me);
    await leaveHere("a1", async () => {
      // Forgotten only once signed out.
      expect(store.kept.has("d1")).toBe(true);
    });
    expect(sent.some((s) => s.route.endsWith("/played"))).toBe(true);
    expect([...store.kept.keys()]).toEqual(["d9"]);
  });

  it("keeps the downloads when signing out fails", async () => {
    store.kept.set("d1", kept());
    serveMe({ ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 500, body: { code: "x", message: "x" } }) });
    const stop = startCollecting(me);
    await expect(leaveHere("a1", () => Promise.reject(new Error("offline")))).rejects.toThrow("offline");
    stop();
    expect(store.kept.has("d1")).toBe(true);
  });

  it.each([
    ["from another tab", false],
    ["once the page had left", true],
  ])("someone else signing in %s stops what's coming for the last, a chunk on its way too", async (_, left) => {
    vi.stubGlobal("isSecureContext", true);
    const bytes = new TextEncoder().encode("0123456789");
    const chunks = await Promise.all(
      [
        [0, 4],
        [4, 8],
        [8, 10],
      ].map(([a, b]) => sha256(bytes.slice(a, b))),
    );
    let session = me;
    const file = { url: "/downloads/k/file", bytes: 10, chunk_bytes: 4, chunks, subtitles: [] };
    serve({
      "GET /api/v1/me": () => ({ status: 200, body: session }),
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
      ["GET /api/v1/devices/" + deviceId() + "/downloads"]: () => ({
        status: 200,
        body: {
          downloads: session === me ? [{ download: download(), action: "collect", file, about: {} }] : [],
          others: [],
        },
      }),
    });
    const answer = globalThis.fetch;
    let asked = 0;
    let arrive = (_: Response) => {};
    vi.stubGlobal("fetch", (request: Request | string) => {
      if (typeof request !== "string") return answer(request);
      asked += 1;
      return new Promise<Response>((resolve) => (arrive = resolve));
    });
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(asked).toBe(1));
    expect([...store.kept.keys()]).toEqual(["d1"]);

    const sam = { ...me, account: { id: "a2" }, profile: { id: "p2" } } as typeof me;
    session = sam;
    if (left) stop();
    signedInHere(sam);
    await vi.waitFor(() => expect(store.kept.size).toBe(0));
    // Theirs is collected from then on, in the same page.
    const stopSam = startCollecting(sam);
    const filed = vi.spyOn(store.files, "set");
    arrive(new Response(bytes.slice(0, 4), { status: 206 }));
    await checkIn();
    expect(filed).not.toHaveBeenCalled();
    await vi.waitFor(() => expect([store.kept.size, store.files.size]).toEqual([0, 0]));
    stop();
    stopSam();
  });

  describe("someone else signing in", () => {
    const sam = { ...me, account: { id: "a2" }, profile: { id: "p2" } } as typeof me;
    let session = me;
    beforeEach(() => {
      vi.stubGlobal("isSecureContext", true);
      session = me;
    });
    const serveSession = (more: Parameters<typeof serve>[0] = {}) =>
      serve({
        "GET /api/v1/me": () => ({ status: 200, body: session }),
        ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
        ...more,
      });

    it("in another tab this one never heard of leaves nothing here once this one signs in again", async () => {
      serveSession();
      signedInHere(me);
      await vi.waitFor(() => expect(lastHere()?.account).toBe("a1"));
      // The other tab's: signed in, a download kept, and gone.
      noteLastHere({ account: "a2", profile: "p2", owner: null });
      store.kept.set("d2", kept({ id: "d2", account: "a2", profile: "p2" }));
      signedInHere(me);
      await vi.waitFor(() => expect(store.kept.size).toBe(0));
      expect(lastHere()?.account).toBe("a1");
    });

    it("in another tab isn't undone by this one, yet to hear of it, collecting again", () => {
      serveSession();
      signedInHere(sam);
      startCollecting(me)();
      expect(lastHere()?.account).toBe("a2");
    });

    it("keeps what the last account's page was still reading out of sight", async () => {
      session = sam;
      serveSession();
      store.kept.set("d1", kept());
      let estimated: ((free: StorageEstimate) => void) | undefined;
      const storage = { estimate: () => new Promise<StorageEstimate>((resolve) => (estimated = resolve)) };
      vi.stubGlobal("navigator", { ...navigator, onLine: true, storage });
      signedInHere(me);
      const reading = readHere("p1", "a1");
      await vi.waitFor(() => expect(estimated).toBeDefined());
      signedInHere(sam);
      estimated?.({});
      await reading;
      expect(renderHook(useHere).result.current.kept).toEqual([]);
    });

    it("as this page tells the server of a removal doesn't bring the last account's list back", async () => {
      store.kept.set("d1", kept());
      store.kept.set("d2", kept({ id: "d2", work: "w2" }));
      serveSession({
        "DELETE /api/v1/conversions/d1": () => {
          session = sam;
          signedInHere(sam);
          return { status: 409, body: { code: SWITCHED, message: "" } };
        },
      });
      signedInHere(me);
      await readHere("p1", "a1");
      await removeHere(kept(), true, "p1");
      expect(renderHook(useHere).result.current.kept).toEqual([]);
    });

    it("while the last account's sign-out was still clearing up stays noted", async () => {
      serveSession();
      signedInHere(me);
      await leaveHere("a1", async () => signedInHere(sam));
      expect(lastHere()?.account).toBe("a2");
    });

    it("leaves a play kept without its copy the one its download was told since", async () => {
      session = sam;
      serveSession();
      const play = { profile: "p1", work: "w1", copy: "", positionMs: 5_000, playedMs: 4_000, at: 10 };
      store.played.set("p1/w1", play);
      store.kept.set("d1", kept());
      signedInHere(sam);
      await vi.waitFor(() => expect(store.kept.size).toBe(0));
      expect([...store.played.values()]).toEqual([{ ...play, copy: "c1" }]);
    });

    it("stops the browser fetching one handed to it just as it went", async () => {
      const file = { url: "/downloads/k/file", bytes: 10, chunk_bytes: 4, chunks: ["a", "b", "c"], subtitles: [] };
      serveSession({
        ["GET /api/v1/devices/" + deviceId() + "/downloads"]: () => ({
          status: 200,
          body: { downloads: [{ download: download({ id: "d7" }), action: "collect", file, about: {} }], others: [] },
        }),
      });
      signedInHere(me);
      handedOver = async () => {
        session = sam;
        signedInHere(sam);
        await vi.waitFor(() => expect(store.kept.size).toBe(0));
        stopped.length = 0;
        return true;
      };
      const stop = startCollecting(me);
      await vi.waitFor(() => expect(stopped).toEqual(["d7"]));
      stop();
    });

    it("has one the storage wouldn't let go tried again", async () => {
      session = sam;
      const sent = serveSession();
      store.kept.set("d1", kept());
      const kept_ = vi.spyOn(store.kept, "delete").mockImplementationOnce(() => {
        throw new Error("refused");
      });
      signedInHere(sam);
      await vi.waitFor(() => expect(kept_).toHaveBeenCalledTimes(1));
      await new Promise((later) => setTimeout(later));
      expect(sent).toHaveLength(1);
      expect(store.kept.size).toBe(1);
      signedInHere(sam);
      await vi.waitFor(() => expect(store.kept.size).toBe(0));
    });
  });

  it("doesn't check in for another profile the session switched to", async () => {
    store.kept.set("d1", kept());
    const sent = serve({
      "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { id: "p2" } } }),
      ["PUT /api/v1/devices/" + deviceId()]: () => ({ status: 200, body: {} }),
    });
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/me")).toBe(true));
    await checkIn();
    stop();
    expect(sent.some((s) => s.route.endsWith("/downloads"))).toBe(false);
  });
});

describe("while converting", () => {
  const bytes = new TextEncoder().encode("0123456789");
  let chunks: string[];
  let quota: number | undefined;
  let until: number;
  let active: unknown;
  let others: unknown[];
  let failReport = false;
  const ranges: string[] = [];
  let lose = "";
  let spoil = false;
  let handed = 0;
  const manifest = (length: number, attempt: string) => ({
    url: "/movie",
    attempt,
    bytes: length,
    chunk_bytes: 4,
    chunks: chunks.slice(0, Math.ceil(length / 4)),
    subtitles: [],
  });
  const wait = (length: number, attempt = "first") => ({
    download: download({ state: "converting" }),
    action: "wait",
    prefix: manifest(length, attempt),
  });
  const ready = (attempt = "first") => ({
    download: download({ state: "ready" }),
    action: "collect",
    file: { ...manifest(10, attempt), subtitles: [{ url: "/captions", track: 1, language: "eng" }] },
    about: { duration_ms: 60000 },
  });
  beforeEach(async () => {
    chunks = await fileOf(bytes, 4);
    until = 12345;
    active = wait(8);
    others = [];
    ranges.length = handed = 0;
    quota = 20;
    lose = "";
    failReport = spoil = false;
    handedOver = async () => {
      handed++;
      return false;
    };
    vi.stubGlobal(
      "navigator",
      Object.assign(
        { userAgent: navigator.userAgent },
        {
          locks: { request: async (_id: string, _options: unknown, run: (lock: object) => Promise<void>) => run({}) },
          storage: { estimate: async () => ({ quota, usage: 0 }) },
        },
      ),
    );
  });
  function fixture() {
    const device = "/api/v1/devices/" + deviceId();
    const sent = serveMe({
      ["PUT " + device]: () => ({ status: 200, body: {} }),
      ["GET " + device + "/downloads"]: () => ({
        status: 200,
        body: { downloads: active ? [active] : [], others, play_until: until, offline_days: 1 },
      }),
      ["PUT " + device + "/downloads/d1"]: () => ({ status: failReport ? 409 : 204 }),
      ["PUT " + device + "/downloads/d2"]: () => ({ status: 204 }),
      "GET /api/v1/works/w1": () => ({ status: 503, body: { code: "unavailable", message: "offline" } }),
    });
    const answer = globalThis.fetch;
    vi.stubGlobal("fetch", (request: Request | string, init?: RequestInit) => {
      if (request === "/captions") return Promise.resolve(new Response("WEBVTT"));
      if (request !== "/movie") return answer(request, init);
      const range = new Headers(init?.headers).get("Range")!;
      ranges.push(range);
      if (range === lose) return Promise.reject(new Error("offline"));
      return fileAt(bytes, { spoil: spoil ? new Set([0]) : undefined }).get(request, init);
    });
    return sent;
  }
  it("resumes after a cut and reopening, verifies the final size, subtitles and hashes, and waits for acceptance", async () => {
    lose = "bytes=4-7";
    const sent = fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(ranges).toHaveLength(2));
    stop();
    expect(store.kept.get("d1")).toMatchObject({ state: "collecting", have: 1, partial: true });
    expect(handed).toBe(0);
    expect(sent.some((s) => s.route.endsWith("/d1"))).toBe(false);
    lose = "";
    const close = startCollecting(me);
    await vi.waitFor(() => expect(store.kept.get("d1")?.have).toBe(2));
    await checkIn();
    expect(ranges).toEqual(["bytes=0-3", "bytes=4-7", "bytes=4-7"]);
    active = ready();
    failReport = true;
    await checkIn();
    expect(store.files.has("d1/subtitles-1.vtt")).toBe(true);
    expect(store.kept.get("d1")).toMatchObject({ state: "collecting", have: 3, verified: true, partial: false });
    expect(sent.at(-1)?.body).toEqual({ state: "on_device", attempt: "first" });
    failReport = false;
    until = 11111;
    await checkIn();
    expect(store.kept.get("d1")).toMatchObject({
      state: "on_device",
      bytes: 10,
      keepUntil: until,
      durationMs: 60000,
      subtitles: [{ track: 1, language: "eng" }],
    });
    expect(ranges.slice(3)).toEqual(["bytes=8-9"]);
    close();
  });
  it("collects the active profile first, then an untitled send with its own limit, and signs out of both", async () => {
    const other = { id: "d2", profile: "p2", work: "w2", size: "720p", play_until: 67890, offline_days: 2 };
    others = [{ ...other, action: "wait", prefix: manifest(4, "second") }];
    const sent = fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(store.kept.get("d2")?.have).toBe(1));
    expect(ranges).toEqual(["bytes=0-3", "bytes=4-7", "bytes=0-3"]);
    expect(store.kept.get("d2")).toMatchObject({ profile: "p2", title: "", partial: true, keepUntil: 67890 });
    others = [{ ...other, action: "collect", file: manifest(10, "second") }];
    await checkIn();
    expect(store.kept.get("d2")).toMatchObject({ title: "", state: "on_device", limitDays: 2, keepUntil: 67890 });
    expect(sent.at(-1)?.body).toEqual({ state: "on_device", attempt: "second" });
    expect(store.kept.get("d1")?.partial).toBe(true);
    await leaveHere("a1", async () => {});
    expect(store.kept.size).toBe(0);
    expect(store.files.size).toBe(0);
    stop();
  });
  it("accepts a lost acknowledgement on keep without playing the file before then", async () => {
    active = ready();
    failReport = true;
    fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(store.kept.get("d1")?.verified).toBe(true));
    expect(store.kept.get("d1")?.state).toBe("collecting");
    active = { download: download({ state: "on_device" }), action: "keep" };
    await checkIn();
    expect(store.kept.get("d1")?.state).toBe("on_device");
    expect(ranges).toHaveLength(3);
    stop();
  });
  it("discards a replaced attempt even with identical hashes, repairs missing files and clears canceled work", async () => {
    fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(store.kept.get("d1")?.have).toBe(2));
    active = wait(4, "next");
    await checkIn();
    expect(ranges.at(-1)).toBe("bytes=0-3");
    expect(store.files.size).toBe(1);
    store.files.delete("d1/000000.part");
    active = ready("next");
    await checkIn();
    expect(ranges.slice(-3)).toEqual(["bytes=0-3", "bytes=4-7", "bytes=8-9"]);
    expect(store.kept.get("d1")?.state).toBe("on_device");
    active = null;
    await checkIn();
    expect(store.files.size).toBe(0);
    stop();
  });
  it.each([3, undefined])("waits without safe space (%s), then uses the finished-file path", async (room) => {
    quota = room;
    const sent = fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(sent.some((s) => s.route.endsWith("/downloads"))).toBe(true));
    await checkIn();
    expect(ranges).toEqual([]);
    active = ready();
    quota = 8;
    await checkIn();
    expect(ranges).toEqual([]);
    quota = 10;
    await checkIn();
    expect(handed).toBe(1);
    expect(store.kept.get("d1")?.state).toBe("on_device");
    stop();
  });
  it("waits for a busy writer and removes the checked prefix on cancellation", async () => {
    let busy = true;
    vi.stubGlobal("navigator", {
      ...navigator,
      locks: {
        request: async (_id: string, _options: unknown, run: (lock: object | null) => Promise<boolean>) =>
          run(busy ? null : {}),
      },
    });
    const sent = fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(sent.some((s) => s.route.endsWith("/downloads"))).toBe(true));
    await checkIn();
    expect(ranges).toHaveLength(0);
    busy = false;
    await checkIn();
    expect(store.files.size).toBe(2);
    active = null;
    await checkIn();
    expect(store.files.size).toBe(0);
    expect(store.kept.size).toBe(0);
    stop();
  });
  it("falls back to a finished file when the browser rejects lock requests", async () => {
    vi.stubGlobal("navigator", {
      ...navigator,
      locks: {
        request: async () => {
          throw new DOMException("blocked", "SecurityError");
        },
      },
    });
    const sent = fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(sent.some((s) => s.route.endsWith("/downloads"))).toBe(true));
    await checkIn();
    expect(ranges).toHaveLength(0);
    active = ready();
    await checkIn();
    expect(store.kept.get("d1")?.state).toBe("on_device");
    stop();
  });
  it("continues with a later send when the first download cannot be described", async () => {
    active = { ...ready(), about: null };
    others = [{ id: "d2", profile: "p2", work: "w2", size: "720p", action: "wait", prefix: manifest(4, "other") }];
    fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(store.kept.get("d2")?.have).toBe(1));
    expect(store.kept.has("d1")).toBe(false);
    stop();
  });
  it("waits for the finished file after three bad copies of a chunk", async () => {
    spoil = true;
    const sent = fixture();
    const stop = startCollecting(me);
    await vi.waitFor(() => expect(ranges).toHaveLength(3));
    expect(store.files.size).toBe(0);
    expect(sent.some((s) => s.route.endsWith("/d1"))).toBe(false);
    spoil = false;
    await checkIn();
    expect(ranges).toHaveLength(3);
    active = ready();
    await checkIn();
    expect(store.kept.get("d1")?.state).toBe("on_device");
    active = null;
    await checkIn();
    expect(store.files.size).toBe(0);
    stop();
  });
});
