// The browser's device profile (specs/playback.md#device-profiles): asked of
// the browser, as Safari answers and as Media Source browsers do.
import { afterEach, expect, test, vi } from "vitest";
import { deviceProfile, whyNoStreams } from "./profile";

/** A `<video>` that claims what `plays` lists; Safari's has AirPlay's picker. */
function element(plays: string[], airPlay = false): HTMLVideoElement {
  const video = document.createElement("video");
  if (airPlay) Object.assign(video, { webkitShowPlaybackTargetPicker: () => undefined });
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
  const profile = deviceProfile(element([h264, hls, "video/quicktime"], true));
  expect(profile.containers).toEqual(["mp4", "m4v", "mov"]);
  expect(profile.audio_channels).toBe(6);
});

test("another browser that plays HLS itself (Chrome's) keeps to two channels", () => {
  mse([h264, 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"']);
  const profile = deviceProfile(element([h264, hls]));
  expect(profile.audio_channels).toBe(2);
});

test("a Media Source browser takes no MOV, and two channels", () => {
  mse([h264, 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"']);
  const profile = deviceProfile(element([h264]));
  expect(profile.containers).not.toContain("mov");
  expect(profile.audio_channels).toBe(2);
});

test("streams take Opus only where the browser plays it in MP4, not in WebM alone", () => {
  const aac = 'audio/mp4; codecs="mp4a.40.2"';
  const webm = 'audio/webm; codecs="opus"';
  const mp4 = 'audio/mp4; codecs="opus"';
  // An older Safari: files with Opus play, streams get it converted.
  const older = deviceProfile(element([h264, hls, aac, webm], true));
  expect(older.audio_decode).toContain("opus");
  expect(older.hls?.audio).toEqual(["aac"]);
  expect(deviceProfile(element([h264, hls, aac, webm, mp4], true)).hls?.audio).toEqual(["opus", "aac"]);
  // Elsewhere Media Source is asked, not the element.
  const mseHls = 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"';
  mse([mseHls, aac, webm]);
  expect(deviceProfile(element([h264, webm, mp4])).hls?.audio).toEqual(["aac"]);
  mse([mseHls, aac, webm, mp4]);
  expect(deviceProfile(element([h264, webm])).hls?.audio).toEqual(["opus", "aac"]);
});

test("streams take what their own player does: hls.js or Safari", () => {
  const eac3 = 'audio/mp4; codecs="ec-3"';
  const ac3 = 'audio/mp4; codecs="ac-3"';
  expect(deviceProfile(element([h264, hls, eac3, ac3], true)).hls?.audio).toEqual(["eac3", "ac3", "aac"]);
  // hls.js takes no E-AC-3 in MPEG-TS, though Media Source plays it, nor AC-3 the element alone plays.
  mse(['video/mp4; codecs="avc1.42E01E,mp4a.40.2"', eac3, 'audio/mp4; codecs="mp3"']);
  const hlsJs = deviceProfile(element([h264, eac3, ac3, "audio/mpeg"]));
  expect(hlsJs.audio_decode).toEqual(expect.arrayContaining(["eac3", "ac3", "mp3"]));
  expect(hlsJs.hls?.audio).toEqual(["mp3", "aac"]);
});

test("MP3 is copied into fMP4 only where the browser takes it there, and into MPEG-TS as before", () => {
  const mseHls = 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"';
  // What browsers say of MP3 in MP4 by its own name, and by the one the server's playlist gives it.
  const claimed = 'audio/mp4; codecs="mp3"';
  const taken = 'audio/mp4; codecs="mp4a.40.34"';
  const sends = (native: boolean, ...types: string[]) => {
    mse(native ? [] : [mseHls, ...types]);
    return deviceProfile(element([h264, "audio/mpeg", ...(native ? [hls, ...types] : [])])).hls;
  };
  for (const native of [true, false]) {
    expect(sends(native, "audio/mpeg", claimed)).toMatchObject({ audio: ["mp3", "aac"], fmp4_audio: ["aac"] });
    expect(sends(native, "audio/mpeg", taken)).toMatchObject({ audio: ["mp3", "aac"], fmp4_audio: ["mp3", "aac"] });
  }
});

test("why no stream plays: no Media Source Extensions, or none of the formats, and nothing where either way plays them", () => {
  const streamed = 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"';
  vi.stubGlobal("MediaSource", undefined);
  expect(whyNoStreams(element([h264]))).toBe("mse");
  expect(deviceProfile(element([h264])).hls).toBeNull();
  // One that plays HLS itself needs neither.
  expect(whyNoStreams(element([h264, hls]))).toBeNull();
  mse(['video/webm; codecs="vp9"']);
  expect(whyNoStreams(element([h264]))).toBe("formats");
  mse([streamed]);
  expect(whyNoStreams(element([h264]))).toBeNull();
  expect(deviceProfile(element([h264])).hls).not.toBeNull();
});
