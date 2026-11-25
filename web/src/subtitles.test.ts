import { expect, test } from "vitest";
import { parseCues, subtitleLabel, type SubtitleTrack } from "./subtitles";

const track = (given: Partial<SubtitleTrack>): SubtitleTrack => ({
  id: 2,
  codec: "subrip",
  language: null,
  title: null,
  forced: false,
  default: false,
  hearing_impaired: false,
  picture: false,
  ...given,
});

test("a track is named by its language, then its title and flags, said once", () => {
  expect(subtitleLabel(track({ language: "eng" }))).toBe("English");
  expect(subtitleLabel(track({ language: "eng", title: "English" }))).toBe("English");
  expect(subtitleLabel(track({ language: "eng", title: "Commentary" }))).toBe("English · Commentary");
  expect(subtitleLabel(track({ language: "eng", title: "English SDH", hearing_impaired: true }))).toBe("English · English SDH");
  expect(subtitleLabel(track({ language: "eng", forced: true }))).toBe("English · Forced");
  expect(subtitleLabel(track({ title: "Signs" }))).toBe("Signs");
  expect(subtitleLabel(track({}))).toBe("Track 2");
  expect(subtitleLabel(track({ language: "qqx" }))).toBe("qqx");
});

test("cues are read from WebVTT, with or without hours, and what isn't a cue is left out", () => {
  const vtt = "WEBVTT\r\n\r\nNOTE made by FFmpeg\r\n\r\n1\r\n00:00:01.000 --> 00:00:02.500 line:90%\r\nOne\r\ntwo\r\n\r\n01:00.000 --> 01:01.000\r\nThree\r\n\r\n00:05.000 --> 00:04.000\r\nBackwards\r\n";
  expect(parseCues(vtt)).toEqual([
    { start: 1, end: 2.5, text: "One\ntwo" },
    { start: 60, end: 61, text: "Three" },
  ]);
});

test("of WebVTT still being read, a last cue that may be cut short waits for the next fetch", () => {
  const vtt = "WEBVTT\n\n00:01.000 --> 00:02.000\nWhole\n\n01:00.000 --> 01:02.000\nI'm go";
  expect(parseCues(vtt, true)).toEqual([{ start: 1, end: 2, text: "Whole" }]);
  expect(parseCues(`${vtt}ing home\n\n`, true).map((c) => c.text)).toEqual(["Whole", "I'm going home"]);
  expect(parseCues(vtt).map((c) => c.text)).toEqual(["Whole", "I'm go"]);
});
