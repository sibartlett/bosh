import { expect, test } from "vitest";
import { timeSpan } from "./data";

test("a program's times are times alone, across midnight too", () => {
  const at = (h: number, m = 0, day = 27) => new Date(2026, 10, day, h, m).getTime();
  expect(timeSpan(at(20), at(21))).not.toMatch(/2026/);
  expect(timeSpan(at(22), at(0, 30, 28))).toBe(
    `${new Date(at(22)).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })} – ${new Date(at(0, 30, 28)).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })}`,
  );
});
