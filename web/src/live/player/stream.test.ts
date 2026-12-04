// The live player's HLS through hls.js (specs/web.md#live-tv): a media
// error is recovered once; one that comes back is a picture the browser
// can't decode, which the player may ask smaller; others fail.
import { afterEach, expect, test, vi } from "vitest";
import { playHls, type StreamEvents } from "./stream";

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
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function opened() {
  vi.stubGlobal("MediaSource", class {});
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  const events: StreamEvents = {
    onWaiting: vi.fn(),
    onMuted: vi.fn(),
    onFrozen: vi.fn(),
    onFailed: vi.fn(),
    onUndecodable: vi.fn(),
  };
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
  const events: StreamEvents = {
    onWaiting: vi.fn(),
    onMuted: vi.fn(),
    onFrozen: vi.fn(),
    onFailed: vi.fn(),
    onUndecodable: vi.fn(),
  };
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
