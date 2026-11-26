// What Settings → Backups and restoring at first start share
// (specs/ops.md#backups, #restoring): the page's query, calls that keep the
// server's error code (a wrong passphrase, a damaged or newer backup),
// uploading a backup file, waiting for the server to come back on the
// restored backup, and the note the sign-in page reads to say it was
// restored.
import { api, call, Failure } from "../api";
import { date } from "../format";
import type { components } from "../schema";

export type BackupsPage = components["schemas"]["BackupsPage"];
export type BackupEntry = components["schemas"]["BackupEntry"];
export type BackupFacts = components["schemas"]["BackupFacts"];
export type Uploaded = components["schemas"]["Uploaded"];
type ErrorCode = components["schemas"]["ErrorCode"];

export const backupsQuery = {
  queryKey: ["settings", "backups"],
  queryFn: () => call(api.GET("/api/v1/server/backups")),
};

/** A failure, with the server's code for it, where it gave one. */
export class CodedFailure extends Failure {
  constructor(
    failure: Failure,
    readonly code: ErrorCode | undefined,
  ) {
    super(failure.status, failure.message, failure.fields, failure.retryAfter, failure.reason);
  }
}

/** The code a failure carries, if the server gave one. */
export function codeOf(error: unknown): ErrorCode | undefined {
  return error instanceof CodedFailure ? error.code : undefined;
}

/** `call`, keeping the server's error code (`backup_damaged`, `wrong_passphrase`…). */
export async function callWithCode<T>(request: Promise<{ data?: T; error?: unknown; response: Response }>): Promise<T> {
  const answer = await request.catch(() => null);
  if (answer === null) return call(request);
  try {
    return await call(Promise.resolve(answer));
  } catch (error) {
    const code = (answer.error as { code?: unknown } | undefined)?.code;
    if (error instanceof Failure) throw new CodedFailure(error, typeof code === "string" ? (code as ErrorCode) : undefined);
    throw error;
  }
}

/**
 * Sends a backup file as it is (`application/octet-stream`), to Settings'
 * upload or, with the setup code, to a new server's.
 */
export function uploadBackup(file: Blob, setupCode?: string): Promise<Uploaded> {
  const options = {
    body: file as unknown as number[],
    bodySerializer: (body: unknown) => body as BodyInit,
    headers: { "Content-Type": "application/octet-stream" },
  };
  if (setupCode !== undefined)
    return callWithCode(api.POST("/api/v1/auth/setup/backups", { ...options, params: { header: { "X-Setup-Code": setupCode } } }));
  return callWithCode(api.POST("/api/v1/server/backups/uploads", options));
}

/** How often the server is asked whether it's back, while it restarts. */
export const askEvery = 2000;
/** How long before the wait says it's taking longer than it should. */
export const longerAfter = 3 * 60_000;

/**
 * Waits until `back` says the restored server answers: asked every few
 * seconds, through answers that never came while it restarts. Stops when
 * `signal` aborts.
 */
export async function waitForRestart(back: () => Promise<boolean>, signal: AbortSignal): Promise<void> {
  while (!signal.aborted) {
    await new Promise<void>((done) => {
      const wait = setTimeout(done, askEvery);
      signal.addEventListener("abort", () => {
        clearTimeout(wait);
        done();
      });
    });
    if (signal.aborted) return;
    try {
      if (await back()) return;
    } catch {
      // Not answering yet: it's restarting.
    }
  }
}

/** Whether the session is gone: the restored server has none. */
export async function sessionGone(): Promise<boolean> {
  const { response } = await api.GET("/api/v1/me");
  return response.status === 401;
}

/** Whether a new server is up on its restored backup: it has accounts, and doesn't wait for keys. */
export async function startedOnBackup(): Promise<boolean> {
  const { data } = await api.GET("/api/v1/auth/setup");
  return data !== undefined && !data.needed && !data.keys_needed;
}

const restoredKey = "bosh-restored";

/** Notes, for the sign-in page, that the server was restored to the backup made at `made`. */
export function noteRestored(made: string) {
  try {
    sessionStorage.setItem(restoredKey, made);
  } catch {
    // Storage refused: sign-in says only that the session ended.
  }
}

/** When the backup the server was restored to was made, if this browser restored it. */
export function restoredFrom(): string | null {
  try {
    return sessionStorage.getItem(restoredKey);
  } catch {
    return null;
  }
}

/** Forgets it, once someone has signed in again. */
export function forgetRestored() {
  try {
    sessionStorage.removeItem(restoredKey);
  } catch {
    // Nothing kept.
  }
}

/** "November 24 at 3:00 AM": when a backup was made, in full. */
export function madeAt(time: string): string {
  const then = new Date(time);
  if (Number.isNaN(then.getTime())) return time;
  return date(then, { month: "long", day: "numeric", hour: "numeric", minute: "2-digit", ...(then.getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }) });
}

/** "November 24": the day a backup was made, for its button. */
export function madeOn(time: string): string {
  const then = new Date(time);
  if (Number.isNaN(then.getTime())) return time;
  return date(then, { month: "long", day: "numeric", ...(then.getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }) });
}

/** "3:00 AM" for `HH:MM`, as the language shown writes a time of day. */
export function timeOfDay(hhmm: string): string {
  const [h, m] = hhmm.split(":").map(Number);
  if (h === undefined || m === undefined || Number.isNaN(h) || Number.isNaN(m)) return hhmm;
  return date(new Date(2000, 0, 1, h, m), { hour: "numeric", minute: "2-digit" });
}
