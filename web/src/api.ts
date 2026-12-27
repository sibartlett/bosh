// The server's API, through the client generated from its OpenAPI document
// (specs/api.md#the-openapi-document): the only way the web client reaches
// the server.
import { onlineManager } from "@tanstack/react-query";
import createClient from "openapi-fetch";
import { asksAChange, hearWhoItIs, movedOnFrom, nameOn, noteIfFailedAfter, profileNow, SWITCHED } from "./askedAs";
import { administering, answers, confirmAdministration, isAsking, readsAsk } from "./confirm/confirmation";
import { locale, t } from "./i18n";
import { deviceId, newUuid } from "./profile";
import type { components, paths } from "./schema";

export type Me = components["schemas"]["MeInfo"];

/** Whether the profile administers the server: an owner or an administrator. */
export function isAdmin(me: Me | null | undefined): boolean {
  return !!me && me.profile.role !== "member";
}

export type Library = components["schemas"]["LibraryInfo"];
/** A work as a list shows it: a library's or a row's. */
export type WorkInfo = components["schemas"]["WorkInfo"];
/** A work as a card shows it: a list's, or what a search found. */
export type WorkSummary = Pick<WorkInfo, "id" | "kind" | "title" | "year" | "available" | "poster" | "listable"> &
  Partial<
    Pick<
      WorkInfo,
      "watched" | "resume" | "backdrop" | "summary" | "origin" | "seasons" | "left" | "watched_episodes" | "in_my_list"
    >
  >;
export type HomeRow = components["schemas"]["HomeRow"];
export type WorkDetail = components["schemas"]["WorkDetail"];
/** A work's related works, "More like this", best first. */
export type RelatedWorks = components["schemas"]["RelatedWorks"];
export type CopyInfo = components["schemas"]["CopyInfo"];
type ErrorBody = components["schemas"]["Error"];

/**
 * Sent with a read the person asked for themselves, away from the
 * administration pages (a collection's "See as"), so its refusal asks for
 * the password as a change's does. Never reaches the server.
 */
export const ASKS = "X-Bosh-Asks";

/**
 * Sent with a read the shell makes by itself, again and again, whatever
 * page is shown (the top bar's): its refusal never asks for the password,
 * even on an administration page. Sent with a change the page makes by
 * itself, only its being dropped isn't said (askedAs.ts): refused, it asks
 * for the password as any change does. Never reaches the server.
 */
export const BACKGROUND = "X-Bosh-Background";

let localTransport: typeof globalThis.fetch | undefined;

/** Set by an alternate entry point before mounting the client. */
export function setApiTransport(fetch: typeof globalThis.fetch) {
  localTransport = fetch;
}

/** Whose each answer is: the profile its request named. */
const askedFor = new WeakMap<Response, string>();

/** How many times a read is asked for, should the session keep switching away and back. */
const READ_AT_MOST = 3;

/**
 * Sends a request to the server, naming the profile it's for
 * (askedAs.ts); every request of the client's goes through here. Refused
 * as the session is on another profile, who's signed in is asked for and
 * taken up; when it's the same one after all (switched there and back), a
 * read is sent again, and never a change. A change made for a profile the
 * page has left isn't sent. A change of the person's dropped so is said:
 * by the page, once it has the next profile, else where it was made. Not
 * one the page made `byItself`. Fails, as with no answer at all, where a
 * proxy in front of the server answered in its place.
 */
export async function fetchApi(request: Request, byItself = false): Promise<Response> {
  if (localTransport) return localTransport(request);
  const response = await fetchAs(request, byItself);
  if (await notBoshs(response)) throw unreachable();
  return response;
}

/** Whether the server last answered what was sent as the browser said it was offline. */
let answeredOffline = false;

/** Whether Bosh can be reached with no network: it's on this computer, by its address or as it has answered so. */
const needsNoNetwork = () =>
  answeredOffline || /^(localhost|127(\.\d+){3}|\[::1\])$|\.localhost$/.test(location.hostname);

async function send(request: Request): Promise<Response> {
  const offline = !onlineManager.isOnline();
  const response = await globalThis.fetch(request);
  answeredOffline = offline;
  return response;
}

async function fetchAs(request: Request, byItself: boolean): Promise<Response> {
  const profile = nameOn(request);
  if (!profile) return send(request);
  const asked = !byItself && asksAChange(request);
  if (movedOnFrom(profile)) return dropped(profile, asked);
  const read = request.method === "GET" || request.method === "HEAD";
  for (let sent = 1; ; sent++) {
    const response = await send(request).catch((error: unknown) => {
      if (asked && !request.signal.aborted) noteIfFailedAfter(profile);
      throw error;
    });
    askedFor.set(response, profile);
    if (!(await refusedWith(response, 409, SWITCHED))) {
      // Refused for a reason of its own, which nobody's left to hear; not what's gone (`404`), with nothing to lose.
      if (asked && !response.ok && (response.status !== 404 || (await notBoshs(response)))) noteIfFailedAfter(profile);
      return response;
    }
    if (!movedOnFrom(profile)) await hearWhoItIs();
    if (asked) return dropped(profile, asked);
    if (!read || sent === READ_AT_MOST || movedOnFrom(profile)) return response;
  }
}

/**
 * The refusal of a request for `profile`, which the session has left.
 * `asked`: a change of the person's, which says it wasn't saved: by the
 * page, once it has another profile and what made the change is gone; else
 * by what made it, in place of any other refusal.
 */
function dropped(profile: string, asked: boolean): Response {
  if (asked) noteIfFailedAfter(profile);
  const message = asked ? t("server.switched") : t("server.answered", { status: 409 });
  const body = { code: SWITCHED, message };
  return new Response(JSON.stringify(body), { status: 409, headers: { "Content-Type": "application/json" } });
}

export function usesServerTransport() {
  return localTransport === undefined;
}

/** Whether the server's event streams can be opened: not without EventSource, nor without the server. */
export function streamsEvents() {
  return localTransport === undefined && typeof EventSource !== "undefined";
}

// A new document gets its own Plex wizard, even when a browser duplicates
// a tab (and its sessionStorage). A reload continues the same wizard.
function plexTabId() {
  const id = newUuid();
  try {
    const key = "bosh-plex-tab";
    const navigation = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined;
    const tab = navigation?.type === "reload" ? (sessionStorage.getItem(key) ?? id) : id;
    sessionStorage.setItem(key, tab);
    return tab;
  } catch {
    return id;
  }
}

let plexTab: string | undefined;

export const api = createClient<paths>({
  // The server that served the page.
  baseUrl: globalThis.location?.origin ?? "",
  // Changes need it: the server refuses another site's (specs/api.md#headers).
  headers: { "X-Requested-With": "web" },
  credentials: "same-origin",
  // Looked up at each call, so tests can stand in their own. The server
  // writes its words in the language shown (specs/api.md#languages).
  fetch: async (request) => {
    request.headers.set("Accept-Language", locale());
    if (new URL(request.url).pathname.startsWith("/api/v1/moving-in/plex"))
      request.headers.set("X-Bosh-Plex-Tab", (plexTab ??= plexTabId()));
    // This browser's own id: what it added to a queue says its name (specs/api.md#headers).
    request.headers.set("X-Bosh-Device", deviceId());
    // Whose it is, now: sent again after the password's asked for, it's still theirs.
    if (!localTransport) nameOn(request);
    // A read asks for the password only where the person asked for it
    // (`ASKS`), or on an administration page; any change asks.
    const read = (request.method === "GET" || request.method === "HEAD") && !request.headers.has(ASKS);
    const byItself = request.headers.has(BACKGROUND);
    const from = !read ? "action" : byItself ? "background" : "read";
    request.headers.delete(ASKS);
    request.headers.delete(BACKGROUND);
    // Kept to send again once administration is confirmed: a body is read once.
    const again = request.clone();
    let sent = false;
    return confirming(() => {
      const first = !sent;
      sent = true;
      return fetchApi(first ? request : again, byItself);
    }, from);
  },
});

/**
 * Sends a request, and once more if the server refused it for
 * administration to be confirmed (specs/accounts.md#confirming-for-administration)
 * and it then was. `send` makes the request each time it's called: `api`
 * sends a copy it kept; an upload, whose body can be gigabytes, reads its
 * file again rather than keeping a copy.
 *
 * Only administration the person is doing asks for the password: a change,
 * or a read on an administration page. A `read` elsewhere (one a page makes
 * by itself, to show something) answers its refusal without asking, unless
 * an asking is already open, which it waits on. So does a read on an
 * administration page where the prompt was cancelled, unless the person
 * just pressed something there, and a `background` one anywhere.
 *
 * Nor is one profile's request asked about once the page has another, which
 * also ends the asking it waits on: `send` drops it, and says so. One that
 * names no profile (single sign-on's start) isn't sent again then, as it
 * would be the next one's.
 */
export async function confirming(
  send: () => Promise<Response>,
  from: "action" | "read" | "background" = "action",
): Promise<Response> {
  // A read asks only while administration is shown: where it was sent from,
  // and still where the person is once it's refused.
  const sentFromAdministration = administering();
  const sent = Date.now();
  const before = answers();
  const whose = profileNow();
  const movedOn = () => movedOnFrom(whose);
  const response = await send();
  if (!(await refusedWith(response, 403, "confirmation_required"))) return response;
  const now = answers();
  // Confirmed while this one was on its way, it goes again without asking;
  // cancelled, it isn't asked about again, unless another asking is open.
  if (now.confirmations === before.confirmations && !movedOn()) {
    if (now.cancellations !== before.cancellations && !isAsking()) return response;
    const asks = from === "action" || (from === "read" && sentFromAdministration && readsAsk(sent));
    if (!asks && !isAsking()) return response;
    if (!(await confirmAdministration()) && !movedOn()) return response;
  }
  if (movedOn() && !askedFor.has(response)) return response;
  // Once: a second refusal is the answer.
  return send();
}

/** Whether the server refused with `status` for the reason `code` says; the answer can still be read. */
export async function refusedWith(response: Response, status: number, code: string): Promise<boolean> {
  return response.status === status && (await codeOf(response)) === code;
}

/** The code a refusal gives, which each of the server's has; the answer can still be read. */
async function codeOf(response: Response): Promise<string | undefined> {
  try {
    const body = (await response.clone().json()) as Partial<ErrorBody> | null;
    return typeof body?.code === "string" ? body.code : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Whether a refusal came from a proxy in front of the server that couldn't
 * have its answer, rather than from Bosh, whose errors each have a code
 * (specs/api.md#errors): a `5xx`, or the proxy's own page for what isn't
 * there. Not a sign-in proxy's `401` or `403`: it answers whether Bosh does
 * or not.
 */
async function notBoshs(response: Response): Promise<boolean> {
  return (response.status === 404 || response.status >= 500) && (await codeOf(response)) === undefined;
}

/** A work's page: its details, copies and credits. */
export function workQuery(id: string) {
  return {
    queryKey: ["work", id],
    queryFn: () => call(api.GET("/api/v1/works/{id}", { params: { path: { id } } })),
  };
}

/** An answer that wasn't a success, or no answer at all (status 0). */
export class Failure extends Error {
  /** There was no connection as it was asked, so unlike one whose answer was lost it can't be under way all the same. */
  unsent = false;

  constructor(
    readonly status: number,
    message: string,
    /** Which fields failed their checks, and why. */
    readonly fields: Record<string, string> = {},
    /** How long `Retry-After` said to wait, in seconds, where it said. */
    readonly retryAfter?: number,
    /** Why, as the key the server gives (`details.reason`), where it gives one. */
    readonly reason?: string,
    /** The server's code for it (`wrong_pin`), where it gave one. */
    readonly code?: string,
    /** The rest of what the server said of it (`details`), as it said it. */
    readonly details: Record<string, unknown> = {},
    /** The request's id, for its lines in Settings → Logs. */
    readonly requestId?: string,
  ) {
    super(message);
  }
}

/** Whether what failed as `error` had no answer: never sent, or its answer lost. */
export const noAnswer = (error: unknown) => error instanceof Failure && error.status === 0;

/** Whether what failed as `error` was sent, and never answered. */
export const answerLost = (error: unknown) => noAnswer(error) && !wasUnsent(error);

/** Whether what failed as `error` may have been done all the same: its answer was lost, or the server broke. */
export const mayBeDone = (error: unknown) => answerLost(error) || (error instanceof Failure && error.status >= 500);

/** Whether what failed as `error` was refused by the server (4xx), so asking again won't change it. */
export const wasRefused = (error: unknown) => error instanceof Failure && error.status >= 400 && error.status < 500;

/** Whether what failed as `error` was never sent: there was no connection as it was asked. */
export const wasUnsent = (error: unknown) => error instanceof Failure && error.unsent;

/** No answer from the server. */
function unreachable(): Failure {
  return new Failure(0, t("server.unreachable"));
}

/** How long `Retry-After` says to wait, in seconds, if it says. */
function retryAfter(response: Response): number | undefined {
  const seconds = Number(response.headers.get("Retry-After"));
  return Number.isFinite(seconds) && seconds > 0 ? seconds : undefined;
}

/** "Try again in 10 minutes.", for a wait in seconds. */
export function tryAgainIn(seconds: number): string {
  if (seconds < 60) return t("server.tryAgainSeconds", { count: seconds });
  return t("server.tryAgainMinutes", { count: Math.ceil(seconds / 60) });
}

/**
 * The data of a successful answer, or a `Failure` with the server's words.
 * An answer that comes once the page is another profile's is a refusal too,
 * whatever it says: it's never kept or shown as theirs, and a change of
 * several requests goes no further.
 */
export async function call<T>(request: Promise<{ data?: T; error?: unknown; response: Response }>): Promise<T> {
  // As it's sent, not as it fails: the connection may have gone in between.
  const connected = onlineManager.isOnline() || needsNoNetwork();
  let answer;
  try {
    answer = await request;
  } catch (error) {
    const failure = unreachable();
    // A proxy's page in its place says it was sent.
    failure.unsent = !connected && !(error instanceof Failure);
    throw failure;
  }
  const { data, error, response } = answer;
  const askedBy = askedFor.get(response);
  if (movedOnFrom(askedBy))
    throw new Failure(409, t("server.answered", { status: 409 }), {}, undefined, undefined, SWITCHED);
  if (response.ok) return data as T;
  throw failureFrom(response.status, (error ?? {}) as Partial<ErrorBody>, retryAfter(response));
}

/** The same error, whether for a whole request or one library in a search. */
export function failureFrom(status: number, body: Partial<ErrorBody>, wait?: number): Failure {
  const details = (
    body.details && typeof body.details === "object" && !Array.isArray(body.details) ? body.details : undefined
  ) as ({ fields?: Record<string, string>; reason?: unknown } & Record<string, unknown>) | undefined;
  const message = body.message ?? t("server.answered", { status });
  const reason = typeof details?.reason === "string" ? details.reason : undefined;
  const code = typeof body.code === "string" ? body.code : undefined;
  return new Failure(
    status,
    wait ? t("server.withWait", { message, wait: tryAgainIn(wait) }) : message,
    details?.fields ?? {},
    wait,
    reason,
    code,
    details ?? {},
    typeof body.request_id === "string" ? body.request_id : undefined,
  );
}

/**
 * Whether a query asks again: up to three times when no answer came or
 * the server failed, never when it refused.
 */
export function retry(failures: number, error: Error): boolean {
  return !wasRefused(error) && failures < 3;
}
