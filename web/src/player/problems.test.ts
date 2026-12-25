import { expect, test } from "vitest";
import { problemOf, reasonWords, Refusal } from "./problems";

const unavailable = (why: string, message = "This can't play now: the transcoder can't make streams now.") =>
  new Refusal(503, message, "unavailable", { why });

test("why it's unavailable goes by the server's id, not its words", () => {
  expect(problemOf(unavailable("offline"))).toEqual({ kind: "unavailable" });
  expect(problemOf(unavailable("transcoder_down"))).toEqual({ kind: "no-transcoder" });
  // Any other is in the server's words, which come in the language shown.
  expect(problemOf(unavailable("transcoder_busy"))).toEqual({
    kind: "other",
    message: "This can't play now: the transcoder can't make streams now.",
  });
  // Words that once said it no longer decide.
  expect(problemOf(unavailable("every copy's location is offline", "x"))).toEqual({ kind: "other", message: "x" });
});

test("a reason the client knows is in words; another gets something general, never its key", () => {
  expect(reasonWords(["container"])).toEqual(["This browser doesn't open the file's format."]);
  expect(reasonWords(["audio_channels"])).toEqual(["The audio has more channels than this browser plays."]);
  expect(reasonWords(["copy_unreachable"])).toEqual(["The copy asked for is out of reach, so another plays."]);
  // Said once, however many there are.
  expect(reasonWords(["container", "something_new", "another"])).toEqual([
    "This browser doesn't open the file's format.",
    "The server gave a reason this page doesn't know yet. Reloading it may help.",
  ]);
});
