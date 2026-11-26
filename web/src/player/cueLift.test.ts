import { describe, expect, it } from "vitest";
import { keepCuesClear, liftCue, type Liftable } from "./cueLift";

const cue = (line: Liftable["line"] = "auto"): Liftable => ({ line, snapToLines: true, lineAlign: "start" });

/** A video `height` px tall at the window's top, and controls whose top is `top` px down. */
function stage(height: number, top: number) {
  const video = document.createElement("video");
  video.getBoundingClientRect = () => ({ top: 0, bottom: height, height }) as DOMRect;
  const controls = document.createElement("div");
  controls.getBoundingClientRect = () => ({ top }) as DOMRect;
  return { video, controls };
}

describe("subtitles clear of the controls (#97)", () => {
  it("anchors a cue the browser places by its bottom above the controls, and puts it back as they hide", () => {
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

  it("where cues can't be anchored by their bottom, moves the text-track box up by the controls' height, in px", () => {
    const { video, controls } = stage(1000, 880);
    const undo = keepCuesClear(video, controls, true, false);
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("128px");
    undo();
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("");
    keepCuesClear(video, controls, false, false);
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("0px");
  });
});
