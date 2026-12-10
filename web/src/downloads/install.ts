// Installing Bosh as an app (DESIGN.md#downloads, "Install tip"): where
// keeping downloads works in the browser's tab (Chrome, Edge, Safari on a
// Mac, Android), installed, the browser is less likely to clear them. The
// browser's own prompt where it offers one (`beforeinstallprompt`, heard
// as the app loads); Safari on a Mac says how instead. Put away, the tip
// isn't shown in this browser again.
import { useSyncExternalStore } from "react";
import { apple, installed } from "./device";

/** How Bosh is installed here: the browser's own prompt, or Safari on a Mac's menu. */
export type InstallHow = "prompt" | "android" | "macSafari";

interface InstallPrompt extends Event {
  prompt: () => Promise<void>;
  userChoice: Promise<{ outcome: "accepted" | "dismissed" }>;
}

const KEY = "bosh.downloads.installTip";
const watchers = new Set<() => void>();
let offered: InstallPrompt | null = null;
let gone = false;
const changed = () => watchers.forEach((watcher) => watcher());

globalThis.addEventListener?.("beforeinstallprompt", (event) => {
  // Kept for the tip's Install, not shown by the browser on its own.
  event.preventDefault();
  offered = event as InstallPrompt;
  changed();
});
globalThis.addEventListener?.("appinstalled", () => {
  offered = null;
  gone = true;
  changed();
});

function putAway(): boolean {
  try {
    return localStorage.getItem(KEY) === "off";
  } catch {
    return false;
  }
}

/** Safari on a Mac: no prompt, but File › Add to Dock. */
function macSafari(): boolean {
  const ua = globalThis.navigator?.userAgent ?? "";
  return /Macintosh/.test(ua) && /Safari\//.test(ua) && !/Chrome|Chromium|Edg|Firefox/.test(ua) && !apple();
}

function how(): InstallHow | null {
  if (gone || installed() || putAway()) return null;
  if (offered) return /Android/.test(globalThis.navigator?.userAgent ?? "") ? "android" : "prompt";
  return macSafari() ? "macSafari" : null;
}

/** How Bosh can be installed here, while the tip's to be shown; null where it isn't. */
export function useInstallHow(): InstallHow | null {
  return useSyncExternalStore((watcher) => {
    watchers.add(watcher);
    return () => void watchers.delete(watcher);
  }, how);
}

/** Install: the browser's own prompt; true once it's installed. */
export async function install(): Promise<boolean> {
  const prompt = offered;
  if (!prompt) return false;
  await prompt.prompt();
  const { outcome } = await prompt.userChoice;
  offered = null;
  if (outcome === "accepted") gone = true;
  changed();
  return outcome === "accepted";
}

/** Not now: the tip goes, and isn't shown in this browser again. */
export function putTipAway() {
  try {
    localStorage.setItem(KEY, "off");
  } catch {
    // Not kept: shown again next time.
  }
  gone = true;
  changed();
}
