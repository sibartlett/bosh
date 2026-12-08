import { expect, test } from "vitest";
import { mbps, mbpsOf } from "./playbackWords";

test("a rate is said in megabits, whole ones without a tenth, and nothing as 0", () => {
  expect(mbpsOf(0)).toBe("0");
  expect(mbpsOf(20)).toBe("0.1");
  expect(mbpsOf(11_808)).toBe("11.8");
  expect(mbpsOf(12_000)).toBe("12");
  expect(mbps(150_400)).toBe("150.4 Mbps");
});

test("a rate that isn't a number is said as nothing", () => {
  expect(mbpsOf(Number.NaN)).toBe("0");
});
