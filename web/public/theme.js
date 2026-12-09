// How Bosh looks (DESIGN.md#theme), applied before the page draws, so it
// never flashes; a file of its own, as the server's Content-Security-Policy
// allows no inline script.
//
// - Light or dark: the system's setting, or light or dark as someone picks
//   it in the user menu. Kept in this browser alone (`bosh-theme`).
// - The profile's theme, font set and text size (accounts.md#appearance):
//   kept on the server; the last profile's is kept here too (`bosh-look`,
//   shell/look.ts), only to draw them before the server answers. Pages
//   before a profile is chosen (sign-in, setup, "Who's watching?", an
//   invitation) stay Bosh's own. A name this client doesn't know is Bosh's.
(() => {
  const root = document.documentElement;
  let choice = "system";
  try {
    choice = localStorage.getItem("bosh-theme") || "system";
  } catch {
    // Storage refused: the system's setting.
  }
  if (choice === "light" || choice === "dark") root.dataset.theme = choice;

  // The client's own path, below where it's served from: this file's folder
  // (`/`, or `/demo/` for the demo).
  const src = document.currentScript && document.currentScript.src;
  const base = src ? new URL(".", src).pathname : "/";
  const path = location.pathname.startsWith(base) ? location.pathname.slice(base.length - 1) : location.pathname;
  const before = /^\/(sign-in|setup|invite|profiles)(\/|$)/.test(path);
  if (before) {
    root.dataset.beforeProfile = "";
    return;
  }
  let look = null;
  try {
    look = JSON.parse(localStorage.getItem("bosh-look") || "null");
  } catch {
    // Storage refused, or not a look: Bosh's own.
  }
  if (!look || typeof look !== "object") return;
  if (["tide", "plum", "cocoa", "slate"].includes(look.theme)) root.dataset.palette = look.theme;
  if (["plain", "clear", "marquee"].includes(look.fonts)) root.dataset.fonts = look.fonts;
  if (look.size === "larger") root.dataset.size = "larger";
})();
