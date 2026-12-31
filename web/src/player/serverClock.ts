import { api, BACKGROUND, call } from "../api";

/** A time on the server's playback clock, measured against performance.now(). */
export async function sampleOffset(
  signal: AbortSignal,
  sample = readTime,
  roundTrip?: (ms: number) => void,
): Promise<number | null> {
  let shortest = Infinity;
  let offset = null;
  for (let i = 0; i < 3 && !signal.aborted; i++) {
    const start = performance.now();
    const at = await sample(signal).catch(() => NaN);
    const end = performance.now();
    if (!signal.aborted && Number.isFinite(at)) roundTrip?.(end - start);
    if (Number.isFinite(at) && end - start < shortest) {
      shortest = end - start;
      offset = at - (start + end) / 2;
    }
  }
  return offset;
}

async function readTime(signal: AbortSignal) {
  const timer = new AbortController();
  const abort = () => timer.abort();
  const timeout = setTimeout(abort, 2000);
  signal.addEventListener("abort", abort);
  try {
    const time = await call(
      api.GET("/api/v1/time", {
        cache: "no-store",
        signal: timer.signal,
        headers: { [BACKGROUND]: "1" },
      }),
    );
    return time.at_ms;
  } finally {
    signal.removeEventListener("abort", abort);
    clearTimeout(timeout);
  }
}

/** A sleeping computer can suspend its monotonic clock. Discard that mapping
 * on wake, even when a pre-sleep request is still in flight. */
export function followClock(changed: (offset: number | null) => void, roundTrip?: (ms: number) => void) {
  let batch = new AbortController();
  let timer: ReturnType<typeof setTimeout>;
  const refresh = async () => {
    const { signal } = batch;
    const offset = await sampleOffset(signal, readTime, roundTrip);
    if (signal.aborted) return;
    if (offset !== null) changed(offset);
    timer = setTimeout(refresh, offset === null ? 1000 : 30_000);
  };
  const wake = () => {
    if (document.hidden) return;
    batch.abort();
    clearTimeout(timer);
    changed(null);
    batch = new AbortController();
    void refresh();
  };
  void refresh();
  document.addEventListener("visibilitychange", wake);
  document.addEventListener("resume", wake);
  window.addEventListener("pageshow", wake);
  window.addEventListener("focus", wake);
  return () => {
    batch.abort();
    clearTimeout(timer);
    document.removeEventListener("visibilitychange", wake);
    document.removeEventListener("resume", wake);
    window.removeEventListener("pageshow", wake);
    window.removeEventListener("focus", wake);
  };
}
