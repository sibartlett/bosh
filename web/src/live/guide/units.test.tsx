// Programs too short for words (DESIGN.md#live-tv, "Too short for words"),
// and a logo's plate.
import { render } from "@testing-library/react";
import { expect, test } from "vitest";
import { ChannelLogo } from "../logo";
import type { ProgramView } from "../watch";
import { unitsOf } from "./Guide";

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
  // Said to be unknown (its logo changed): the mid plate, here and where it's drawn without one.
  rerender(<ChannelLogo id="c1" name="World 24" logo plate={null} />);
  expect(container.querySelector(".live-logo")?.className).toContain("plate-mid");
  rerender(<ChannelLogo id="c1" name="World 24" logo />);
  expect(container.querySelector(".live-logo")?.className).toContain("plate-mid");
});
