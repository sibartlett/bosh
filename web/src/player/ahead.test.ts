// Reading ahead is asked for once every ten seconds at most for the same start.
import { beforeEach, expect, test } from "vitest";
import { forgetReads, shouldAsk } from "./ahead";

beforeEach(() => forgetReads());

test("the same read is asked for once every ten seconds, another at once", () => {
  const heat = { work: "w1" };
  expect(shouldAsk(heat, 0)).toBe(true);
  expect(shouldAsk(heat, 5_000)).toBe(false);
  expect(shouldAsk({ work: "w1", start_ms: 0 }, 5_000)).toBe(true);
  expect(shouldAsk(heat, 10_000)).toBe(true);
});
