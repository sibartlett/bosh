// The link survives signing in (including a trip through the provider)
// in this tab only. A fragment never reaches the server's request log.
const key = "bosh.verify-email";
export const verifyPath = "/account/email/verify";

export function keepEmailLink(hash: string) {
  if (!/^#[a-f0-9]{64}$/.test(hash)) return;
  try {
    sessionStorage.setItem(key, JSON.stringify({ hash, at: Date.now() }));
  } catch {
    /* Private storage may be unavailable. */
  }
}
export function emailLanding() {
  try {
    const { hash, at } = JSON.parse(sessionStorage.getItem(key) ?? "{}");
    if (typeof hash === "string" && /^#[a-f0-9]{64}$/.test(hash) && Date.now() - at < 600_000) return verifyPath + hash;
  } catch {
    /* Sign in normally. */
  }
  return null;
}
export function forgetEmailLink() {
  try {
    sessionStorage.removeItem(key);
  } catch {
    /* Nothing kept. */
  }
}
