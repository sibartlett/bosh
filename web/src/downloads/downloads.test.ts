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
  handOver: async () => false,
  inBackground: async () => false,
}));

const { collectChunks, Gone, Mismatch, sha256, span } = await import("./chunks");
const { checkIn, forgetCollecting, leaveHere, removeHere, startCollecting, TELL_AGAIN_MS } =
  await import("./collector");
const { estimate, forHere, likeMade, originalOffered, seen, sizesFor, sizeWords, suggest } = await import("./data");
const { locked } = await import("./kept");
const { playableHere } = await import("../downloads/OfflinePlayer");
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
});
afterEach(() => vi.unstubAllGlobals());

describe("sizes", () => {
  it("are estimated from the ladder's bitrates and the length", () => {
    // 720p: 4000 + 160 kbit/s for an hour.
    expect(estimate("720p", 3_600_000)).toBe(1_872_000_000);
  });

  it("estimate the original from its copy's video bitrate", () => {
    // 9,500 + 160 kbit/s for an hour.
    expect(estimate("original", 3_600_000, 9_500)).toBe(4_347_000_000);
    expect(sizeWords("original", "1080p")).toBe("Original · 1080p");
    expect(sizeWords("original")).toBe("Original");
    expect(sizeWords("720p", "1080p")).toBe("720p");
    // A season's rest, as large a millisecond as what's made; unsaid before any is.
    expect(likeMade(2_000, 1_000, 3_000)).toBe(6_000);
    expect(likeMade(0, 0, 3_000)).toBeNull();
  });

  it("offer the original only where the server says so and no picture subtitle is burned in", () => {
    const track = (language: string, picture: boolean, external = false) => ({ language, picture, external });
    const copy = { original_kbps: 9_500, subtitle_tracks: [track("en", false), track("fr", true), track("de", true)] };
    expect(originalOffered(copy, "")).toBe(true);
    expect(originalOffered(copy, "en")).toBe(true);
    expect(originalOffered(copy, "fr")).toBe(false);
    // As the server matches them: a file's "fre" is the "fr" asked for.
    expect(originalOffered({ ...copy, subtitle_tracks: [track("fre", true)] }, "fr")).toBe(false);
    expect(originalOffered({ ...copy, subtitle_tracks: [track("cze", true)] }, "cs")).toBe(false);
    expect(originalOffered({ ...copy, subtitle_tracks: [track("pob", true)] }, "pt-BR")).toBe(false);
    // Mandarin isn't Chinese to the server, which burns nothing in for it; Serbo-Croatian is Croatian.
    expect(originalOffered({ ...copy, subtitle_tracks: [track("cmn", true)] }, "zh")).toBe(true);
    expect(originalOffered({ ...copy, subtitle_tracks: [track("zh-yue", true)] }, "zh")).toBe(true);
    expect(originalOffered({ ...copy, subtitle_tracks: [track("nb", true)] }, "no")).toBe(true);
    expect(originalOffered({ ...copy, subtitle_tracks: [track("nob", true)] }, "nb")).toBe(false);
    expect(originalOffered({ ...copy, subtitle_tracks: [track("sh", true)] }, "hr")).toBe(false);
    expect(originalOffered({ ...copy, subtitle_tracks: [...copy.subtitle_tracks, track("fr", false)] }, "fr")).toBe(
      true,
    );
    expect(originalOffered({ ...copy, subtitle_tracks: [track("fr", true), track("fr", false, true)] }, "fr")).toBe(
      false,
    );
    expect(originalOffered({ ...copy, original_kbps: null }, "")).toBe(false);
    expect(originalOffered(null, "")).toBe(false);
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
    const file = fileAt(bytes);
    expect(await collectChunks(k, "/key/file", { fetch: file.get })).toBe("done");
    expect(file.asked).toEqual(["bytes=0-3", "bytes=4-7", "bytes=8-9"]);
    expect(store.kept.get("d1")?.have).toBe(3);
    expect(store.files.has("d1/000002.part")).toBe(true);
    expect(span(k, 2)).toEqual([8, 9]);
  });

  it("goes on from the last whole chunk after a cut", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4), have: 2 });
    const file = fileAt(bytes);
    await collectChunks(k, "/key/file", { fetch: file.get });
    expect(file.asked).toEqual(["bytes=8-9"]);
  });

  it("asks again for a chunk that doesn't match, and fails after three", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4) });
    const file = fileAt(bytes, { spoil: new Set([4]) });
    await expect(collectChunks(k, "/key/file", { fetch: file.get })).rejects.toBeInstanceOf(Mismatch);
    expect(file.asked).toEqual(["bytes=0-3", "bytes=4-7", "bytes=4-7", "bytes=4-7"]);
    // What matched stays.
    expect(k.have).toBe(1);
  });

  it("stops when its address is gone", async () => {
    const k = kept({ state: "collecting", chunks: await fileOf(bytes, 4) });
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
    store.kept.set("d1", kept());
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
    expect(store.kept.has("d2")).toBe(false);
    expect(sent.find((s) => s.route.endsWith("/downloads/d2"))?.body).toEqual({ state: "removed" });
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
    const house = (first: () => { status: number; body?: unknown }, more: Parameters<typeof serve>[0] = {}) => {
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
