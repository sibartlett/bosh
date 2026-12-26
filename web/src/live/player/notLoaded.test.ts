// The live player's code not coming (mpegts.js, hls.js): the stream is said
// to have failed, for its card and Try again, not left on its spinner.
import { afterEach, expect, test, vi } from "vitest";
import { serve } from "../../testing";
import { playHls, playTs, type StreamEvents } from "./stream";

vi.mock("hls.js", () => {
  throw new TypeError("Failed to fetch dynamically imported module");
});
vi.mock("mpegts.js", () => {
  throw new TypeError("Failed to fetch dynamically imported module");
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const open = {
  "mpegts.js": (events: StreamEvents) => playTs(document.createElement("video"), "/ts", events, () => true, null),
  "hls.js": (events: StreamEvents) => playHls(document.createElement("video"), "/index.m3u8", events, 0),
};

test.each(["mpegts.js", "hls.js"] as const)(
  "a stream whose %s doesn't come has failed, unless closed",
  async (code) => {
    vi.stubGlobal("MediaSource", class {});
    const sent = serve({ "GET /api/v1/server": () => ({ status: 200, body: { version: "0.1.0" } }) });
    const events = () => ({
      onWaiting: vi.fn(),
      onMuted: vi.fn(),
      onFrozen: vi.fn(),
      onFailed: vi.fn(),
      onUndecodable: vi.fn(),
    });
    const playing = events();
    const stream = open[code](playing);
    await vi.waitFor(() => expect(playing.onFailed).toHaveBeenCalledTimes(1));
    expect(playing.onFailed.mock.calls[0]![0]).toMatch(/^Part of the player couldn't load\./);
    stream.close();
    // Closed as it's found out: nobody is told.
    const closed = events();
    open[code](closed).close();
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    await new Promise((done) => setTimeout(done, 0));
    expect(closed.onFailed).not.toHaveBeenCalled();
  },
);
