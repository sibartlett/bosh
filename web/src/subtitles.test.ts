import { expect, test } from "vitest";
import { subtitleLabel, type SubtitleTrack } from "./subtitles";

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
