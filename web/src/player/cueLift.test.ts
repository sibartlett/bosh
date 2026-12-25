import { afterEach, describe, expect, it, vi } from "vitest";
import { CUES_CHANGED, keepCuesClear, liftCue, placesCues, type Liftable } from "./cueLift";

const cue = (line: Liftable["line"] = "auto"): Liftable => ({ line, snapToLines: true });

/**
 * A video `height` px tall in its frame at the window's top, and controls
 * whose top is `top` px down. With `zoom`, as a TV's older browser says it:
 * all but the video, which isn't zoomed, in px that much larger.
 */
function stage(height: number, top: number, zoom = 1) {
  const video = document.createElement("video");
  video.getBoundingClientRect = () => ({ top: 0, bottom: height, height }) as DOMRect;
  const frame = document.createElement("div");
  frame.getBoundingClientRect = () => ({ top: 0, bottom: height / zoom, height: height / zoom }) as DOMRect;
  frame.append(video);
  const controls = document.createElement("div");
  controls.getBoundingClientRect = () => ({ top: top / zoom }) as DOMRect;
  return { video, controls };
}

describe("subtitles clear of the controls (#97)", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("places a cue the browser would by its top, and gives it back as the controls hide", () => {
    const c = cue();
    liftCue(c, 0.8);
    expect(c).toEqual({ line: 80, snapToLines: false });
    liftCue(c, null);
    expect(c).toEqual({ line: "auto", snapToLines: true });
  });

  it("leaves a cue its file placed where the file put it", () => {
    const c = cue(10);
    liftCue(c, 0.8);
    expect(c).toEqual({ line: 10, snapToLines: true });
  });

  it("keeps it on the picture when the controls and what it's over take it all", () => {
    const c = cue();
    liftCue(c, -0.5);
    expect(c.line).toBe(0);
  });

  it("places cues one by one only where there's no text-track box to move: Firefox, not Safari or Chrome", () => {
    const browser = (lineAlign: boolean, box: boolean) => {
      vi.stubGlobal("VTTCue", class {});
      if (lineAlign) Object.assign(VTTCue.prototype, { lineAlign: "start" });
      vi.stubGlobal("CSS", { supports: (rule: string) => box && rule.includes("text-track-container") });
      return placesCues();
    };
    expect(browser(true, false)).toBe(true);
    expect(browser(true, true)).toBe(false);
    expect(browser(false, true)).toBe(false);
  });

  it("stacks cues that show at once above the controls, each by its own height, the first lowest", () => {
    const { video, controls } = stage(1000, 880);
    const heights: Record<string, number> = { one: 40, two: 80, three: 40 };
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return { height: heights[this.textContent ?? ""] ?? 0 } as DOMRect;
    });
    const said = (text: string, startTime: number, endTime: number) => ({
      ...cue(),
      startTime,
      endTime,
      getCueAsHTML: () => document.createTextNode(text),
    });
    const [one, two, three] = [said("one", 1, 3), said("two", 1, 5), said("three", 4, 6)];
    const cues = [one!, two!, three!];
    const track = Object.assign(new EventTarget(), { cues, activeCues: [] as object[], mode: "showing" });
    Object.defineProperty(video, "textTracks", { value: Object.assign(new EventTarget(), { 0: track, length: 1 }) });
    const undo = keepCuesClear(video, controls, true, null, true);
    // 128 px clear, then its own height; the second over the first; the third, once that has gone, in its place.
    const lines = () => cues.map((c) => c.line);
    expect(lines()).toEqual([83.2, 75.1, 83.2]);
    // The first over, the second stays where it's being read, though more cues have come.
    let now = 0;
    Object.defineProperty(video, "currentTime", { get: () => now });
    for (now of [1, 3.5, 4.5]) video.dispatchEvent(new Event("timeupdate"));
    video.dispatchEvent(new Event(CUES_CHANGED));
    expect(lines()).toEqual([83.2, 75.1, 83.2]);
    // Sought there, they're placed as those showing need; the browser may still say one from before shows.
    now = 3.5;
    track.activeCues = [three!];
    video.dispatchEvent(new Event("seeking"));
    expect(lines()).toEqual([83.2, 79.2, 75.1]);
    // Timed later, the first shows again beside the second: it's placed anew, over it.
    for (const c of cues) Object.assign(c, { startTime: c.startTime + 1, endTime: c.endTime + 1 });
    video.dispatchEvent(new Event(CUES_CHANGED));
    expect(lines().slice(0, 2)).toEqual([75.1, 79.2]);
    undo();
    expect(video.parentElement!.querySelector(".p-cue-ruler")).toBeNull();
    vi.restoreAllMocks();
  });

  it("doesn't climb the picture as each cue runs into the next", () => {
    const { video, controls } = stage(1000, 880);
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ height: 40 } as DOMRect);
    const cues = Array.from({ length: 30 }, (_, n) => ({ ...cue(), startTime: n * 2, endTime: n * 2 + 2.1 }));
    const track = Object.assign(new EventTarget(), { cues, activeCues: [], mode: "showing" });
    Object.defineProperty(video, "textTracks", { value: Object.assign(new EventTarget(), { 0: track, length: 1 }) });
    let now = 0;
    Object.defineProperty(video, "currentTime", { get: () => now });
    const undo = keepCuesClear(video, controls, true, null, true);
    for (; now < 60; now += 0.25) video.dispatchEvent(new Event("timeupdate"));
    expect(new Set(cues.map((c) => c.line))).toEqual(new Set([83.2, 79.1]));
    undo();
    vi.restoreAllMocks();
  });

  it("places only so many cues at once, of a file with thousands", () => {
    const { video, controls } = stage(1000, 880);
    const cues = Array.from({ length: 3000 }, () => ({ ...cue(), startTime: 0, endTime: 9 }));
    const track = Object.assign(new EventTarget(), { cues, activeCues: cues, mode: "showing" });
    Object.defineProperty(video, "textTracks", { value: Object.assign(new EventTarget(), { 0: track, length: 1 }) });
    const undo = keepCuesClear(video, controls, true, null, true);
    expect(cues.filter((c) => c.line !== "auto")).toHaveLength(50);
    undo();
    keepCuesClear(video, controls, false, null, true)();
    expect(cues.every((c) => c.line === "auto")).toBe(true);
  });

  it("where there's a text-track box, moves it up whole by the controls' height, in px", () => {
    const { video, controls } = stage(1000, 880);
    const undo = keepCuesClear(video, controls, true, null, false);
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("128px");
    undo();
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("");
    keepCuesClear(video, controls, false, null, false);
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("0px");
  });

  it("moves it as far on a TV, whose older browser measures the zoomed controls in larger px than the video", () => {
    const { video, controls } = stage(1080, 945, 1.5);
    const undo = keepCuesClear(video, controls, true, null, false);
    expect(parseFloat(video.style.getPropertyValue("--p-cue-lift"))).toBeCloseTo(147);
    undo();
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

    let undo = keepCuesClear(video, controls, true, null, true);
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
    // One that started long ago, once the browser says it shows: over the one there.
    track.activeCues = [at(400)];
    track.dispatchEvent(new Event("cuechange"));
    expect(at(400).line).toBe(87.1);
    track.activeCues = [];
    undo();

    // The controls hide: those here go down; those left raised, before they show again.
    undo = keepCuesClear(video, controls, false, null, true);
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
