// Background Fetch (specs/web.md#offline-downloads), where the browser has
// it (Chrome and Edge, on computers and Android): the browser fetches a
// file with the app closed and shows its own progress; the service worker
// files what came as checked chunks (fileBackground, below), and the
// page's next check-in finishes it (its subtitles, the server told). The
// browser holds what it fetched in the site's storage until then, so it's
// used only when there's room for the file twice; elsewhere, and on
// iPhone and iPad, files come only while the app is open.
import { fileChunk } from "./chunks";
import { keptById, type Kept } from "./kept";

/** What the worker tells the pages open once it filed what the browser fetched: they check in. */
export const FILED = "bosh-download-filed";

/** Its id for the browser, from the download's. */
const tag = (id: string) => `bosh-download:${id}`;
export const downloadOf = (fetchId: string) =>
  fetchId.startsWith("bosh-download:") ? fetchId.slice("bosh-download:".length) : null;

interface BackgroundFetchRegistrationLike {
  result: "" | "success" | "failure";
  matchAll(): Promise<{ responseReady: Promise<Response> }[]>;
}
interface BackgroundFetchManagerLike {
  fetch(id: string, requests: string[], options: { title: string; downloadTotal: number }): Promise<unknown>;
  get(id: string): Promise<BackgroundFetchRegistrationLike | undefined>;
}

async function manager(): Promise<BackgroundFetchManagerLike | null> {
  try {
    if (!("serviceWorker" in navigator)) return null;
    const registration = await navigator.serviceWorker.getRegistration("/");
    const active = registration as
      (ServiceWorkerRegistration & { backgroundFetch?: BackgroundFetchManagerLike }) | undefined;
    return active?.active ? (active.backgroundFetch ?? null) : null;
  } catch {
    return null;
  }
}

/** Whether the browser is fetching this download in the background, or the worker filing what it fetched. */
export async function inBackground(id: string): Promise<boolean> {
  const fetches = await manager();
  return !!(await fetches?.get(tag(id)).catch(() => undefined));
}

/**
 * Hands a whole file to the browser to fetch in the background, where it
 * can and there's room for it twice. False where it can't: the page
 * fetches it itself.
 */
export async function handOver(kept: Kept, url: string, bytes: number): Promise<boolean> {
  const fetches = await manager();
  if (!fetches) return false;
  try {
    const { quota, usage } = await navigator.storage.estimate();
    if (quota === undefined || usage === undefined || quota - usage < bytes * 2) return false;
    const name = kept.show ? `${kept.show.title} · ${kept.title}` : kept.title;
    await fetches.fetch(tag(kept.id), [url], { title: name, downloadTotal: bytes });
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
  const kept = await keptById(id);
  if (!kept || kept.state !== "collecting") return false;
  const records = await registration.matchAll();
  const response = await records[0]?.responseReady;
  if (!response?.ok || !response.body) return false;
  const reader = response.body.getReader();
  let n = kept.have;
  let skip = n * kept.chunkBytes;
  let buffer = new Uint8Array(0);
  for (;;) {
    const { done, value } = await reader.read();
    if (value) {
      let part = value;
      // What's here already (a page that went on meanwhile) is passed over.
      if (skip > 0) {
        const passed = Math.min(skip, part.byteLength);
        skip -= passed;
        part = part.subarray(passed);
      }
      const joined = new Uint8Array(buffer.byteLength + part.byteLength);
      joined.set(buffer);
      joined.set(part, buffer.byteLength);
      buffer = joined;
    }
    while (n < kept.chunks.length) {
      const length = Math.min(kept.chunkBytes, kept.bytes - n * kept.chunkBytes);
      if (buffer.byteLength < length) break;
      const chunk = buffer.slice(0, length);
      buffer = buffer.slice(length);
      if (!(await fileChunk(kept, n, chunk.buffer))) {
        await reader.cancel().catch(() => undefined);
        return false;
      }
      n += 1;
    }
    if (done) return n === kept.chunks.length;
  }
}
