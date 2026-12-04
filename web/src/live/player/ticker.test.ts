import { afterEach, expect, test, vi } from "vitest";
import { every } from "./ticker";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** A worker whose script never loads: it says so with an error, and never ticks. */
class Unloaded {
  static made: Unloaded[] = [];
  onmessage: (() => void) | null = null;
  onerror: (() => void) | null = null;
  terminated = false;
  constructor() {
    Unloaded.made.push(this);
  }
  postMessage() {}
  terminate() {
    this.terminated = true;
  }
}

test("a worker whose script doesn't load gives way to the page's own timer", () => {
  vi.useFakeTimers();
  vi.stubGlobal("Worker", Unloaded);
  const tick = vi.fn();
  const stop = every(1000, tick);
  const worker = Unloaded.made.at(-1)!;
  vi.advanceTimersByTime(3000);
  expect(tick).not.toHaveBeenCalled();
  worker.onerror?.();
  expect(worker.terminated).toBe(true);
  vi.advanceTimersByTime(3000);
  expect(tick).toHaveBeenCalledTimes(3);
  stop();
  vi.advanceTimersByTime(3000);
  expect(tick).toHaveBeenCalledTimes(3);
});
