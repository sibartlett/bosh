import { expect, test } from "vitest";
import { mbps, mbpsOf, playingWords } from "./playbackWords";

test("a rate is said in megabits, whole ones without a tenth, and nothing as 0", () => {
  expect(mbpsOf(0)).toBe("0");
  expect(mbpsOf(20)).toBe("0.1");
  expect(mbpsOf(11_808)).toBe("11.8");
  expect(mbpsOf(12_000)).toBe("12");
  expect(mbps(150_400)).toBe("150.4 Mbps");
});

test("a rate that isn't a number is said as nothing", () => {
  expect(mbpsOf(Number.NaN)).toBe("0");
});

test("a step says its bitrate counts the sound, where Out says the video's own", () => {
  const video = { codec: "h264", copied: false, width: 1280, height: 720, kbps: 3_840, tone_mapped: false };
  const audio = { codec: "aac", copied: false, channels: 2 };
  const output = { segments: "ts" as const, video, audio };
  const step = "4 Mbps 720p";
  expect(playingWords("4m", step, { method: "transcode", output })).toBe("4 Mbps 720p, sound included");
  // Nothing beside it to count, or no bitrate of its own to tell apart.
  expect(playingWords("4m", step, { method: "transcode", output: { ...output, audio: null } })).toBe(step);
  expect(playingWords("4m", step, { method: "transcode" })).toBe(step);
  expect(playingWords("original", "Original", { method: "transcode", output })).toBe("Original");
});
