// Appearance (DESIGN.md#theme): the system's setting, or light or dark as
// someone picks it in the user menu. Kept in this browser and applied
// before the page draws, so it never flashes; a file of its own, as the
// server's Content-Security-Policy allows no inline script.
(() => {
  let choice = "system";
  try {
    choice = localStorage.getItem("bosh-theme") || "system";
  } catch {
    // Storage refused: the system's setting.
  }
  if (choice === "light" || choice === "dark") document.documentElement.dataset.theme = choice;
})();
