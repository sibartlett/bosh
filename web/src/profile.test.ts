// The browser's device profile (specs/playback.md#device-profiles): asked of
// the browser, as Safari answers and as Media Source browsers do.
import { afterEach, expect, test, vi } from "vitest";
import { deviceProfile } from "./profile";

/** A `<video>` that claims what `plays` lists. */
function element(plays: string[]): HTMLVideoElement {
  const video = document.createElement("video");
  vi.spyOn(video, "canPlayType").mockImplementation((type) => (plays.includes(type) ? "maybe" : ""));
  return video;
}

function mse(supported: string[]) {
  vi.stubGlobal("MediaSource", { isTypeSupported: (type: string) => supported.includes(type) });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const h264 = 'video/mp4; codecs="avc1.42E01E"';
const hls = "application/vnd.apple.mpegurl";

test("a browser that plays QuickTime and HLS itself (Safari) takes MOV files, and 5.1 it mixes down", () => {
  mse([h264]);
  const profile = deviceProfile(element([h264, hls, "video/quicktime"]));
  expect(profile.containers).toEqual(["mp4", "m4v", "mov"]);
  expect(profile.audio_channels).toBe(6);
});

test("a Media Source browser takes no MOV, and two channels", () => {
  mse([h264, 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"']);
  const profile = deviceProfile(element([h264]));
  expect(profile.containers).not.toContain("mov");
  expect(profile.audio_channels).toBe(2);
});
