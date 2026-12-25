import { expect, test, vi } from "vitest";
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
  label_marks: [],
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
  expect(subtitleLabel(track({ language: "eng", forced: true, label_marks: ["forced"] }))).toBe("English · Forced");
  expect(subtitleLabel(track({ title: "Signs" }))).toBe("Signs");
  expect(subtitleLabel(track({}))).toBe("Track 2");
  expect(subtitleLabel(track({ language: "qqx" }))).toBe("qqx");
});

test("a track's marks are said as the server names them, in its order", () => {
  expect(subtitleLabel(track({ language: "eng", commentary: true, label_marks: ["commentary"] }))).toBe(
    "English · Commentary",
  );
  // The server names no mark its title already says.
  expect(subtitleLabel(track({ language: "eng", title: "Director's commentary", commentary: true }))).toBe(
    "English · Director's commentary",
  );
  expect(
    subtitleLabel(
      track({ language: "eng", forced: true, hearing_impaired: true, label_marks: ["forced", "hearing_impaired"] }),
    ),
  ).toBe("English · Forced · SDH");
  expect(
    subtitleLabel(
      track({ language: "eng", title: "Sdhfoo", hearing_impaired: true, label_marks: ["hearing_impaired"] }),
    ),
  ).toBe("English · Sdhfoo · SDH");
});

test("cues are read from WebVTT, with or without hours, and what isn't a cue is left out", () => {
  const vtt =
    "WEBVTT\r\n\r\nNOTE made by FFmpeg\r\n\r\n1\r\n00:00:01.000 --> 00:00:02.500 line:90%\r\nOne\r\ntwo\r\n\r\n01:00.000 --> 01:01.000\r\nThree\r\n\r\n00:05.000 --> 00:04.000\r\nBackwards\r\n";
  expect(parseCues(vtt)).toEqual([
    { start: 1, end: 2.5, text: "One\ntwo", place: expect.objectContaining({ line: 90, percent: true }) },
    { start: 60, end: 61, text: "Three" },
  ]);
});

/** A text track that keeps its cues' text, and what adds WebVTT to it as it's read. */
function textTrack() {
  const cues: string[] = [];
  const track = {
    addCue: vi.fn((cue: string) => cues.push(cue)),
    removeCue: (cue: string) => cues.splice(cues.indexOf(cue), 1),
  };
  const shown: Shown<string> = new Map();
  return { cues, track, add: (vtt: string) => addCues(track, shown, parseCues(vtt), (cue) => cue.text) };
}

test("what an ASS script draws a sign with isn't shown beside its text: shapes, and copies in other styles", () => {
  const texts = (...said: string[]) =>
    parseCues(`WEBVTT\n\n${said.map((text) => `00:01.000 --> 00:02.000\n${text}\n`).join("\n")}`).map(
      (cue) => cue.text,
    );
  expect(texts("m 0 0 l 100 0 100 100", "<b>m -4.5 0 b 1 2 3 4 5 6 c</b>", "m .5 0l 10 0", "<i>", "HARBOR")).toEqual([
    "HARBOR",
  ]);
  expect(texts("<b>Hello</b>", "Hello ", "Hello\nthere", "Hello there")).toEqual(["<b>Hello</b>", "Hello\nthere"]);
  // Words that only start as a shape does.
  expect(texts("m 0 0 means the start", "n 1", "m")).toEqual(["m 0 0 means the start", "n 1", "m"]);
});

test("the same words in two places are two signs, and in one place a copy", () => {
  const cue = (settings: string) => `00:01.000 --> 00:02.000 ${settings}\nEXIT\n`;
  const read = parseCues(
    `WEBVTT\n\n${["line:0 align:left", "line:0 align:right", "align:left line:0"].map(cue).join("\n")}`,
  );
  expect(read.map((it) => it.place?.align)).toEqual(["left", "right"]);
});

test("cues read again are added once, and one whose text changed replaces the one before", () => {
  const { cues, add } = textTrack();
  add("WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n\n00:03.000 --> 00:04.000\nI'm go\n");
  add(
    "WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n\n00:03.000 --> 00:04.000\nI'm going\n\n00:05.000 --> 00:06.000\nhome\n",
  );
  expect(cues).toEqual(["Hello", "I'm going", "home"]);
});

test("a cue read again at another place is put in again, and one at the same place left", () => {
  const { cues, track, add } = textTrack();
  add("WEBVTT\n\n00:01.000 --> 00:02.000 line:0\nHARBOR\n");
  add("WEBVTT\n\n00:01.000 --> 00:02.000 line:0\nHARBOR\n");
  expect(track.addCue).toHaveBeenCalledTimes(1);
  add("WEBVTT\n\n00:01.000 --> 00:02.000 line:50%\nHARBOR\n");
  expect(track.addCue).toHaveBeenCalledTimes(2);
  expect(cues).toEqual(["HARBOR"]);
});

test("cues that show at exactly the same time are all added, in the file's order", () => {
  const { cues, track, add } = textTrack();
  const together = (...texts: string[]) =>
    add(`WEBVTT\n\n${texts.map((text) => `00:01.000 --> 00:02.000\n${text}\n`).join("\n")}`);
  // One said twice shows once.
  together("Hello", "HARBOR", "Hello");
  expect(cues).toEqual(["Hello", "HARBOR"]);
  // Read again, with one more: those there stay as they are.
  track.addCue.mockClear();
  together("Hello", "HARBOR", "OPEN");
  expect(track.addCue.mock.calls).toEqual([["OPEN"]]);
  // One whose text changed is replaced where it was, not put after the rest.
  together("Hello there", "HARBOR", "OPEN");
  expect(cues).toEqual(["Hello there", "HARBOR", "OPEN"]);
  // One no longer there goes.
  together("Hello there", "HARBOR");
  expect(cues).toEqual(["Hello there", "HARBOR"]);
  // Only so many at once, of a file with thousands.
  together(...Array.from({ length: 3000 }, (_, n) => `Line ${n}`));
  expect(cues).toHaveLength(50);
});
