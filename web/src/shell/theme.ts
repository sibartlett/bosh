// Appearance (DESIGN.md#theme): the system's, or light or dark pinned in
// this browser. public/theme.js applies what's kept before the page draws;
// this changes it while the page is open.

export type Theme = "system" | "light" | "dark";

const key = "bosh-theme";

export function storedTheme(): Theme {
  try {
    const kept = localStorage.getItem(key);
    return kept === "light" || kept === "dark" ? kept : "system";
  } catch {
    return "system";
  }
}

export function applyTheme(theme: Theme) {
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
  try {
    if (theme === "system") localStorage.removeItem(key);
    else localStorage.setItem(key, theme);
  } catch {
    // Storage refused: kept for this page only.
  }
}
