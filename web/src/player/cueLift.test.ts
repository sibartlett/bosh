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

  it("places the cues showing or about to, not a film's every one, and the rest as it gets to them", () => {
    const { video, controls } = stage(1000, 880);
    const cues = Array.from({ length: 1500 }, (_, n) => ({ ...cue(), startTime: n * 4, endTime: n * 4 + 3 }));
    const track = Object.assign(new EventTarget(), { cues, activeCues: [] as typeof cues, mode: "showing" });
    Object.defineProperty(video, "textTracks", { value: Object.assign(new EventTarget(), { 0: track, length: 1 }) });
    let now = 2000;
    Object.defineProperty(video, "currentTime", { get: () => now });
    const lifted = () => cues.filter((c) => c.line !== "auto");
    const at = (time: number) => cues[time / 4]!;

    let undo = keepCuesClear(video, controls, true, true);
    expect(at(2000).line).toBe(87.2);
    expect(at(2008).line).toBe(87.2);
    expect(lifted().length).toBeLessThan(15);
    // As it plays on, each is placed before it shows.
    now = 2006;
    video.dispatchEvent(new Event("timeupdate"));
    expect(at(2016).line).toBe(87.2);
    // Sought: at once.
    now = 5000;
    video.dispatchEvent(new Event("seeking"));
    expect(at(5000).line).toBe(87.2);
    // One that started long ago, once the browser says it shows.
    track.activeCues = [at(400)];
    track.dispatchEvent(new Event("cuechange"));
    expect(at(400).line).toBe(87.2);
    track.activeCues = [];
    undo();

    // The controls hide: those here go down; those left raised, before they show again.
    undo = keepCuesClear(video, controls, false, true);
    expect(at(5000).line).toBe("auto");
    expect(at(2000).line).toBe(87.2);
    now = 2000;
    video.dispatchEvent(new Event("seeking"));
    expect(at(2000).line).toBe("auto");
    undo();
    now = 5000;
    video.dispatchEvent(new Event("seeking"));
    expect(lifted()).toContain(at(400));
  });
});
