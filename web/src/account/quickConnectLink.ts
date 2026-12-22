import { emailLanding } from "./emailLink";
// Quick Connect's address with the code filled in (`/quick-connect/482913`,
// specs/web.md#signing-in): the code is kept for this tab until the page
// takes it, so signing in first doesn't lose it, and signing in lands there.
// Kept no longer than a code lasts, so a link opened and left doesn't send a
// much later sign-in there.
const KEY = "bosh.quick-connect";
const KEPT_FOR = 10 * 60_000;

/** Six digits, else nothing: what an address may fill in. */
export function codeFrom(text: string | null | undefined): string | null {
  const digits = (text ?? "").replace(/[\s-]/g, "");
  return /^\d{6}$/.test(digits) ? digits : null;
}

export function rememberCode(code: string): void {
  try {
    sessionStorage.setItem(KEY, JSON.stringify({ code, at: Date.now() }));
  } catch {
    // Storage refused (a private window): the page opens without it.
  }
}

/** The code kept, while it's recent. */
function kept(): string | null {
  try {
    const { code, at } = JSON.parse(sessionStorage.getItem(KEY) ?? "null") as { code?: string; at?: number };
    return typeof at === "number" && Date.now() - at < KEPT_FOR ? codeFrom(code) : null;
  } catch {
    return null;
  }
}

/** The code an address filled in, once: taken, it's forgotten. */
export function takeCode(): string | null {
  const code = kept();
  try {
    sessionStorage.removeItem(KEY);
  } catch {
    // Storage refused: nothing was kept.
  }
  return code;
}

/**
 * Where signing in or choosing a profile lands: a kept verification link,
 * which only a main profile can use, then Quick Connect while a code waits
 * for it, else Home.
 */
export function landing(main = true): string {
  return (main && emailLanding()) || (kept() ? "/account/quick-connect" : "/");
}
