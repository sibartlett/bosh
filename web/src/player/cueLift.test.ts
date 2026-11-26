import { describe, expect, it } from "vitest";
import { liftCue, type Liftable } from "./cueLift";

const cue = (line: Liftable["line"] = "auto"): Liftable => ({ line, snapToLines: true, lineAlign: "start" });

describe("subtitles clear of the controls (#97)", () => {
  it("raises a cue the browser places while the controls show, and puts it back as they hide", () => {
    const c = cue();
    liftCue(c, 0.2);
    expect(c).toEqual({ line: 80, snapToLines: false, lineAlign: "end" });
    liftCue(c, 0);
    expect(c).toEqual({ line: "auto", snapToLines: true, lineAlign: "start" });
  });

  it("leaves a cue its file placed where the file put it", () => {
    const c = cue(10);
    liftCue(c, 0.2);
    expect(c).toEqual({ line: 10, snapToLines: true, lineAlign: "start" });
  });

  it("keeps it on the picture when the controls would take most of it", () => {
    const c = cue();
    liftCue(c, 1.5);
    expect(c.line).toBe(10);
  });
});
