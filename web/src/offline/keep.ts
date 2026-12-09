// What the service worker does (web/worker/sw.ts; specs/web.md#the-installed-app):
// it keeps the client's own built files, one build at a time, and answers
// with them when Bosh can't be had, so the installed app opens with no
// server. It answers for nothing else: the API, streams, pictures and the
// Jellyfin-compatible API go to the network as if it weren't there, and
// none of their answers is ever kept.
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
}

/** How long Bosh has to start answering before it counts as out of reach, in ms. */
export const answerWithin = 5_000;

/** What marks Bosh's own page (web/index.html): a portal's or a proxy's page lacks it. */
export const pageMark = /<meta name="application-name" content="Bosh"\s*\/?>/;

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
 * What the worker answers for: an opening of one of the client's own
 * addresses (`page`), or one of the build's files (`file`). Nothing else,
 * so the browser fetches it as if there were no worker.
 */
export function handles(request: Request, place: Place): "page" | "file" | null {
  if (request.method !== "GET") return null;
  const url = new URL(request.url);
  if (url.origin !== place.origin) return null;
  if (request.mode === "navigate") {
    // The server's own addresses, never the client's.
    return /^\/(api|health)(\/|$)/.test(url.pathname) ? null : "page";
  }
  if (url.pathname !== page && !url.search && place.build.files.includes(url.pathname)) return "file";
  return null;
}

/**
 * What an answer to opening a page says of Bosh:
 * - `bosh`: Bosh's own page;
 * - `other`: something that isn't a page, or asks to sign in (a proxy's
 *   password): the browser's to show, passed on as it is;
 * - `unreached`: Bosh can't be had. No answer, or none in time; a `5xx`
 *   (a reverse proxy's 502 with Bosh down); a redirect (a captive portal
 *   sending the browser elsewhere); a page that isn't Bosh's (a portal's,
 *   a proxy's error page).
 */
export async function judge(answer: Response): Promise<"bosh" | "other" | "unreached"> {
  // A navigation's redirect comes back unfollowed, and says nothing of where.
  if (answer.type === "error" || answer.type === "opaqueredirect" || answer.status >= 500) return "unreached";
  if (answer.status === 401 || answer.status === 407) return "other";
  const type = answer.headers.get("content-type") ?? "";
  if (!type.toLowerCase().startsWith("text/html")) return "other";
  try {
    return pageMark.test(await answer.clone().text()) ? "bosh" : "unreached";
  } catch {
    return "unreached";
  }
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

/**
 * Opening a page: the server's answer when it's Bosh's, or not a page at
 * all; when Bosh can't be had, the kept page, marked so the client opens
 * offline. With no page kept yet, whatever the network said. `preload` is
 * the browser's own request for the page, made while the worker woke
 * (navigation preload), where it made one.
 */
export async function answerPage(
  request: Request,
  place: Place,
  wait = answerWithin,
  preload?: Promise<Response | undefined>,
): Promise<Response> {
  const asked = preload ? preload.then((early) => early ?? place.fetch(request)) : place.fetch(request);
  const answer = await within(asked, wait);
  if (answer && (await judge(answer)) !== "unreached") return answer;
  const kept = await keptPage(place);
  return kept ?? answer ?? Response.error();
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

/**
 * One of the build's files: those named by their contents from the kept
 * build first, as they never change; the rest from the server while it
 * answers, else as kept.
 */
export async function answerFile(request: Request, place: Place, wait = answerWithin): Promise<Response> {
  const kept = async () => (await place.caches.open(cacheFor(place.build))).match(request.url, { ignoreVary: true });
  if (named(new URL(request.url).pathname)) return (await kept()) ?? place.fetch(request);
  const answer = await within(place.fetch(request), wait);
  if (answer?.ok) return answer;
  return (await kept()) ?? answer ?? Response.error();
}
