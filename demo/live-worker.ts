/// <reference lib="webworker" />
import { lineup, schedule } from "./schedule";
import { artworkMedia } from "./series";
import films from "./media.json";
import { mediaIndex, stillFile } from "./media-format";
import type { Assets } from "./catalog";

const worker = self as unknown as ServiceWorkerGlobalScope;
const index = new URL(`media/${mediaIndex}`, worker.registration.scope);
const live = new URL("live/", worker.registration.scope);
const manifests = new Map(lineup.map(({ id }) => [new URL(`${id}.m3u8`, live).href, id]));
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
  const channel = manifests.get(url.href);
  if (channel) {
    event.respondWith(playlist(channel));
    return;
  }
  if (url.origin !== live.origin) return;
  const artwork = /^\/api\/v1\/works\/([^/]+)\/artwork\/(?:thumb|backdrop)$/.exec(url.pathname);
  const id = artwork?.[1] && artworkMedia(artwork[1]);
  if (id && filmIds.has(id)) event.respondWith(fetch(new URL(`media/${stillFile(id)}`, worker.registration.scope)));
});

async function playlist(channel: string) {
  try {
    if (!current) {
      const response = await fetch(index, { cache: "no-cache" });
      if (!response.ok) throw new Error("Media index unavailable");
      current = schedule((await response.json()) as Assets);
    }
    return new Response(current.channel(channel)!.playlist(Date.now()), {
      headers: { "Content-Type": "application/vnd.apple.mpegurl", "Cache-Control": "no-store" },
    });
  } catch {
    return new Response("The demo channel is unavailable.", { status: 503 });
  }
}
