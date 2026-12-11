// What the service worker tells this page (`FILED` from background.ts,
// `OPEN` from nudges.ts): one listener on the worker, handing each message
// to those waiting for its type.

export type WorkerMessage = { type: string } & Record<string, unknown>;
type Handler = (message: WorkerMessage) => void;

const waiting = new Map<string, Set<Handler>>();

function dispatch(event: MessageEvent<unknown>) {
  const data = event.data as { type?: unknown } | null;
  if (typeof data?.type !== "string") return;
  for (const handler of [...(waiting.get(data.type) ?? [])]) handler(data as WorkerMessage);
}

/** Calls `handler` with each message of `type` the worker sends; the function returned stops it. */
export function onWorkerMessage(type: string, handler: Handler): () => void {
  const worker = globalThis.navigator?.serviceWorker;
  if (!worker) return () => {};
  if (waiting.size === 0) worker.addEventListener("message", dispatch);
  const handlers = waiting.get(type) ?? new Set();
  waiting.set(type, handlers.add(handler));
  return () => {
    handlers.delete(handler);
    if (handlers.size === 0 && waiting.get(type) === handlers) waiting.delete(type);
    if (waiting.size === 0) worker.removeEventListener("message", dispatch);
  };
}
