// The profile a channel is asked for with (specs/live.md#tuning): the raw
// MPEG-TS claims only the sound Media Source Extensions decodes, since
// mpegts.js hands it there.
import { afterEach, expect, test, vi } from "vitest";
import { liveProfile } from "./watch";

/** A `<video>` that claims what `plays` lists, as Safari's claims E-AC-3. */
function element(plays: string[]): HTMLVideoElement {
  const video = document.createElement("video");
  vi.spyOn(video, "canPlayType").mockImplementation((type) => (plays.includes(type) ? "probably" : ""));
  return video;
}

function mse(supported: string[]) {
  vi.stubGlobal("MediaSource", { isTypeSupported: (type: string) => supported.includes(type) });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const h264Aac = 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"';
const aac = 'audio/mp4; codecs="mp4a.40.2"';
const ac3 = 'audio/mp4; codecs="ac-3"';
const eac3 = 'audio/mp4; codecs="ec-3"';

test("the raw stream claims only the sound MSE decodes, so AC-3 and E-AC-3 come converted", () => {
  mse([h264Aac, aac, "audio/mpeg"]);
  const profile = liveProfile(element([ac3, eac3]));
  expect(profile.containers).toContain("ts");
  expect(profile.audio_decode).toEqual(["aac", "aac_latm", "mp3"]);
});

test("AC-3 is claimed where MSE decodes it; E-AC-3 never, which mpegts.js doesn't count as the sound", () => {
  mse([h264Aac, aac, ac3, eac3, 'audio/mp4; codecs="opus"']);
  expect(liveProfile(element([])).audio_decode).toEqual(["aac", "aac_latm", "ac3", "opus"]);
});

test("without MSE there's no raw stream, and the profile is the browser's own", () => {
  vi.stubGlobal("MediaSource", undefined);
  const profile = liveProfile(element([ac3, eac3]));
  expect(profile.containers).not.toContain("ts");
  expect(profile.audio_decode).toEqual(["ac3", "eac3"]);
});
