// Background Fetch (specs/web.md#offline-downloads), where the browser has
// it (Chrome and Edge, on computers and Android): the browser fetches a
// file with the app closed and shows its own progress; the service worker
// files what came as checked chunks (fileBackground, below), and the
// page's next check-in finishes it (its subtitles, the server told). The
// browser holds what it fetched in the site's storage until then, so it's
// used only when there's room for the file twice; elsewhere, and on
// iPhone and iPad, files come only while the app is open.
import { chunkLength, downloadLock, fileChunk } from "./chunks";
import { keptById, type Kept } from "./kept";

/** What the worker tells the pages open once it filed what the browser fetched: they check in. */
export const FILED = "bosh-download-filed";
/** What a page asks the active worker: whether it files what the browser fetches (an older build's doesn't). */
export const ASK_FILES = "bosh-files-downloads";

/** Its id for the browser, from the download's. */
const tag = (id: string, attempt?: string) => `${downloadLock(id)}${attempt ? `:${attempt}` : ""}`;
export const downloadOf = (fetchId: string) => (fetchId.startsWith("bosh-download:") ? fetchId.split(":")[1] : null);

export interface BackgroundFetchRegistrationLike {
  id: string;
  abort(): Promise<boolean>;
  matchAll(): Promise<{ responseReady: Promise<Response> }[]>;
}
interface BackgroundFetchManagerLike {
  fetch(
    id: string,
    requests: (Request | string)[],
    options: { title: string; downloadTotal: number },
  ): Promise<unknown>;
  get(id: string): Promise<BackgroundFetchRegistrationLike | undefined>;
}

async function manager(): Promise<BackgroundFetchManagerLike | null> {
  try {
    if (!("serviceWorker" in navigator)) return null;
    const registration = await navigator.serviceWorker.getRegistration("/");
    const active = registration as
      (ServiceWorkerRegistration & { backgroundFetch?: BackgroundFetchManagerLike }) | undefined;
    if (!active?.active || !active.backgroundFetch) return null;
    return (await files(active.active)) ? active.backgroundFetch : null;
  } catch {
    return null;
  }
}

/**
 * Whether the worker answers that it files what's fetched, within a
 * second; asked once a worker. One that didn't answer in time (waking
 * slowly, or an older build's) is asked again after a while.
 */
let filing: { worker: ServiceWorker; answer: Promise<boolean>; silent: boolean; at: number } | null = null;
function files(worker: ServiceWorker): Promise<boolean> {
  if (!filing || filing.worker !== worker || (filing.silent && Date.now() - filing.at > 30_000)) {
    const asked = { worker, silent: false, at: Date.now(), answer: Promise.resolve(false) };
    asked.answer = ask(worker).then((yes) => {
      asked.silent = yes === null;
      return yes === true;
    });
    filing = asked;
  }
  return filing.answer;
}

/** The worker's answer, or null when it gave none within a second. */
function ask(worker: ServiceWorker): Promise<boolean | null> {
  return new Promise((resolve) => {
    const channel = new MessageChannel();
    const late = setTimeout(() => resolve(null), 1000);
    channel.port1.onmessage = (event) => {
      clearTimeout(late);
      resolve(event.data === true);
    };
    worker.postMessage({ type: ASK_FILES }, [channel.port2]);
  });
}

/** Stops the browser fetching this download in the background, where it is. */
export async function stopBackground(id: string, attempt?: string): Promise<void> {
  try {
    const registration = await navigator.serviceWorker?.getRegistration("/");
    const fetches = (registration as { backgroundFetch?: BackgroundFetchManagerLike } | undefined)?.backgroundFetch;
    await (await fetches?.get(tag(id, attempt)))?.abort();
  } catch {
    // None, or already done.
  }
}

/** Whether the browser is fetching this download in the background, or the worker filing what it fetched. */
export async function inBackground(id: string, attempt?: string): Promise<boolean> {
  const fetches = await manager();
  return !!(await fetches?.get(tag(id, attempt)).catch(() => undefined));
}

/**
 * Hands the rest of a finished file to the browser to fetch in the background, where it
 * can and there's room for it twice. False where it can't: the page
 * fetches it itself.
 */
export async function handOver(kept: Kept, url: string, profile: string): Promise<boolean> {
  const fetches = await manager();
  if (!fetches) return false;
  try {
    const { quota, usage } = await navigator.storage.estimate();
    const start = kept.have * kept.chunkBytes;
    const left = kept.bytes - start;
    if (left <= 0 || quota === undefined || usage === undefined || quota - usage < left * 2) return false;
    // A resumed transfer may still have the owner's titles from an earlier session.
    const name = kept.profile !== profile ? "" : kept.show ? `${kept.show.title} · ${kept.title}` : kept.title;
    const request = start
      ? new Request(url, { headers: { Range: `bytes=${start}-` }, credentials: "omit", cache: "no-store" })
      : url;
    await fetches.fetch(tag(kept.id, kept.attempt), [request], { title: name, downloadTotal: left });
    return true;
  } catch {
    // Refused (no permission, a duplicate, the quota): the page fetches it.
    return false;
  }
}

/**
 * In the service worker, once the browser has the file: each chunk checked
 * and filed as the page would. One that doesn't match stops it; the page
 * asks for the rest itself at its next check-in. True when all of it was
 * filed.
 */
export async function fileBackground(fetchId: string, registration: BackgroundFetchRegistrationLike): Promise<boolean> {
  const id = downloadOf(fetchId);
  if (!id) return false;
  const file = () => fileResponse(id, registration);
  return navigator.locks ? navigator.locks.request(downloadLock(id), file) : file();
}

async function fileResponse(id: string, registration: BackgroundFetchRegistrationLike): Promise<boolean> {
  const kept = await keptById(id);
  if (!kept || kept.partial || kept.state !== "collecting" || kept.have >= kept.chunks.length) return false;
  // An old event can arrive after a replacement started, even after abort.
  if (registration.id !== tag(id, kept.attempt)) return false;
  const records = await registration.matchAll();
  const response = await records[0]?.responseReady;
  if (!response?.ok || !response.body) return false;
  const reader = response.body.getReader();
  let n = kept.have;
  // What's here already (a page that went on meanwhile) is passed over.
  let skip = n * kept.chunkBytes;
  if (response.status === 206) {
    const start = /^bytes (\d+)-/.exec(response.headers.get("Content-Range") ?? "");
    if (!start || Number(start[1]) > skip) return false;
    skip -= Number(start[1]);
  }
  // One chunk's room, filled as the stream comes, handed over whole.
  let chunk = new Uint8Array(chunkLength(kept, n));
  let filled = 0;
  for (;;) {
    const { done, value } = await reader.read();
    let part = value ?? new Uint8Array(0);
    if (skip > 0) {
      const passed = Math.min(skip, part.byteLength);
      skip -= passed;
      part = part.subarray(passed);
    }
    while (part.byteLength > 0 && n < kept.chunks.length) {
      const take = Math.min(chunk.byteLength - filled, part.byteLength);
      chunk.set(part.subarray(0, take), filled);
      filled += take;
      part = part.subarray(take);
      if (filled < chunk.byteLength) break;
      // Forgotten meanwhile (signed out, removed): nothing more is filed.
      if ((await fileChunk(kept, n, chunk.buffer)) !== "kept") {
        await reader.cancel().catch(() => undefined);
        return false;
      }
      n += 1;
      if (n < kept.chunks.length) chunk = new Uint8Array(chunkLength(kept, n));
      filled = 0;
    }
    if (done) return n === kept.chunks.length;
  }
}
