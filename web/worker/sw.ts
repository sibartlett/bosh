// The service worker (specs/web.md#the-installed-app), built by
// vite.config.ts's `serviceWorker` into `sw.js` with its build's files
// written in (`BUILD`). What it does is in src/offline/keep.ts.
//
// Never `skipWaiting` or `clients.claim`: a new build's worker waits until
// no page of the old one is open, so a build is never swapped under a page
// in use; it's used from the next opening.
import {
  answerFile,
  answerPage,
  answerWithin,
  ask,
  dropOthers,
  handles,
  keepBuild,
  type Build,
  type Place,
} from "../src/offline/keep";

declare const self: ServiceWorkerGlobalScope;
declare const BUILD: Build;

const place: Place = {
  build: BUILD,
  caches: self.caches,
  fetch: (request) => self.fetch(request),
  origin: self.location.origin,
};

self.addEventListener("install", (event) => event.waitUntil(keepBuild(place)));
self.addEventListener("activate", (event) =>
  // The page asked for while the worker wakes, rather than after.
  event.waitUntil(Promise.all([dropOthers(place), self.registration.navigationPreload?.enable()])),
);
self.addEventListener("fetch", (event) => {
  const kind = handles(event.request, place);
  if (kind === "page") {
    const asked = ask(event.request, place, event.preloadResponse);
    // Kept alive while it's asked, should the kept page answer first.
    event.waitUntil(
      asked.then(
        () => undefined,
        () => undefined,
      ),
    );
    event.respondWith(answerPage(event.request, place, answerWithin, asked));
  } else if (kind === "server") event.respondWith(ask(event.request, place, event.preloadResponse));
  else if (kind === "file") event.respondWith(answerFile(event.request, place));
});
