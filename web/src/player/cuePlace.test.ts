import { afterEach, describe, expect, it, vi } from "vitest";
import { parseCues, type Cue } from "../subtitles";
import { cueFor, CUES_CHANGED, keepCuesClear } from "./cueLift";
import { across, boxOf, readPlace, type Box, type CuePlace } from "./cuePlace";

describe("where a file puts a cue", () => {
  it("is read from its settings, one that isn't a setting passed over", () => {
    expect(readPlace("line:0")).toMatchObject({ line: 0, percent: false });
    expect(readPlace("line:-3 align:left")).toMatchObject({ line: -3, align: "left" });
    expect(readPlace("line:12.5%,end position:20%,line-left size:40% align:end")).toEqual({
      line: 12.5,
      percent: true,
      lineAlign: "end",
      position: 20,
      positionAlign: "left",
      size: 40,
      align: "end",
    });
    // As files made to an earlier draft have it.
    expect(readPlace("line:0 align:middle")).toMatchObject({ align: "center" });
    expect(readPlace("position:50%,line-left")).toMatchObject({ position: 50, positionAlign: "left" });
    expect(readPlace("line:0 line:-5% line:140% position:x size:0% align:top colour:red :")).toEqual(
      readPlace("line:0"),
    );
  });

  it("is none where cues go by themselves, and for what isn't drawn as such", () => {
    for (const settings of ["", "align:center", "align:middle position:50% size:100%", "line:top", "size:80px"])
      expect(readPlace(settings), settings).toBeUndefined();
    expect(readPlace("vertical:rl line:0")).toBeUndefined();
    expect(readPlace("region:fred align:left")).toBeUndefined();
  });

  it("comes with the cues of a file as it's served", () => {
    const vtt =
      "WEBVTT\n\nSTYLE\n::cue { color: lime }\n\nsign\n00:01.000 --> 00:02.000 line:0\nHARBOR\n\n" +
      "00:01.000 --> 00:02.000\nSaid\n\n00:00:03.000 --> 00:00:04.000   position:10%  align:start \nLeft\n";
    expect(parseCues(vtt).map(({ text, place }) => [text, place?.line, place?.position, place?.align])).toEqual([
      ["HARBOR", 0, null, "center"],
      ["Said", undefined, undefined, undefined],
      ["Left", null, 10, "start"],
    ]);
  });

  it("is so far across, by its lines' side", () => {
    const at = (settings: string, text = "x") => across(readPlace(settings)!, text);
    expect(at("align:left")).toEqual({ align: "left", anchor: 0 });
    expect(at("align:right")).toEqual({ align: "right", anchor: 100 });
    expect(at("position:20%")).toEqual({ align: "center", anchor: 20 });
    // A box 40% wide from 20%: its middle, and its right.
    expect(at("position:20%,line-left size:40%")).toEqual({ align: "center", anchor: 40 });
    expect(at("position:20%,line-left size:40% align:right").anchor).toBe(60);
    // A box that would go off the picture is as wide as there's room for.
    expect(at("position:80%,line-left size:40% align:right").anchor).toBe(100);
    // Text's start is at its own side.
    expect(at("align:start position:0%").align).toBe("left");
    expect(at("align:start", "<i>שלום</i>").align).toBe("right");
    expect(at("align:end", "«مرحبا»").align).toBe("left");
  });
});

describe("its box", () => {
  const picture: Box = { top: 0, bottom: 1000, left: 0, right: 2000 };
  const safe: Box = { top: 50, bottom: 950, left: 100, right: 1900 };
  const put = (settings: string, more: { height?: number; width?: number; room?: Box; taken?: Box[] } = {}) => {
    const place = readPlace(settings) as CuePlace & { line: number };
    const size = { width: more.width ?? 400, height: more.height ?? 40, line: 40 };
    const { top, left } = boxOf(place, across(place, "x"), size, picture, safe, more.room ?? safe, more.taken ?? []);
    return { top, left };
  };

  it("is where the file says, inside the picture's safe area", () => {
    expect(put("line:0")).toEqual({ top: 50, left: 800 });
    expect(put("line:50%,center")).toEqual({ top: 480, left: 800 });
    expect(put("line:90%,end align:left")).toEqual({ top: 860, left: 100 });
    expect(put("line:100% align:right")).toEqual({ top: 910, left: 1500 });
    // Lines, from the top and from the foot, a taller cue kept on the picture.
    expect(put("line:2").top).toBe(130);
    expect(put("line:-1").top).toBe(910);
    expect(put("line:-1", { height: 80 }).top).toBe(870);
  });

  it("is clear of the controls, over them where there's no room else", () => {
    const room = { ...safe, top: 90, bottom: 860 };
    expect(put("line:0", { room }).top).toBe(90);
    expect(put("line:-1", { room }).top).toBe(820);
    expect(put("line:0", { room: { ...safe, top: 90, bottom: 100 } }).top).toBe(90);
  });

  it("is clear of others beside it, toward the middle", () => {
    const at = (top: number, left = 800, right = 1200): Box => ({ top, bottom: top + 40, left, right });
    expect(put("line:0", { taken: [at(50)] }).top).toBe(91);
    expect(put("line:0", { taken: [at(91), at(50)] }).top).toBe(132);
    expect(put("line:-1", { taken: [at(910)] }).top).toBe(869);
    // Not of one at the other side.
    expect(put("line:0 align:left", { taken: [at(50, 1500, 1900)] }).top).toBe(50);
    // Up, where there's none left below.
    const room = { ...safe, bottom: 300 };
    expect(put("line:20%", { room, taken: [at(200, 0, 2000), at(241, 0, 2000)] }).top).toBe(159);
  });
});

describe("on the video", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  /** A film of `shape`, in a frame 2000 by 1000 px at the window's top, with a title and controls over it; each line of a cue 40 px. */
  function playing(vtt: string, shape = [2000, 1000]) {
    vi.stubGlobal(
      "VTTCue",
      class {
        line: number | "auto" = "auto";
        snapToLines = true;
        position: number | "auto" = "auto";
        size = 100;
        align = "center";
        constructor(
          readonly startTime: number,
          readonly endTime: number,
          readonly text: string,
        ) {}
        getCueAsHTML() {
          return document.createTextNode(this.text);
        }
      },
    );
    const player = document.createElement("section");
    player.className = "player";
    player.innerHTML = `<div class="p-frame"><video></video></div><div class="p-top"></div><div class="p-bottom"></div>`;
    const video = player.querySelector("video")!;
    Object.defineProperties(video, { videoWidth: { value: shape[0] }, videoHeight: { value: shape[1] } });
    const controls = player.querySelector<HTMLElement>(".p-bottom")!;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const lines = (this.textContent ?? "").split("\n");
      if (this.className === "p-top") return { top: 0, bottom: 72 } as DOMRect;
      if (this === controls) return { top: 880 } as DOMRect;
      if (this === video || this.className === "p-frame")
        return { top: 0, bottom: 1000, left: 0, width: 2000, height: 1000 } as DOMRect;
      return { width: Math.max(...lines.map((line) => line.length)) * 20, height: lines.length * 40 } as DOMRect;
    });
    const track = Object.assign(new EventTarget(), { cues: [] as VTTCue[], activeCues: [], mode: "showing" });
    const drawn: string[] = [];
    Object.defineProperty(track, "mode", {
      get: () => drawn.at(-1) ?? "showing",
      set: (mode: string) => drawn.push(mode),
    });
    const show = (cues: Cue[]) => {
      track.cues = cues.map((cue) => cueFor(track as unknown as TextTrack, cue));
      video.dispatchEvent(new Event(CUES_CHANGED));
    };
    Object.defineProperty(video, "textTracks", { value: Object.assign(new EventTarget(), { 0: track, length: 1 }) });
    let now = 0;
    Object.defineProperty(video, "currentTime", { get: () => now });
    return {
      video,
      controls,
      track,
      /** Each mode its track was set to: hidden and shown again, its cues are drawn again. */
      drawn,
      show,
      load: () => show(parseCues(vtt)),
      to: (at: number) => {
        now = at;
        video.dispatchEvent(new Event("timeupdate"));
      },
      /** Each cue's place, as the browser is told it. */
      told: () => track.cues.map((c) => [c.text, c.line, c.snapToLines, c.position, c.align].map(String).join(" ")),
    };
  }

  const SIGNS =
    "WEBVTT\n\n00:01.000 --> 00:05.000 line:0\nHARBOR\n\n00:01.000 --> 00:05.000\nSaid\n\n00:02.000 --> 00:05.000 line:0 align:left\nOPEN\n";

  it.each([false, true])("a sign is at the top, and dialogue where it goes by itself (one by one: %s)", (oneByOne) => {
    const { video, controls, load, told } = playing(SIGNS);
    const undo = keepCuesClear(video, controls, false, null, oneByOne);
    load();
    expect(told()).toEqual(["HARBOR 5 false 50 center", "Said auto true auto center", "OPEN 5 false 5 left"]);
    undo();
    expect(video.parentElement!.querySelector(".p-cue-ruler")).toBeNull();
  });

  it("the controls cover neither, in a browser whose cues move together too", () => {
    const { video, controls, load, told, to, drawn } = playing(SIGNS);
    const undo = keepCuesClear(video, controls, true, null, false);
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("128px");
    load();
    // Under the title; above the buttons, each by itself, so the sign isn't raised with what's said.
    expect(told()).toEqual(["HARBOR 8 false 50 center", "Said 83.2 false auto center", "OPEN 8 false 5 left"]);
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("0px");
    undo();
    // The controls hide.
    to(1);
    drawn.length = 0;
    keepCuesClear(video, controls, false, null, false);
    expect(told()).toEqual(["HARBOR 5 false 50 center", "Said auto true auto center", "OPEN 5 false 5 left"]);
    // Those showing are drawn again where they are now, once.
    expect(drawn).toEqual(["hidden", "showing"]);
  });

  it("a sign is on the picture, not on the bars beside or above it", () => {
    const wide = playing("WEBVTT\n\n00:00.000 --> 00:05.000 line:0\nHARBOR\n", [2000, 800]);
    keepCuesClear(wide.video, wide.controls, false, null, false);
    wide.load();
    // 100 px of bar, then a twentieth of the picture's 800.
    expect(wide.told()).toEqual(["HARBOR 14 false 50 center"]);
    vi.restoreAllMocks();
    const old = playing("WEBVTT\n\n00:00.000 --> 00:05.000 line:0 align:left\nHARBOR\n", [1200, 1000]);
    keepCuesClear(old.video, old.controls, false, null, false);
    old.load();
    expect(old.told()).toEqual(["HARBOR 5 false 23 left"]);
  });

  it("lines that roll up keep apart, and one being read stays where it is", () => {
    const vtt =
      "WEBVTT\n\n00:00.000 --> 00:02.100 line:80%\none\n\n00:02.000 --> 00:04.100 line:80%\none\ntwo\n\n00:04.000 --> 00:06.000 line:80%\ntwo\nthree\n";
    const { video, controls, load, told, to } = playing(vtt);
    keepCuesClear(video, controls, false, null, false);
    load();
    const lines = () => told().map((said) => Number(/ ([\d.]+) false/.exec(said)![1]));
    const first = lines();
    expect(first[0]).toBe(80);
    // Two lines of 40 over the one, a pixel between.
    expect(first[1]).toBe(71.9);
    for (const at of [1, 2.05, 3, 4.05, 5]) to(at);
    expect(lines()).toEqual(first);
  });

  it("two at the sides share a line while the controls show too, unless their boxes would touch", () => {
    const beside = (words: string) =>
      `WEBVTT\n\n00:00.000 --> 00:05.000 align:left\n${words}\n\n00:00.000 --> 00:05.000 align:right\n${words}\n`;
    const { video, controls, show, told } = playing("");
    keepCuesClear(video, controls, true, null, false);
    const lines = () => told().map((said) => Number(/ ([\d.]+) false/.exec(said)![1]));
    show(parseCues(beside("x".repeat(44))));
    expect(lines()).toEqual([83.2, 83.2]);
    // 900 px each fit in the 1800, but not with room to spare.
    show(parseCues(beside("x".repeat(45))));
    expect(lines()).toEqual([83.2, 79.1]);
  });

  it("a line too long at the person's size stays on the picture", () => {
    const { video, controls, load, track } = playing(
      `WEBVTT\n\n00:00.000 --> 00:05.000 line:10% position:90%\n${"x".repeat(60)}\n`,
    );
    keepCuesClear(video, controls, false, null, false);
    load();
    // 1200 px wide and 10 to spare, in the 1800 that are safe: its right at 95%.
    expect(track.cues[0]).toMatchObject({ line: 10, position: 64.75, size: 60.5, align: "center" });
  });

  it("another track with places keeps to them, chosen while the controls show", () => {
    const { video, controls, load, show, told, track } = playing(SIGNS);
    keepCuesClear(video, controls, true, null, false);
    load();
    // The one before is off, and the other's cues are yet to load.
    const other = Object.assign(new EventTarget(), { cues: [], activeCues: [], mode: "showing" });
    const tracks = video.textTracks as unknown as EventTarget & Record<number, unknown>;
    tracks[0] = other;
    tracks.dispatchEvent(new Event("addtrack"));
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("128px");
    tracks[0] = track;
    show(parseCues(SIGNS));
    expect(told()[0]).toBe("HARBOR 8 false 50 center");
    expect(video.style.getPropertyValue("--p-cue-lift")).toBe("0px");
  });

  it("on a TV, a line is measured as wide as it's drawn, zoomed", () => {
    const { video, controls, load } = playing(`WEBVTT\n\n00:00.000 --> 00:05.000 line:0\n${"x".repeat(60)}\n`);
    Object.defineProperty(video.parentElement, "offsetHeight", { value: 500 });
    const widths: string[] = [];
    vi.spyOn(HTMLElement.prototype, "append").mockImplementation(function (this: HTMLElement, ...nodes) {
      for (const node of nodes) if (node instanceof HTMLElement) widths.push(node.style.width);
      for (const node of nodes) this.appendChild(node as Node);
    });
    keepCuesClear(video, controls, false, null, false);
    load();
    // The 1800 px that are safe but 10 to spare, half as many before the zoom.
    expect(widths).toContain("895px");
  });

  it("a sign goes round the buttons in the middle: a phone's, and the big Play while it's paused", () => {
    const sign = "WEBVTT\n\n00:00.000 --> 00:05.000 line:48%\nHARBOR\n";
    const { video, controls, load, show, told } = playing(sign);
    const middle = document.createElement("div");
    middle.className = "p-center";
    middle.innerHTML = "<button></button><button></button>";
    video.closest(".player")!.append(middle);
    const [step, big] = Array.from(middle.children) as HTMLElement[];
    const drawn = vi.mocked(HTMLElement.prototype.getBoundingClientRect).getMockImplementation()!;
    let phone = false;
    vi.mocked(HTMLElement.prototype.getBoundingClientRect).mockImplementation(function (this: HTMLElement) {
      if (this === big) return { top: 460, bottom: 540, left: 960, right: 1040 } as DOMRect;
      if (this === step) return (phone ? { top: 470, bottom: 530, left: 860, right: 920 } : {}) as DOMRect;
      return drawn.call(this);
    });
    let paused = false;
    Object.defineProperty(video, "paused", { get: () => paused });
    keepCuesClear(video, controls, true, null, false);
    load();
    expect(told()).toEqual(["HARBOR 48 false 50 center"]);
    paused = true;
    video.dispatchEvent(new Event("pause"));
    expect(told()).toEqual(["HARBOR 41.9 false 50 center"]);
    // Then it stays where it's read.
    paused = false;
    video.dispatchEvent(new Event("play"));
    expect(told()).toEqual(["HARBOR 41.9 false 50 center"]);
    load();
    expect(told()).toEqual(["HARBOR 48 false 50 center"]);
    phone = true;
    dispatchEvent(new Event("resize"));
    expect(told()).toEqual(["HARBOR 41.9 false 50 center"]);
    // Two that fill the picture below the title, with no room for the buttons too: clear of each other, over those.
    const tall = Array.from({ length: 9 }, (_, i) => `line ${i}`).join("\n");
    show(parseCues(`WEBVTT\n\n00:00.000 --> 00:05.000 line:0\n${tall}\n\n00:00.000 --> 00:05.000 line:0\n${tall}.\n`));
    expect(told().map((said) => / ([\d.]+) false/.exec(said)![1])).toEqual(["8", "44.1"]);
  });

  it("pausing leaves a sign where it is, though the one above it has ended", () => {
    const { video, controls, load, told, to } = playing(
      "WEBVTT\n\n00:00.000 --> 00:02.000 line:0\nA\n\n00:01.000 --> 00:09.000 line:0\nB\n",
    );
    keepCuesClear(video, controls, true, null, false);
    load();
    for (const at of [1, 3]) to(at);
    expect(told()[1]).toBe("B 12.1 false 50 center");
    video.dispatchEvent(new Event("pause"));
    expect(told()[1]).toBe("B 12.1 false 50 center");
  });

  it("what's at the bottom right goes under Skip intro no more than under the controls", () => {
    const { video, controls, show, told } = playing("");
    const corner = document.createElement("div");
    corner.className = "p-cornered";
    corner.innerHTML = "<button></button>";
    video.closest(".player")!.append(corner);
    const drawn = vi.mocked(HTMLElement.prototype.getBoundingClientRect).getMockImplementation()!;
    let shown = true;
    vi.mocked(HTMLElement.prototype.getBoundingClientRect).mockImplementation(function (this: HTMLElement) {
      if (this !== corner.firstElementChild) return drawn.call(this);
      return (shown ? { top: 930, bottom: 980, left: 1800, right: 1970 } : {}) as DOMRect;
    });
    const vtt = "WEBVTT\n\n00:00.000 --> 00:05.000 align:right\nCREDITS\n\n00:00.000 --> 00:05.000 align:left\nLEFT\n";
    keepCuesClear(video, controls, false, null, false);
    show(parseCues(vtt));
    expect(told()).toEqual(["CREDITS 88.9 false 95 right", "LEFT 96 false 5 left"]);
    // Gone: where cues go by themselves.
    shown = false;
    dispatchEvent(new Event("resize"));
    expect(told()).toEqual(["CREDITS auto true 95 right", "LEFT auto true 5 left"]);
  });

  it("in a picture-in-picture window it's placed by the window's size, with no control over it", () => {
    const { video, controls, load, told } = playing(SIGNS);
    keepCuesClear(video, controls, true, 200, false);
    load();
    expect(told()[0]).toBe("HARBOR 5 false 50 center");
    expect(told()[1]).toBe("Said auto true auto center");
  });

  it("in that window what's said wraps as the window has it, and a sign keeps clear of every line", () => {
    const { video, controls, load } = playing(SIGNS);
    const widths: string[] = [];
    vi.spyOn(HTMLElement.prototype, "append").mockImplementation(function (this: HTMLElement, ...nodes) {
      for (const node of nodes) if (node instanceof HTMLElement) widths.push(node.style.width);
      for (const node of nodes) this.appendChild(node as Node);
    });
    keepCuesClear(video, controls, true, 200, false);
    load();
    // Twice as wide as it's tall, as the picture is.
    expect(widths).toContain("400px");
  });
});
