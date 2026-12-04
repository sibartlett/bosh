// The server's API, through the client generated from its OpenAPI document
// (specs/api.md#the-openapi-document): the only way the web client reaches
// the server.
import createClient from "openapi-fetch";
import { answers, confirmAdministration, isAsking } from "./confirm/confirmation";
import { locale, t } from "./i18n";
import type { components, paths } from "./schema";

export type Me = components["schemas"]["MeInfo"];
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
export type CopyInfo = components["schemas"]["CopyInfo"];
export type Picture = components["schemas"]["PictureInfo"];
type ErrorBody = components["schemas"]["Error"];

export const api = createClient<paths>({
  // The server that served the page.
  baseUrl: globalThis.location?.origin ?? "",
  // Changes need it: the server refuses another site's (specs/api.md#signing-in).
  headers: { "X-Requested-With": "web" },
  credentials: "same-origin",
  // Looked up at each call, so tests can stand in their own. The server
  // writes its words in the language shown (specs/api.md#languages).
  fetch: async (request) => {
    request.headers.set("Accept-Language", locale());
    // Kept to send again once administration is confirmed: a body is read once.
    const again = request.clone();
    let sent = false;
    return confirming(() => {
      const first = !sent;
      sent = true;
      return globalThis.fetch(first ? request : again);
    });
  },
});

/**
 * Sends a request, and once more if the server refused it for
 * administration to be confirmed (specs/accounts.md#confirming-for-administration)
 * and it then was. `send` makes the request each time it's called: `api`
 * sends a copy it kept; an upload, whose body can be gigabytes, reads its
 * file again rather than keeping a copy.
 */
export async function confirming(send: () => Promise<Response>): Promise<Response> {
  const before = answers();
  const response = await send();
  if (!(await confirmationRequired(response))) return response;
  const now = answers();
  // Confirmed while this one was on its way, it goes again without asking;
  // cancelled, it isn't asked about again, unless another asking is open.
  if (now.confirmations === before.confirmations) {
    if (now.cancellations !== before.cancellations && !isAsking()) return response;
    if (!(await confirmAdministration())) return response;
  }
  // Once: a second refusal is the answer.
  return send();
}

/** Whether the server refused because administration needs confirming. */
async function confirmationRequired(response: Response): Promise<boolean> {
  if (response.status !== 403) return false;
  try {
    const body = (await response.clone().json()) as Partial<ErrorBody>;
    return body.code === "confirmation_required";
  } catch {
    return false;
  }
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

/** The data of a successful answer, or a `Failure` with the server's words. */
export async function call<T>(request: Promise<{ data?: T; error?: unknown; response: Response }>): Promise<T> {
  let answer;
  try {
    answer = await request;
  } catch {
    throw unreachable();
  }
  const { data, error, response } = answer;
  if (response.ok) return data as T;
  const body = (error ?? {}) as Partial<ErrorBody>;
  // A proxy in front of the server that couldn't reach it, rather than the
  // server's own answer, which always says what went wrong.
  if ([502, 503, 504].includes(response.status) && typeof body.code !== "string") throw unreachable();
  const details = (
    body.details && typeof body.details === "object" && !Array.isArray(body.details) ? body.details : undefined
  ) as ({ fields?: Record<string, string>; reason?: unknown } & Record<string, unknown>) | undefined;
  const message = body.message ?? t("server.answered", { status: response.status });
  const wait = retryAfter(response);
  const reason = typeof details?.reason === "string" ? details.reason : undefined;
  const code = typeof body.code === "string" ? body.code : undefined;
  throw new Failure(
    response.status,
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
 * the server failed, never when it refused (4xx), which asking again
 * won't change.
 */
export function retry(failures: number, error: Error): boolean {
  if (error instanceof Failure && error.status >= 400 && error.status < 500) return false;
  return failures < 3;
}
