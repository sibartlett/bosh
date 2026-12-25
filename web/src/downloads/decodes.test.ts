import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetTakenUp, PROFILE, SWITCHED, takeUp } from "../askedAs";
import { deviceId } from "../profile";
import { serve } from "../testing";
import { sayWhatItIs } from "./data";
import { decodesHere, forgetDecodes } from "./decodes";

const HEVC = "hvc1.1.6.L153.B0";
const HEVC10 = "hvc1.2.4.L153.B0";

/** A browser whose Media Capabilities say this of each type. */
function browser(says: (codec: string) => Promise<{ supported: boolean; smooth: boolean }>) {
  const decodingInfo = vi.fn((asked: MediaDecodingConfiguration) =>
    says(/codecs="(.+)"/.exec(asked.video!.contentType)![1]!),
  );
  vi.stubGlobal("navigator", { ...navigator, userAgent: navigator.userAgent, mediaCapabilities: { decodingInfo } });
  return decodingInfo;
}

beforeEach(() => {
  forgetDecodes();
  forgetTakenUp();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("asks of a downloaded file, an MP4 tagged hvc1, once a page; only what plays smoothly counts", async () => {
  const asked = browser(async (codec) => ({ supported: true, smooth: codec === HEVC }));
  expect(await decodesHere()).toEqual(["hevc"]);
  expect(await decodesHere()).toEqual(["hevc"]);
  expect(asked.mock.calls.map(([of]) => [of.type, of.video!.contentType])).toEqual([
    ["file", `video/mp4; codecs="${HEVC}"`],
    ["file", `video/mp4; codecs="${HEVC10}"`],
  ]);
});

test("without Media Capabilities, only what the browser is sure of", async () => {
  vi.stubGlobal("navigator", { userAgent: navigator.userAgent });
  const can = vi.spyOn(HTMLMediaElement.prototype, "canPlayType");
  can.mockImplementation((type) => (type.includes(HEVC) ? "probably" : "maybe"));
  expect(await decodesHere()).toEqual(["hevc"]);
});

test("a browser that never answers is as one that can't say, and the device is still said what it is", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation((type) =>
    type.includes(HEVC10) ? "probably" : "maybe",
  );
  browser(() => new Promise(() => {}));
  const route = `PUT /api/v1/devices/${deviceId()}`;
  const sent = serve({ [route]: () => ({ status: 200, body: {} }) });
  const said = sayWhatItIs();
  await vi.advanceTimersByTimeAsync(3000);
  await said;
  expect(sent.map((s) => [s.route, (s.body as { decodes: string[] }).decodes])).toEqual([[route, ["hevc10"]]]);
});

test("is said for the profile it was begun for: never as the one that has the page once the browser answers", async () => {
  let answer = () => {};
  const held = new Promise<void>((done) => (answer = done));
  browser(() => held.then(() => ({ supported: true, smooth: true })));
  const sent = serve({ [`PUT /api/v1/devices/${deviceId()}`]: () => ({ status: 200, body: {} }) });
  takeUp("p1");
  const said = sayWhatItIs();
  answer();
  await said;
  expect(sent.map((s) => s.headers.get(PROFILE))).toEqual(["p1"]);
  expect(sent[0]!.body).toMatchObject({ keeps_downloads: true, decodes: ["hevc", "hevc10"] });
  const dropped = sayWhatItIs();
  takeUp("p2");
  await expect(dropped).rejects.toMatchObject({ code: SWITCHED });
  expect(sent).toHaveLength(1);
});

test("where nothing is downloaded, nothing of it is asked or said", async () => {
  const asked = browser(async () => ({ supported: true, smooth: true }));
  const sent = serve({ [`PUT /api/v1/devices/${deviceId()}`]: () => ({ status: 200, body: {} }) });
  await sayWhatItIs(deviceId(), false);
  expect(asked).not.toHaveBeenCalled();
  expect(sent[0]!.body).toMatchObject({ keeps_downloads: false, decodes: [] });
});
