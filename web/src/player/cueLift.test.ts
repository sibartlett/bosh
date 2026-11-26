import { describe, expect, it } from "vitest";
import { liftCue, type Liftable } from "./cueLift";

const cue = (line: Liftable["line"] = "auto"): Liftable => ({ line, snapToLines: true });

describe("subtitles clear of the controls (#97)", () => {
  it("raises a cue the browser places by whole lines while the controls show, and puts it back as they hide", () => {
    const c = cue();
    liftCue(c, 3);
    expect(c).toEqual({ line: -4, snapToLines: true });
    liftCue(c, 0);
    expect(c).toEqual({ line: "auto", snapToLines: true });
  });

  it("leaves a cue its file placed where the file put it", () => {
    const c = cue(10);
    liftCue(c, 3);
    expect(c).toEqual({ line: 10, snapToLines: true });
  });
});
