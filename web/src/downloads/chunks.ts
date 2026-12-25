// Collecting a download's file (specs/web.md#offline-downloads): in ranges
// of the check-in's chunk size, each checked against its SHA-256 before
// it's written, so what's kept is what the server made. A chunk that
// doesn't match is asked for again, three times at most; then the
// download has failed. Shared by the page and the service worker, which
// files what a Background Fetch brought the same way.
import { chunkName, keepIfHere, type Kept, writeFile } from "./kept";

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

/** `bytes` written as chunk `n`, and the record moved on, where its hash says they are; `gone` once the download isn't kept here any more. */
export async function fileChunk(kept: Kept, n: number, bytes: ArrayBuffer): Promise<"kept" | "mismatch" | "gone"> {
  const [start, end] = span(kept, n);
  if (bytes.byteLength !== end - start + 1 || (await sha256(bytes)) !== kept.chunks[n]) return "mismatch";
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
  options: { fetch?: typeof fetch; progress?: (kept: Kept) => void; stopped?: () => boolean } = {},
): Promise<"done" | "stopped"> {
  const get = options.fetch ?? fetch;
  for (let n = kept.have; n < kept.chunks.length; n++) {
    if (options.stopped?.()) return "stopped";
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
