// Quick Connect's address with the code filled in (`/quick-connect/482913`,
// specs/web.md#signing-in): the code is kept for this tab until the page
// takes it, so signing in first doesn't lose it, and signing in lands there.
const KEY = "bosh.quick-connect";

/** Six digits, else nothing: what an address may fill in. */
export function codeFrom(text: string | null | undefined): string | null {
  const digits = (text ?? "").replace(/[\s-]/g, "");
  return /^\d{6}$/.test(digits) ? digits : null;
}

export function rememberCode(code: string): void {
  try {
    sessionStorage.setItem(KEY, code);
  } catch {
    // Storage refused (a private window): the page opens without it.
  }
}

/** The code an address filled in, once: taken, it's forgotten. */
export function takeCode(): string | null {
  try {
    const code = codeFrom(sessionStorage.getItem(KEY));
    sessionStorage.removeItem(KEY);
    return code;
  } catch {
    return null;
  }
}

/** Where signing in lands: Quick Connect while a code waits for it, else Home. */
export function landing(): string {
  try {
    return codeFrom(sessionStorage.getItem(KEY)) ? "/account/quick-connect" : "/";
  } catch {
    return "/";
  }
}
