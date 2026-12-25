// Programs too short for words (DESIGN.md#live-tv, "Too short for words"),
// and a logo's plate.
import { fireEvent, render } from "@testing-library/react";
import { expect, onTestFinished, test, vi } from "vitest";
import { ChannelLogo } from "../logo";
import type { ProgramView } from "../watch";
import { clockCenter, unitsOf } from "./Guide";

test("the guide clock stays clear of the channel column and disappears outside the visible hours", () => {
  expect(clockCenter(100, 100, 400, 60)).toBe(130);
  expect(clockCenter(200, 100, 400, 60)).toBe(200);
  expect(clockCenter(399, 100, 400, 60)).toBe(370);
  expect(clockCenter(99, 100, 400, 60)).toBeNull();
  expect(clockCenter(401, 100, 400, 60)).toBeNull();
});

const MIN = 60_000;
const p = (start: number, minutes: number, title = `At ${start}`): ProgramView => ({
  start: start * MIN,
  stop: (start + minutes) * MIN,
  title,
  categories: [],
  live: false,
  movie: false,
  new: false,
});
const window = { from: 0, to: 24 * 60 * MIN };
const shape = (units: ReturnType<typeof unitsOf>) => units.map((u) => u.programs.map((x) => x.title).join("+"));

test("two or more short programs back to back are one run; one alone keeps its cell", () => {
  const programs = [
    p(0, 60, "Long"),
    p(60, 5, "A"),
    p(65, 5, "B"),
    p(70, 5, "C"),
    p(75, 45, "Asia"),
    p(120, 5, "Alone"),
  ];
  expect(shape(unitsOf(programs, window, 5))).toEqual(["Long", "A+B+C", "Asia", "Alone"]);
  const run = unitsOf(programs, window, 5)[1]!;
  expect([run.start, run.stop]).toEqual([60 * MIN, 75 * MIN]);
});

test("a gap ends a run", () => {
  expect(shape(unitsOf([p(0, 5, "A"), p(10, 5, "B")], window, 5))).toEqual(["A", "B"]);
});

test("short is under 56px: under 12 minutes on a phone, under 10 on a TV", () => {
  expect(shape(unitsOf([p(0, 12, "A"), p(12, 12, "B")], window, 5))).toEqual(["A", "B"]);
  expect(shape(unitsOf([p(0, 11, "A"), p(11, 11, "B")], window, 5))).toEqual(["A+B"]);
  expect(shape(unitsOf([p(0, 9, "A"), p(9, 9, "B")], window, 6))).toEqual(["A+B"]);
  expect(shape(unitsOf([p(0, 10, "A"), p(10, 10, "B")], window, 6))).toEqual(["A", "B"]);
});

test("only what's in the window counts, as clipped by it", () => {
  // Begun before the window, five minutes of it in view: short.
  const programs = [p(-55, 60, "Late"), p(5, 5, "Next")];
  expect(shape(unitsOf(programs, { from: 0, to: window.to }, 5))).toEqual(["Late+Next"]);
});

test("a logo sits on the plate the server read, and keeps it where it's drawn without one", () => {
  const { container, rerender } = render(<ChannelLogo id="c1" name="World 24" logo plate="dark" />);
  expect(container.querySelector(".live-logo")?.className).toContain("plate-dark");
  rerender(<ChannelLogo id="c1" name="World 24" logo />);
  expect(container.querySelector(".live-logo")?.className).toContain("plate-dark");
  rerender(<ChannelLogo id="c2" name="Other" logo />);
  expect(container.querySelector(".live-logo")?.className).toContain("plate-mid");
  rerender(<ChannelLogo id="c3" name="Other" logo={false} plate="light" />);
  expect(container.querySelector(".live-logo")?.className).not.toContain("plate-");
  // A view from before the server read it doesn't undo it.
  rerender(<ChannelLogo id="c1" name="World 24" logo plate={null} />);
  expect(container.querySelector(".live-logo")?.className).toContain("plate-dark");
});

test("a logo that's a box has its corners rounded, in every place it's drawn; no other changes", () => {
  // The logos with a gap somewhere along their edge: a round badge, or letters cropped tight.
  const gaps = new Set(["badge", "letters"]);
  let drawn = "";
  const read = vi.fn((_x: number, _y: number, w: number, h: number) => {
    const data = new Uint8ClampedArray(w * h * 4).fill(255);
    if (gaps.has(drawn)) data[5 * 4 + 3] = 0;
    return { data };
  });
  const canvas = vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
    clearRect: () => {},
    drawImage: (img: HTMLImageElement) => (drawn = /channels\/(\w+)\/logo/.exec(img.src)![1]!),
    getImageData: read,
  } as unknown as CanvasRenderingContext2D & ImageBitmapRenderingContext & GPUCanvasContext);
  onTestFinished(() => canvas.mockRestore());
  const loaded = (img: HTMLImageElement, w: number, h: number) => {
    Object.defineProperties(img, {
      naturalWidth: { value: w, configurable: true },
      naturalHeight: { value: h, configurable: true },
    });
    fireEvent.load(img);
  };
  const { container } = render(
    <>
      <ChannelLogo id="box" name="Box" logo plate="panel" />
      <ChannelLogo id="box" name="Box" logo plate="panel" />
      <ChannelLogo id="badge" name="Badge" logo plate="panel" />
      <ChannelLogo id="letters" name="Letters" logo plate="dark" />
      <ChannelLogo id="cutout" name="Its name cut out of a white box" logo plate="dark" />
    </>,
  );
  const images = [...container.querySelectorAll("img")];
  loaded(images[0]!, 160, 100);
  const once = read.mock.calls.length;
  for (const img of images.slice(1)) loaded(img, 160, 100);
  expect(images.map((img) => img.className)).toEqual(["is-box", "is-box", "", "", "is-box"]);
  expect(images[0]!.style.getPropertyValue("--ratio")).toBe("1.6");
  // Once for each channel.
  expect(read).toHaveBeenCalledTimes(4 * once);
  // Drawn again, it's rounded before it loads.
  expect(render(<ChannelLogo id="box" name="Box" logo />).container.querySelector("img")?.className).toBe("is-box");
  // A new logo of another shape for the channel is read as its own.
  gaps.add("box");
  loaded(images[0]!, 500, 100);
  expect(images[0]!.className).toBe("");
});
