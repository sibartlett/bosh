// Every so often, even in a tab in the background (specs/web.md#live-tv):
// a worker's timer where the browser has workers, as a page's own timers
// are held back to once a minute in a tab hidden for five minutes. Else
// (jsdom, a browser without workers) a page's timer.

/** Calls `tick` every `ms` until the returned stop is called. */
export function every(ms: number, tick: () => void): () => void {
  if (typeof Worker === "function") {
    try {
      const worker = new Worker(new URL("./tick.worker.ts", import.meta.url), { type: "module" });
      let timer: ReturnType<typeof setInterval> | undefined;
      worker.onmessage = () => tick();
      // Its script didn't load (a server updated under an open tab): the page's own timer.
      worker.onerror = () => {
        worker.terminate();
        timer ??= setInterval(tick, ms);
      };
      worker.postMessage(ms);
      return () => {
        worker.terminate();
        clearInterval(timer);
      };
    } catch {
      // Refused (a policy, a sandbox): the page's own timer.
    }
  }
  const timer = setInterval(tick, ms);
  return () => clearInterval(timer);
}
