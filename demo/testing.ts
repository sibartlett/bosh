// What the demo's tests share: its media as the build would index it, its addresses, storage and a clock.
import { setSystemTime } from "bun:test";
import media from "./media.json";
import { liveLineup } from "./schedule";

export const assets = Object.fromEntries(
  media.map(({ id }) => [
    id,
    {
      duration: 100_000,
      width: 1280,
      height: 720,
      segments: liveLineup.includes(id) ? Array(50).fill(2000) : undefined,
      previews: id === "spring" ? { interval: 2000, width: 320, height: 180, count: 50, sheets: 1 } : undefined,
    },
  ]),
);
export const url = (path: string) => `https://demo.example/api/v1${path}`;

/** Runs `run` with `kept` as the browser's storage. */
export async function withStorage(kept: Map<string, string>, run: () => Promise<void>) {
  const before = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: {
      getItem: (key: string) => kept.get(key) ?? null,
      setItem: (key: string, value: string) => kept.set(key, value),
    },
  });
  try {
    await run();
  } finally {
    if (before) Object.defineProperty(globalThis, "localStorage", before);
    else Reflect.deleteProperty(globalThis, "localStorage");
  }
}

/** Runs `run` with a clock it moves on by `later(ms)` from its start, and with storage. */
export async function timed(run: (later: (ms: number) => void) => Promise<void>, start = Date.now()) {
  try {
    setSystemTime(new Date(start));
    await withStorage(new Map(), () => run((ms) => setSystemTime(new Date(start + ms))));
  } finally {
    setSystemTime();
  }
}
