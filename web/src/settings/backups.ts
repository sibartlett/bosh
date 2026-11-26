// What Settings → Backups and restoring at first start share
// (specs/ops.md#backups, #restoring): the page's query, calls that keep the
// server's error code (a wrong passphrase, a damaged or newer backup),
// uploading a backup file, waiting for the server to come back on the
// restored backup, and the note the sign-in page reads to say it was
// restored.
import { api, call, confirming, Failure } from "../api";
import { date } from "../format";
import { locale, t } from "../i18n";
import type { components } from "../schema";

export type BackupsPage = components["schemas"]["BackupsPage"];
export type BackupEntry = components["schemas"]["BackupEntry"];
export type BackupFacts = components["schemas"]["BackupFacts"];
export type Uploaded = components["schemas"]["Uploaded"];
export type BackupFailure = components["schemas"]["BackupFailure"];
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
 * upload or, with the setup code, to a new server's. Not through `api`'s
 * own fetch, which keeps a copy of every request's body to send again once
 * administration is confirmed: a backup can be gigabytes, and a file can
 * simply be read again.
 */
export async function uploadBackup(file: Blob, setupCode?: string): Promise<Uploaded> {
  const path = setupCode === undefined ? "/api/v1/server/backups/uploads" : "/api/v1/auth/setup/backups";
  const send = () => {
    const headers = new Headers({ "X-Requested-With": "web", "Accept-Language": locale(), "Content-Type": "application/octet-stream" });
    if (setupCode !== undefined) headers.set("X-Setup-Code", setupCode);
    return globalThis.fetch(new Request(`${globalThis.location?.origin ?? ""}${path}`, { method: "POST", body: file, headers, credentials: "same-origin" }));
  };
  const answered = async (): Promise<{ data?: Uploaded; error?: unknown; response: Response }> => {
    // A new server's upload has the setup code, and no administration to confirm.
    const response = setupCode === undefined ? await confirming(send) : await send();
    const body: unknown = await response.json().catch(() => undefined);
    return response.ok ? { data: body as Uploaded, response } : { error: body, response };
  };
  return callWithCode(answered());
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
      const stop = () => {
        clearTimeout(wait);
        done();
      };
      const wait = setTimeout(() => {
        signal.removeEventListener("abort", stop);
        done();
      }, askEvery);
      signal.addEventListener("abort", stop, { once: true });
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
/** How long the note stands: a restore that never finished, or a sign-in in another tab, leaves it behind. */
const restoredFor = 60 * 60_000;

/** Notes, for the sign-in page, that the server was restored to the backup made at `made`. */
export function noteRestored(made: string) {
  try {
    sessionStorage.setItem(restoredKey, JSON.stringify({ made, at: Date.now() }));
  } catch {
    // Storage refused: sign-in says only that the session ended.
  }
}

/** When the backup the server was restored to was made, if this browser restored it lately. */
export function restoredFrom(): string | null {
  try {
    const note = JSON.parse(sessionStorage.getItem(restoredKey) ?? "null") as { made?: unknown; at?: unknown } | null;
    if (note && typeof note.made === "string" && typeof note.at === "number" && Date.now() - note.at < restoredFor) return note.made;
  } catch {
    // Unreadable: as if there were none.
  }
  return null;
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

/** When the next backup runs: "today at 3:00 AM", "tomorrow at 3:00 AM", else "Nov 28 at 3:00 AM". */
export function nextAt(time: string, now: Date = new Date()): string {
  const then = new Date(time);
  if (Number.isNaN(then.getTime())) return time;
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(then) - day(now)) / 86_400_000);
  const at = date(then, { hour: "numeric", minute: "2-digit" });
  if (days === 0) return t("backups:status.today", { time: at });
  if (days === 1) return t("backups:status.tomorrow", { time: at });
  return t("backups:status.onDay", { day: date(then, { month: "short", day: "numeric" }), time: at });
}

/** "3:00 AM" for `HH:MM`, as the language shown writes a time of day. */
export function timeOfDay(hhmm: string): string {
  const [h, m] = hhmm.split(":").map(Number);
  if (h === undefined || m === undefined || Number.isNaN(h) || Number.isNaN(m)) return hhmm;
  return date(new Date(2000, 0, 1, h, m), { hour: "numeric", minute: "2-digit" });
}

/**
 * Why a backup failed, in words: its reason worded here, with the folder
 * and what the system said put in as they are (specs/api.md#languages);
 * one without a reason known here, by the server's English.
 */
export function failedBecause(failure: BackupFailure): string {
  const values: Record<string, string | undefined> = failure.reason_values ?? {};
  const said = values.said ?? "";
  switch (failure.reason) {
    case "no_folder":
      return t("backups:failed.reasons.noFolder", { folder: values.folder ?? "" });
    case "folder_unusable":
      return t("backups:failed.reasons.folderUnusable", { folder: values.folder ?? "", said });
    case "cant_write":
      return t("backups:failed.reasons.cantWrite", { path: values.path ?? "", said });
    case "check_failed":
      return t("backups:failed.reasons.checkFailed", { said });
    case "database":
      return t("backups:failed.reasons.database", { said });
    case "uploads":
      return t("backups:failed.reasons.uploads", { said });
    case "no_keys":
      return t("backups:failed.reasons.noKeys");
    case "busy":
      return t("backups:failed.reasons.busy");
    default:
      // The server's English, a clause: a sentence of its own here.
      return sentence(failure.error);
  }
}

/** `clause` as a sentence: a capital first, and a full stop at the end where it has none. */
function sentence(clause: string): string {
  const text = clause.trim();
  if (!text) return text;
  const capital = text.charAt(0).toUpperCase() + text.slice(1);
  return /[.!?…]$/.test(capital) ? capital : `${capital}.`;
}
