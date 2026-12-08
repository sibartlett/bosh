/// <reference lib="webworker" />
import { channelId, schedule } from "./schedule";
import films from "./media.json";
import { mediaIndex, stillFile } from "./media-format";
import type { Assets } from "./catalog";

const worker = self as unknown as ServiceWorkerGlobalScope;
const index = new URL(`media/${mediaIndex}`, worker.registration.scope);
const manifest = new URL(`live/${channelId}.m3u8`, worker.registration.scope);
const filmIds = new Set(films.map((film) => film.id));
let current: ReturnType<typeof schedule> | undefined;

worker.addEventListener("install", (event) => event.waitUntil(worker.skipWaiting()));
worker.addEventListener("activate", (event) => event.waitUntil(worker.clients.claim()));
// A hard reload leaves the page uncontrolled while the worker is already active: the page asks.
worker.addEventListener("message", (event) => {
  if (event.data === "claim") event.waitUntil(worker.clients.claim());
});
worker.addEventListener("fetch", (event) => {
  if (event.request.method !== "GET") return;
  const url = new URL(event.request.url);
  if (url.href === manifest.href) {
    event.respondWith(playlist());
    return;
  }
  if (url.origin !== manifest.origin) return;
  const artwork = /^\/api\/v1\/works\/([^/]+)\/artwork\/(?:thumb|backdrop)$/.exec(url.pathname);
  const id = artwork?.[1] === "caminandes" ? "llama-drama" : artwork?.[1];
  if (id && filmIds.has(id)) event.respondWith(fetch(new URL(`media/${stillFile(id)}`, worker.registration.scope)));
});

async function playlist() {
  try {
    if (!current) {
      const response = await fetch(index, { cache: "no-cache" });
      if (!response.ok) throw new Error("Media index unavailable");
      current = schedule((await response.json()) as Assets);
    }
    return new Response(current.playlist(Date.now()), {
      headers: { "Content-Type": "application/vnd.apple.mpegurl", "Cache-Control": "no-store" },
    });
  } catch {
    return new Response("The demo channel is unavailable.", { status: 503 });
  }
}
