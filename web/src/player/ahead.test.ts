// Reading ahead is asked for once every ten seconds at most for the same start.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetReads, readAhead, shouldAsk } from "./ahead";
import { serve } from "../testing";

beforeEach(() => forgetReads());
afterEach(() => vi.unstubAllGlobals());

test("the same read is asked for once every ten seconds, another at once", () => {
  const heat = { work: "w1" };
  expect(shouldAsk(heat, 0)).toBe(true);
  expect(shouldAsk(heat, 5_000)).toBe(false);
  expect(shouldAsk({ work: "w1", start_ms: 0 }, 5_000)).toBe(true);
  expect(shouldAsk(heat, 10_000)).toBe(true);
});

test("a read refused as too many is asked for again at once; one answered isn't", async () => {
  let status = 429;
  const sent = serve({ "POST /api/v1/play/ahead": () => ({ status }) });
  const reads = () => sent.filter((s) => s.route === "POST /api/v1/play/ahead").length;
  readAhead({ work: "w1" });
  await vi.waitFor(() => expect(reads()).toBe(1));
  // Forgotten once refused.
  await vi.waitFor(() => expect(shouldAsk({ work: "w1" }, Date.now())).toBe(true));
  forgetReads();
  status = 204;
  readAhead({ work: "w1" });
  await vi.waitFor(() => expect(reads()).toBe(2));
  await new Promise((r) => setTimeout(r, 0));
  readAhead({ work: "w1" });
  expect(reads()).toBe(2);
});
