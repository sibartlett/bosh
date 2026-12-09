// The service worker (specs/web.md#the-installed-app), built by
// vite.config.ts's `serviceWorker` into `sw.js` with its build's files
// written in (`BUILD`). What it does is in src/offline/keep.ts; filing a
// download the browser fetched in the background is src/downloads/background.ts;
// nudges by web push are src/downloads/nudges.ts.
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
  within,
} from "../src/offline/keep";
import {
  ASK_FILES,
  downloadOf,
  fileBackground,
  FILED,
  type BackgroundFetchRegistrationLike,
} from "../src/downloads/background";
import { linkOf, openAt, readNudge, renewSubscription, showNudge, DOWNLOADS } from "../src/downloads/nudges";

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
    // Kept alive while it's asked, should the kept page answer first, for a while.
    event.waitUntil(within(asked, 30_000));
    event.respondWith(answerPage(event.request, place, answerWithin, asked));
  } else if (kind === "server") event.respondWith(ask(event.request, place, event.preloadResponse));
  else if (kind === "file") event.respondWith(answerFile(event.request, place));
});

// A download's file, fetched by the browser with the app closed
// (src/downloads/background.ts): filed as checked chunks, and the pages
// open told, so one checks in and finishes it. One that failed or was
// refused is the pages' to fetch, at their next check-in.
interface BackgroundFetched extends ExtendableEvent {
  registration: BackgroundFetchRegistrationLike;
}
const tellPages = async () => {
  for (const page of await self.clients.matchAll({ type: "window" })) page.postMessage({ type: FILED });
};
self.addEventListener("backgroundfetchsuccess", (event) => {
  const fetched = event as BackgroundFetched;
  if (!downloadOf(fetched.registration.id)) return;
  fetched.waitUntil(
    fileBackground(fetched.registration.id, fetched.registration)
      .catch(() => false)
      .then(tellPages),
  );
});
for (const type of ["backgroundfetchfail", "backgroundfetchabort"]) {
  self.addEventListener(type, (event) => {
    const fetched = event as BackgroundFetched;
    if (downloadOf(fetched.registration.id)) fetched.waitUntil(tellPages());
  });
}
// A page asking whether this worker files what the browser fetches: it does.
self.addEventListener("message", (event) => {
  if ((event.data as { type?: unknown } | null)?.type === ASK_FILES) event.ports[0]?.postMessage(true);
});
// Its notification, tapped: Bosh at Downloads.
self.addEventListener("backgroundfetchclick", (event) => {
  const fetched = event as BackgroundFetched;
  if (downloadOf(fetched.registration.id)) fetched.waitUntil(openAt(self.clients, DOWNLOADS));
});

// A nudge (src/downloads/nudges.ts): the server's message shown, always,
// as the browser requires for each push. A tap opens Bosh at Downloads,
// which checks in and collects.
self.addEventListener("push", (event) => event.waitUntil(showNudge(self.registration, readNudge(event.data))));
self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  event.waitUntil(openAt(self.clients, linkOf(event.notification)));
});
// The browser's subscription lapsed or changed: made again and sent, where nudges are on.
self.addEventListener("pushsubscriptionchange", (event) =>
  (event as ExtendableEvent).waitUntil(
    renewSubscription({
      pushManager: self.registration.pushManager,
      fetch: (request) => self.fetch(request),
      origin: self.location.origin,
    }),
  ),
);
