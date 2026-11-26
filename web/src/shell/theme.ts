// Appearance (DESIGN.md#theme): the system's, or light or dark pinned in
// this browser. public/theme.js applies what's kept before the page draws;
// this changes it while the page is open.

import { useSyncExternalStore } from "react";
import type { IconName } from "../ui";

export type Theme = "system" | "light" | "dark";

/** The choices, with their icons: the user menu's and setup's. Their names are `common:themes.<theme>`. */
export const themes: [Theme, IconName][] = [
  ["system", "system"],
  ["light", "sun"],
  ["dark", "moon"],
];

const key = "bosh-theme";

export function storedTheme(): Theme {
  try {
    const kept = localStorage.getItem(key);
    return kept === "light" || kept === "dark" ? kept : "system";
  } catch {
    return "system";
  }
}

/** This page's choice: what's kept, then what's applied, even if keeping it is refused. */
let current: Theme | undefined;
/** Who shows the choice (the user menu, setup, Appearance), told when it changes so they agree. */
const watchers = new Set<() => void>();
const watch = (changed: () => void) => {
  watchers.add(changed);
  return () => {
    watchers.delete(changed);
  };
};
const snapshot = () => (current ??= storedTheme());

// Chosen in another tab: this one follows, as its next page load would.
if (typeof window !== "undefined") {
  window.addEventListener("storage", (event) => {
    if (event.key !== null && event.key !== key) return;
    const theme = storedTheme();
    if (theme === "system") delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = theme;
    current = theme;
    watchers.forEach((changed) => changed());
  });
}

/** This browser's choice, kept in step wherever it's shown. */
export function useTheme(): Theme {
  return useSyncExternalStore(watch, snapshot);
}

export function applyTheme(theme: Theme) {
  current = theme;
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
  try {
    if (theme === "system") localStorage.removeItem(key);
    else localStorage.setItem(key, theme);
  } catch {
    // Storage refused: kept for this page only.
  }
  watchers.forEach((changed) => changed());
}

/** Forgets this page's choice, so the next look reads what's kept: for tests. */
export function forgetTheme() {
  current = undefined;
}
