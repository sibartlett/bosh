// What the service worker tells this page (`FILED` from background.ts,
// `OPEN` from nudges.ts): one listener on the worker, handing each message
// to those waiting for its type.

type WorkerMessage = { type: string } & Record<string, unknown>;
type Handler = (message: WorkerMessage) => void;

const waiting = new Map<string, Set<Handler>>();
/** The worker listened to, while anyone waits. */
let heard: ServiceWorkerContainer | null = null;

function dispatch(event: MessageEvent<unknown>) {
  const data = event.data as { type?: unknown } | null;
  if (typeof data?.type !== "string") return;
  for (const handler of [...(waiting.get(data.type) ?? [])]) {
    // One that fails leaves the others theirs, as listeners of their own would.
    try {
      handler(data as WorkerMessage);
    } catch (error) {
      // Said where the browser says uncaught errors; an older one (a TV's) without `reportError`, in the console.
      if (typeof globalThis.reportError === "function") globalThis.reportError(error);
      else console.error(error);
    }
  }
}

function stopHearing() {
  heard?.removeEventListener("message", dispatch);
  heard = null;
}

/** Calls `handler` with each message of `type` the worker sends; the function returned stops it. */
export function onWorkerMessage(type: string, handler: Handler): () => void {
  const worker = globalThis.navigator?.serviceWorker;
  if (!worker) return () => {};
  if (!heard) {
    heard = worker;
    worker.addEventListener("message", dispatch);
  }
  const handlers = waiting.get(type) ?? new Set();
  waiting.set(type, handlers.add(handler));
  return () => {
    handlers.delete(handler);
    if (handlers.size === 0 && waiting.get(type) === handlers) waiting.delete(type);
    if (waiting.size === 0) stopHearing();
  };
}

/** Forgets every handler and the worker heard: for tests. */
export function forgetWorkerMessages() {
  waiting.clear();
  stopHearing();
}
