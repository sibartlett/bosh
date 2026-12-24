import { afterEach, describe, expect, it, vi } from "vitest";
import { keepCuesClear, liftCue, placesCues, type Liftable } from "./cueLift";

const cue = (line: Liftable["line"] = "auto"): Liftable => ({ line, snapToLines: true });

/** A video `height` px tall at the window's top, and controls whose top is `top` px down. */
function stage(height: number, top: number) {
  const video = document.createElement("video");
  video.getBoundingClientRect = () => ({ top: 0, bottom: height, height }) as DOMRect;
  const controls = document.createElement("div");
  controls.getBoundingClientRect = () => ({ top }) as DOMRect;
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
    document.createElement("div").append(video);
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
    const track = Object.assign(new EventTarget(), { cues, activeCues: [], mode: "showing" });
    Object.defineProperty(video, "textTracks", { value: Object.assign(new EventTarget(), { 0: track, length: 1 }) });
    const undo = keepCuesClear(video, controls, true, true);
    // 128 px clear, then its own height; the second over the first, and the third over that.
    expect(cues.map((c) => c.line)).toEqual([83.2, 75.1, 71]);
    // The first over, the second stays where it's being read, and the third clears it.
    let now = 0;
    Object.defineProperty(video, "currentTime", { get: () => now });
    for (now of [1, 3.5]) video.dispatchEvent(new Event("timeupdate"));
    expect(cues.map((c) => c.line)).toEqual([83.2, 75.1, 71]);
    // Sought there, it's placed as if it had always been alone.
    video.dispatchEvent(new Event("seeking"));
    expect(cues.map((c) => c.line)).toEqual([83.2, 79.2, 75.1]);
    undo();
    expect(video.parentElement!.querySelector(".p-cue-ruler")).toBeNull();
    vi.restoreAllMocks();
  });

  it("where there's a text-track box, moves it up whole by the controls' height, in px", () => {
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
