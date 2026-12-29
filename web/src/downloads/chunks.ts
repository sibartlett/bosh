// Collecting a download's file (specs/web.md#offline-downloads): in ranges
// of the check-in's chunk size, each checked against its SHA-256 before
// it's written, so what's kept is what the server made. A chunk that
// doesn't match is asked for again, three times at most; then the
// download has failed. Shared by the page and the service worker, which
// files what a Background Fetch brought the same way.
import { chunkName, keepIfHere, type Kept, readFile, writeFile } from "./kept";

/** How many times a chunk is asked for before the download has failed. */
export const TRIES = 3;

/** A chunk that never matched its hash: the download failed. */
export class Mismatch extends Error {
  constructor(readonly chunk: number) {
    super(`chunk ${chunk} never matched its hash`);
  }
}

/** Lowercase hex of `bytes`' SHA-256. */
export async function sha256(bytes: BufferSource): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Where chunk `n` starts and ends (inclusive), in bytes. */
export function span(kept: Pick<Kept, "bytes" | "chunkBytes">, n: number): [number, number] {
  const start = n * kept.chunkBytes;
  return [start, Math.min(start + kept.chunkBytes, kept.bytes) - 1];
}

/** One writer for a download across tabs, worker and conversion attempts. */
export const downloadLock = (id: string) => `bosh-download:${id}`;

/** Chunk `n`'s length, in bytes. */
export function chunkLength(kept: Kept, n: number): number {
  const [start, end] = span(kept, n);
  return end - start + 1;
}

/** Check chunks from an earlier check-in against the final manifest,
 * including any filed by the worker. Keep only the intact prefix. */
export async function verifiedCount(kept: Kept, stopped: () => boolean): Promise<number | null> {
  for (let n = 0; n < kept.have; n++) {
    if (stopped()) return null;
    const part = await readFile(kept.id, chunkName(n));
    if (!part || part.size !== chunkLength(kept, n) || (await sha256(await part.arrayBuffer())) !== kept.chunks[n])
      return n;
  }
  return kept.have;
}

/** `bytes` written as chunk `n`, and the record moved on, where its hash says they are; `gone` once the download isn't kept here any more. */
export async function fileChunk(kept: Kept, n: number, bytes: ArrayBuffer): Promise<"kept" | "mismatch" | "gone"> {
  if (bytes.byteLength !== chunkLength(kept, n) || (await sha256(bytes)) !== kept.chunks[n]) return "mismatch";
  await writeFile(kept.id, chunkName(n), bytes);
  kept.have = n + 1;
  return (await keepIfHere(kept)) ? "kept" : "gone";
}

/**
 * Fetches the chunks still to come, from the first not here, at the
 * keyed address `url`: each written once checked. Stops (throws) when
 * the network does, leaving what came; a cut resumes from there.
 * `progress` hears each chunk kept; `stopped` is asked between chunks, and
 * one gone from here stops it too.
 */
export async function collectChunks(
  kept: Kept,
  url: string,
  options: { fetch?: typeof fetch; progress?: (kept: Kept) => void; stopped?: (arrived: boolean) => boolean } = {},
): Promise<"done" | "stopped"> {
  const get = options.fetch ?? fetch;
  for (let n = kept.have; n < kept.chunks.length; n++) {
    if (options.stopped?.(false)) return "stopped";
    const [start, end] = span(kept, n);
    let filed: Awaited<ReturnType<typeof fileChunk>> = "mismatch";
    for (let attempt = 0; attempt < TRIES && filed === "mismatch"; attempt++) {
      // A keyed address: no cookie needed, and nothing kept by the browser.
      const answer = await get(url, {
        headers: { Range: `bytes=${start}-${end}` },
        cache: "no-store",
        credentials: "omit",
      });
      if (answer.status === 404 || answer.status === 410) throw new Gone(answer.status);
      if (!answer.ok) throw new Error(`the file answered ${answer.status}`);
      const bytes = await answer.arrayBuffer();
      if (options.stopped?.(true)) return "stopped";
      // The whole file, where a server sent it all: this chunk's part of it.
      const part = answer.status === 200 && bytes.byteLength === kept.bytes ? bytes.slice(start, end + 1) : bytes;
      filed = await fileChunk(kept, n, part);
    }
    if (filed === "gone") return "stopped";
    if (filed === "mismatch") throw new Mismatch(n);
    options.progress?.(kept);
  }
  return "done";
}

/** The keyed address opens nothing now: its key ran out, or the download may no longer be had. */
export class Gone extends Error {
  constructor(readonly status: number) {
    super(`the file's address answered ${status}`);
  }
}
