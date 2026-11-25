import { expect, test } from "vitest";
import { Measurer } from "./measure";

test("waits are counted with what was loaded ahead, and a wait under way says how long so far", () => {
  const m = new Measurer();
  m.waiting(1_000, 200);
  m.playing(3_500);
  m.waiting(5_000, null);
  expect(m.take(6_000)).toMatchObject({
    waits: [{ duration_ms: 2_500, ahead_ms: 200 }],
    waiting: { duration_ms: 1_000, ahead_ms: null },
  });
  m.interrupted();
  expect(m.take(7_000)).toMatchObject({ waits: [], waiting: null });
});

test("delivery is video loaded a second, once there are 5 seconds of it", () => {
  const m = new Measurer();
  m.sample(0, 10, 20);
  m.sample(4_000, 14, 22);
  expect(m.take(4_000).delivery).toBeNull();
  m.sample(10_000, 20, 25);
  const taken = m.take(10_000);
  expect(taken.delivery).toBeCloseTo(0.5);
  expect(taken.buffered_ms).toBe(5_000);
});

test("downloads and dropped frames are counted between reports", () => {
  const m = new Measurer();
  m.loaded(1_000_000, 500);
  m.loaded(500_000, 250);
  m.loaded(0, 100);
  m.framesSoFar(100, 1);
  expect(m.take(0).downloaded).toEqual({ bytes: 1_500_000, ms: 750, count: 2 });
  m.framesSoFar(400, 21);
  expect(m.take(1).dropped_frames).toBe(20);
  expect(m.take(2).downloaded).toBeNull();
});

test("frames shown while paused or hidden don't count", () => {
  const m = new Measurer();
  m.framesSoFar(100, 0);
  m.interrupted();
  // Dropped while hidden.
  m.framesSoFar(400, 50);
  m.framesSoFar(700, 51);
  const taken = m.take(0);
  expect(taken.frames).toBe(300);
  expect(taken.dropped_frames).toBe(1);
});
