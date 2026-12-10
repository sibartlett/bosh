import { describe, expect, it } from "vitest";
import { typedNumber } from "./PlaybackArea";

describe("a number typed for the space", () => {
  it("reads group separators and spaces as nothing", () => {
    expect(typedNumber("1,500")).toBe(1500);
    expect(typedNumber(" 2 000 ")).toBe(2000);
    expect(typedNumber("1.5")).toBe(1.5);
  });

  it("is no number where nothing or words are typed", () => {
    expect(typedNumber("")).toBeNaN();
    expect(typedNumber("lots")).toBeNaN();
  });
});
