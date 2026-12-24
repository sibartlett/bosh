// What the service worker does (web/worker/sw.ts; specs/web.md#the-installed-app):
// it keeps the client's own built files, one build at a time, and answers
// with them when Bosh can't be had, so the installed app opens with no
// server. It answers for nothing else: the API, streams, pictures and the
// Jellyfin-compatible API go to the network as if it weren't there (an
// opening of the API's addresses, the Jellyfin-compatible API's among
// them, passed on just as the network answers, however long it takes),
// and none of their answers is ever kept.
//
// Written against what pages and workers share (Request, Response, the
// Cache API), so its tests run here and the worker stays a few lines.

/** The build a worker came with: made by vite.config.ts's `serviceWorker`. */
export interface Build {
  /** A hash of the build's files, names and contents together. */
  version: string;
  /** Each built file's path, from the root (`/index.html`, `/assets/…`). */
  files: string[];
}

/** What the worker needs from where it runs: its own in the worker, fakes in tests. */
export interface Place {
  build: Build;
  caches: CacheStorage;
  fetch: (request: Request) => Promise<Response>;
  /** The worker's own origin. */
  origin: string;
  /** When a page last opened offline, while it's the latest word on Bosh: the worker's own to set. */
  offlineAt?: number;
}

/** How long Bosh has to start answering before it counts as out of reach, in ms. */
export const answerWithin = 5_000;

/** What the page served when Bosh can't be had carries, for the client to open offline. */
export const offlineMark = "data-offline";

/** The page, kept under its file's name. */
const page = "/index.html";

const prefix = "bosh-build-";

/** The cache a build's files are kept in. */
export const cacheFor = (build: Build) => `${prefix}${build.version}`;

/** Files Vite names by their contents, which never change. */
const named = (path: string) => path.startsWith("/assets/");

/**
 * Keeps every file of the build, fetched afresh (bar those named by their
 * contents), or none: one that fails leaves the build already kept as it
 * is, and the browser tries the worker again later.
 */
export async function keepBuild(place: Place) {
  const cache = await place.caches.open(cacheFor(place.build));
  await cache.addAll(
    place.build.files.map(
      (path) => new Request(new URL(path, place.origin), { cache: named(path) ? "default" : "reload" }),
    ),
  );
}

/**
 * Once this build's worker takes over (the next opening, never under a
 * page in use), the builds kept before it go.
 */
export async function dropOthers(place: Place) {
  const mine = cacheFor(place.build);
  const names = await place.caches.keys();
  await Promise.all(
    names.filter((name) => name.startsWith(prefix) && name !== mine).map((name) => place.caches.delete(name)),
  );
}

/**
 * The first parts of the Jellyfin-compatible API's addresses, as
 * crates/jellyfin's `ONLY_JELLYFIN` lists them (keep.test.ts checks they
 * agree). A link to one opened in a tab is the API's, never a page of the
 * client's: passed on however long it takes, never answered offline.
 */
const JELLYFIN = new Set([
  "albums",
  "artists",
  "audio",
  "auth",
  "backup",
  "branding",
  "channels",
  "clientlog",
  "devices",
  "displaypreferences",
  "environment",
  "fallbackfont",
  "genres",
  "getutctime",
  "items",
  "livestreams",
  "livetv",
  "localization",
  "mediasegments",
  "movies",
  "musicgenres",
  "packages",
  "persons",
  "playback",
  "plugins",
  "providers",
  "quickconnect",
  "repositories",
  "scheduledtasks",
  "sessions",
  "shows",
  "socket",
  "songs",
  "startup",
  "studios",
  "syncplay",
  "system",
  "tags",
  "trailers",
  "userfavoriteitems",
  "userimage",
  "useritems",
  "userplayeditems",
  "users",
  "userviews",
  "videos",
  "web",
  "years",
]);

/** Addresses the client shares with the Jellyfin-compatible API: the API's with its key in the address. */
const SHARED = new Set(["collections", "libraries", "library", "playlists", "search"]);

/** Whether opening `url` is the Jellyfin-compatible API's, as the server tells them apart. */
export function jellyfins(url: URL): boolean {
  const first = url.pathname.replace(/^\/+/, "").split("/")[0]?.toLowerCase() ?? "";
  if (JELLYFIN.has(first)) return true;
  return SHARED.has(first) && (url.searchParams.has("api_key") || url.searchParams.has("apikey"));
}

/** Whether a tab at `url` is the server's (the API, health, Jellyfin's API) rather than a page of the client's. */
export function servers(url: URL): boolean {
  return /^\/(api|health)(\/|$)/.test(url.pathname) || jellyfins(url);
}

/**
 * What the worker answers for: an opening of one of the client's own
 * addresses (`page`), or one of the build's files (`file`). An opening of
 * the server's own addresses (`server`) is passed on as the network
 * answers it: the browser asked for it already (navigation preload), and
 * would ask twice if left alone. Nothing else, so the browser fetches it
 * as if there were no worker.
 */
export function handles(request: Request, place: Place): "page" | "server" | "file" | null {
  if (request.method !== "GET") return null;
  const url = new URL(request.url);
  if (url.origin !== place.origin) return null;
  if (request.mode === "navigate") return servers(url) ? "server" : "page";
  if (url.pathname !== page && !url.search && place.build.files.includes(url.pathname)) return "file";
  return null;
}

/** Whether an answer is Bosh's own: each of them has its request's id (crates/api's layers.rs). */
export const saysItsBosh = (answer: Response) => answer.headers.has("X-Request-Id");

/**
 * Whether an answer to opening a page came from something at Bosh's
 * address: anything but a `5xx` (a reverse proxy's 502 with Bosh down).
 * No answer, or none in time, is out of reach before it gets here. A
 * captive portal can't answer for a secure address, the only kind the
 * worker runs at: it shows as no answer, the browser refusing its
 * certificate. So what does answer is passed on as it is: a sign-in
 * proxy's redirect or password, another app the proxy serves beside Bosh,
 * the API's or media's answers.
 */
export function reached(answer: Response): boolean {
  return answer.type !== "error" && answer.status < 500;
}

/** What `answer` gives if it comes within `ms`, else null; one that fails is null too. */
export function within<T>(answer: Promise<T>, ms: number): Promise<T | null> {
  return new Promise((resolve) => {
    const late = setTimeout(() => resolve(null), ms);
    answer.then(
      (response) => {
        clearTimeout(late);
        resolve(response);
      },
      () => {
        clearTimeout(late);
        resolve(null);
      },
    );
  });
}

/** The network's answer to an opening: the browser's own, asked while the worker woke (navigation preload), if it made one. */
export function ask(request: Request, place: Place, preload?: Promise<Response | undefined>): Promise<Response> {
  const asked = () => place.fetch(request);
  return preload ? preload.then((early) => early ?? asked(), asked) : asked();
}

/**
 * Opening a page: the server's answer while it answers; when Bosh can't be
 * had, the kept page, marked so the client opens offline. With no page
 * kept yet, whatever the network says, however long it takes.
 */
export async function answerPage(
  request: Request,
  place: Place,
  wait = answerWithin,
  asked = ask(request, place),
): Promise<Response> {
  const answer = await within(asked, wait);
  if (answer && reached(answer) && (answer.status !== 404 || saysItsBosh(answer) || (await boshAnswers(place, wait)))) {
    place.offlineAt = undefined;
    return answer;
  }
  const kept = await keptPage(place);
  if (!kept) return answer ?? asked.catch(() => Response.error());
  place.offlineAt = Date.now();
  return kept;
}

/**
 * Whether Bosh, or a sign-in in front of it, answers at Bosh's own address,
 * asked once something else said there's no such page: a proxy with nowhere
 * to send it while Bosh is down, or another app beside Bosh with no such
 * page of its own.
 */
async function boshAnswers(place: Place, wait: number): Promise<boolean> {
  const own = new Request(`${place.origin}/api/v1/server`, { cache: "no-store", redirect: "manual" });
  const answer = await within(place.fetch(own), wait);
  if (!answer) return false;
  if (answer.status !== 404 && answer.status < 500) return true;
  // Bosh's own errors have their code; a proxy's page, seldom JSON, hasn't.
  const said = (await answer.json().catch(() => null)) as { code?: unknown } | null;
  return typeof said?.code === "string";
}

/** The kept page, marked as opened offline. */
async function keptPage(place: Place): Promise<Response | null> {
  const cache = await place.caches.open(cacheFor(place.build));
  const kept = await cache.match(new URL(page, place.origin).href, { ignoreVary: true });
  if (!kept) return null;
  const html = (await kept.text()).replace(/<html\b/i, `<html ${offlineMark}=""`);
  // Its own headers (its Content-Security-Policy among them), bar those of
  // the bytes as they came.
  const headers = new Headers(kept.headers);
  for (const name of ["content-length", "content-encoding", "etag"]) headers.delete(name);
  return new Response(html, { status: 200, headers });
}

/** How long after a page opened offline the build's other files come from what's kept first, in ms. */
const offlineFor = 60_000;

/**
 * One of the build's files: those named by their contents from the kept
 * build first, as they never change; the rest from the server while it
 * answers, else as kept. Just after a page opened offline, from what's
 * kept first too, so the page isn't held up waiting on the server again.
 */
export async function answerFile(request: Request, place: Place, wait = answerWithin): Promise<Response> {
  const kept = async () => (await place.caches.open(cacheFor(place.build))).match(request.url, { ignoreVary: true });
  const offline = place.offlineAt !== undefined && Date.now() - place.offlineAt < offlineFor;
  if (offline || named(new URL(request.url).pathname)) return (await kept()) ?? place.fetch(request);
  const answer = await within(place.fetch(request), wait);
  if (answer?.ok) return answer;
  return (await kept()) ?? answer ?? Response.error();
}
