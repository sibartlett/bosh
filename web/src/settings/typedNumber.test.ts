import { afterEach, describe, expect, it, vi } from "vitest";

// The language shown, as a test sets it.
const shown = vi.hoisted(() => ({ tag: "en-US" }));
vi.mock("../i18n", async (actual) => ({
  ...(await actual<typeof import("../i18n")>()),
  locale: () => shown.tag,
}));

const { typedNumber, writtenNumber } = await import("./PlaybackArea");

afterEach(() => void (shown.tag = "en-US"));

describe("a number typed for the space", () => {
  it("reads group separators and spaces as nothing", () => {
    expect(typedNumber("1,500")).toBe(1500);
    expect(typedNumber(" 2 000 ")).toBe(2000);
    expect(typedNumber("1.5")).toBe(1.5);
  });

  it("reads it as the language shown writes it", () => {
    shown.tag = "de-DE";
    expect(typedNumber("1,5")).toBe(1.5);
    expect(typedNumber("1.500")).toBe(1500);
    expect(writtenNumber(1.5)).toBe("1,5");
  });

  it("reads back what it writes", () => {
    for (const tag of ["en-US", "de-DE", "fr-FR"]) {
      shown.tag = tag;
      for (const n of [1.5, 1500, 0.125]) expect(typedNumber(writtenNumber(n))).toBe(n);
    }
  });

  it("is no number where nothing or words are typed", () => {
    expect(typedNumber("")).toBeNaN();
    expect(typedNumber("lots")).toBeNaN();
  });
});
