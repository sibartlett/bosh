// The live player (specs/web.md#live-tv): raw TV buffering and HLS. A media
// error is recovered once; one that comes back is a picture the browser
// can't decode, which the player may ask smaller; others fail.
import { afterEach, expect, test, vi } from "vitest";
import { playHls, playTs, type StreamEvents } from "./stream";

// jsdom has no Media Source Extensions: hls.js is stood in for, and its
// errors raised by hand.
const made: { calls: string[]; error: (data: unknown) => void }[] = [];
vi.mock("hls.js", () => ({
  default: class {
    static Events = { ERROR: "hlsError", MANIFEST_PARSED: "hlsManifestParsed" };
    static ErrorTypes = { MEDIA_ERROR: "mediaError", NETWORK_ERROR: "networkError" };
    liveSyncPosition = null;
    calls: string[] = [];
    constructor() {
      made.push({ calls: this.calls, error: (data) => this.handlers.get("hlsError")?.("hlsError", data) });
    }
    handlers = new Map<string, (event: string, data: unknown) => void>();
    on(event: string, handler: (event: string, data: unknown) => void) {
      this.handlers.set(event, handler);
    }
    loadSource(url: string) {
      this.calls.push(`loadSource ${url}`);
    }
    attachMedia() {
      this.calls.push("attachMedia");
    }
    recoverMediaError() {
      this.calls.push("recoverMediaError");
    }
    destroy() {
      this.calls.push("destroy");
    }
  },
}));

afterEach(() => {
  made.length = 0;
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function streamEvents(): StreamEvents {
  return {
    onWaiting: vi.fn(),
    onMuted: vi.fn(),
    onFrozen: vi.fn(),
    onFailed: vi.fn(),
    onUndecodable: vi.fn(),
  };
}

test("raw TV waits for two seconds at startup and four after each stall, checking only while waiting", () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "performance"] });
  const video = document.createElement("video");
  const play = vi.spyOn(video, "play").mockResolvedValue();
  vi.spyOn(video, "load").mockImplementation(() => {});
  vi.spyOn(video, "paused", "get").mockReturnValue(false);
  let end = 2;
  const buffered = vi.spyOn(video, "buffered", "get").mockReturnValue({
    length: 1,
    start: () => 0.25,
    end: () => end,
  });
  const events = streamEvents();
  const stream = playTs(video, "/ts", events, () => true, null);
  vi.advanceTimersByTime(250);
  expect(play).not.toHaveBeenCalled();
  end = 2.25;
  vi.advanceTimersByTime(50);
  expect(video.currentTime).toBe(0.25);
  expect(play).toHaveBeenCalledOnce();
  buffered.mockClear();
  vi.advanceTimersByTime(500);
  expect(buffered).not.toHaveBeenCalled();
  for (const at of [2, 6]) {
    video.currentTime = at;
    video.dispatchEvent(new Event("waiting"));
    end = at + 3.99;
    vi.advanceTimersByTime(500);
    expect(video.playbackRate).toBe(0);
    end = at + 4;
    vi.advanceTimersByTime(250);
    expect(video.playbackRate).toBe(1);
  }
  video.dispatchEvent(new Event("waiting"));
  stream.close();
  expect(vi.getTimerCount()).toBe(0);
});

test("a slow channel still gets six seconds, and an empty one keeps waiting for data", () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "performance"] });
  for (const empty of [false, true]) {
    const video = document.createElement("video");
    const play = vi.spyOn(video, "play").mockResolvedValue();
    vi.spyOn(video, "load").mockImplementation(() => {});
    const ranges = { length: empty ? 0 : 1, start: () => 0, end: () => 1 };
    vi.spyOn(video, "buffered", "get").mockReturnValue(ranges);
    const stream = playTs(video, "/ts", streamEvents(), () => true, null);
    vi.advanceTimersByTime(5999);
    expect(play).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    if (empty) {
      expect(play).not.toHaveBeenCalled();
      ranges.length = 1;
      vi.advanceTimersByTime(50);
    }
    expect(play).toHaveBeenCalledOnce();
    stream.close();
  }
});

function opened() {
  vi.stubGlobal("MediaSource", class {});
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  const events = streamEvents();
  const stream = playHls(document.createElement("video"), "/api/v1/live/streams/k/index.m3u8", events, 0);
  return { events, stream };
}

const refused = { fatal: true, type: "mediaError", details: "bufferAppendError" };

test("a media error is recovered once, and the second is a picture the browser can't decode", async () => {
  const { events, stream } = opened();
  await vi.waitFor(() => expect(made[0]?.calls).toContain("attachMedia"));
  made[0]!.error(refused);
  expect(made[0]!.calls).toContain("recoverMediaError");
  expect(events.onUndecodable).not.toHaveBeenCalled();
  made[0]!.error(refused);
  expect(made[0]!.calls.at(-1)).toBe("destroy");
  expect(events.onUndecodable).toHaveBeenCalledWith("bufferAppendError");
  expect(events.onFailed).not.toHaveBeenCalled();
  stream.close();
});

test("a playlist whose codecs the browser can't take is undecodable at once", async () => {
  const { events, stream } = opened();
  await vi.waitFor(() => expect(made[0]?.calls).toContain("attachMedia"));
  made[0]!.error({ fatal: true, type: "mediaError", details: "manifestIncompatibleCodecsError" });
  expect(made[0]!.calls).not.toContain("recoverMediaError");
  expect(events.onUndecodable).toHaveBeenCalledWith("manifestIncompatibleCodecsError");
  stream.close();
});

test("any other fatal error fails", async () => {
  const { events, stream } = opened();
  await vi.waitFor(() => expect(made[0]?.calls).toContain("attachMedia"));
  made[0]!.error({ fatal: false, type: "mediaError", details: "bufferStalledError" });
  made[0]!.error({ fatal: true, type: "networkError", details: "manifestLoadError" });
  expect(events.onFailed).toHaveBeenCalledWith("manifestLoadError");
  expect(events.onUndecodable).not.toHaveBeenCalled();
  stream.close();
});

test("a media error that comes back but isn't the picture refused fails", async () => {
  const { events, stream } = opened();
  await vi.waitFor(() => expect(made[0]?.calls).toContain("attachMedia"));
  made[0]!.error({ fatal: true, type: "mediaError", details: "fragParsingError" });
  made[0]!.error({ fatal: true, type: "mediaError", details: "fragParsingError" });
  expect(events.onFailed).toHaveBeenCalledWith("fragParsingError");
  expect(events.onUndecodable).not.toHaveBeenCalled();
  stream.close();
});

/** The browser's own HLS, without Media Source (an older iPhone's Safari), its error `code`. */
function nativeFailing(code: number) {
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("maybe");
  const video = document.createElement("video");
  Object.defineProperty(video, "error", { value: { code, message: "" } });
  const events = streamEvents();
  const stream = playHls(video, "/api/v1/live/streams/k/index.m3u8", events, 0);
  video.dispatchEvent(new Event("error"));
  return { events, stream };
}

test("the browser's own HLS asks for a smaller picture when it can't decode one", async () => {
  const fetched = vi.fn(async () => new Response("#EXTM3U"));
  vi.stubGlobal("fetch", fetched);
  for (const code of [3, 4]) {
    const { events, stream } = nativeFailing(code);
    expect(made).toHaveLength(0);
    // Its own words, none here: the card says its own line.
    await vi.waitFor(() => expect(events.onUndecodable).toHaveBeenCalledWith(""));
    expect(events.onFailed).not.toHaveBeenCalled();
    stream.close();
  }
  // A decode error needs no second look; a source not taken asks the playlist again.
  expect(fetched).toHaveBeenCalledOnce();

  // A playlist that doesn't load, said as a source not taken, fails.
  fetched.mockResolvedValueOnce(new Response("", { status: 404 }));
  {
    const { events, stream } = nativeFailing(4);
    await vi.waitFor(() => expect(events.onFailed).toHaveBeenCalledOnce());
    expect(events.onUndecodable).not.toHaveBeenCalled();
    stream.close();
  }

  // A network error fails, as ever.
  const { events, stream } = nativeFailing(2);
  expect(events.onFailed).toHaveBeenCalledOnce();
  expect(events.onUndecodable).not.toHaveBeenCalled();
  stream.close();
});
