import { expect, test } from "vitest";
import { addCues, parseCues, subtitleLabel, type Shown, type SubtitleTrack } from "./subtitles";

const track = (given: Partial<SubtitleTrack>): SubtitleTrack => ({
  id: 2,
  codec: "subrip",
  language: null,
  title: null,
  forced: false,
  default: false,
  hearing_impaired: false,
  commentary: false,
  picture: false,
  external: false,
  ...given,
});

test("a subtitle file beside the video says so", () => {
  expect(subtitleLabel(track({ language: "en", external: true }))).toBe("English · File");
  expect(subtitleLabel(track({ id: 573_829_104, codec: "subrip", external: true }))).toBe("SRT · File");
  expect(subtitleLabel(track({ id: 12_345_678, codec: "hdmv_pgs_subtitle", external: true }))).toBe("PGS · File");
  expect(subtitleLabel(track({ id: 573_829_104, codec: "dvb_subtitle", external: true }))).toBe("Subtitles · File");
});

test("a track is named by its language, then its title and flags, said once", () => {
  expect(subtitleLabel(track({ language: "eng" }))).toBe("English");
  expect(subtitleLabel(track({ language: "eng", title: "English" }))).toBe("English");
  // A title in capitals made in Turkish, its i a dotted İ, names its language too.
  expect(subtitleLabel(track({ language: "eng", title: "ENGLİSH" }))).toBe("English");
  expect(subtitleLabel(track({ language: "eng", title: "Commentary" }))).toBe("English · Commentary");
  expect(subtitleLabel(track({ language: "eng", title: "English SDH", hearing_impaired: true }))).toBe(
    "English · English SDH",
  );
  expect(subtitleLabel(track({ language: "eng", forced: true }))).toBe("English · Forced");
  expect(subtitleLabel(track({ title: "Signs" }))).toBe("Signs");
  expect(subtitleLabel(track({}))).toBe("Track 2");
  expect(subtitleLabel(track({ language: "qqx" }))).toBe("qqx");
});

test("a track's marks are said where its title doesn't say them", () => {
  expect(subtitleLabel(track({ language: "eng", commentary: true }))).toBe("English · Commentary");
  expect(subtitleLabel(track({ language: "eng", title: "Director's commentary", commentary: true }))).toBe(
    "English · Director's commentary",
  );
  expect(subtitleLabel(track({ language: "eng", hearing_impaired: true }))).toBe("English · SDH");
  expect(subtitleLabel(track({ language: "eng", title: "Hard of hearing", hearing_impaired: true }))).toBe(
    "English · Hard of hearing",
  );
  // "SDH" as a word, not inside another.
  expect(subtitleLabel(track({ language: "eng", title: "Sdhfoo", hearing_impaired: true }))).toBe(
    "English · Sdhfoo · SDH",
  );
  // Words end at "_" too, as the server reads them.
  expect(subtitleLabel(track({ language: "eng", title: "English_SDH", hearing_impaired: true }))).toBe(
    "English · English_SDH",
  );
});

test("cues are read from WebVTT, with or without hours, and what isn't a cue is left out", () => {
  const vtt =
    "WEBVTT\r\n\r\nNOTE made by FFmpeg\r\n\r\n1\r\n00:00:01.000 --> 00:00:02.500 line:90%\r\nOne\r\ntwo\r\n\r\n01:00.000 --> 01:01.000\r\nThree\r\n\r\n00:05.000 --> 00:04.000\r\nBackwards\r\n";
  expect(parseCues(vtt)).toEqual([
    { start: 1, end: 2.5, text: "One\ntwo" },
    { start: 60, end: 61, text: "Three" },
  ]);
});

test("cues read again are added once, and one whose text changed replaces the one before", () => {
  const cues: string[] = [];
  const track = {
    addCue: (cue: string) => cues.push(cue),
    removeCue: (cue: string) => cues.splice(cues.indexOf(cue), 1),
  };
  const shown: Shown<string> = new Map();
  const add = (vtt: string) => addCues(track, shown, parseCues(vtt), (cue) => cue.text);
  add("WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n\n00:03.000 --> 00:04.000\nI'm go\n");
  add(
    "WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n\n00:03.000 --> 00:04.000\nI'm going\n\n00:05.000 --> 00:06.000\nhome\n",
  );
  expect(cues).toEqual(["Hello", "I'm going", "home"]);
});
