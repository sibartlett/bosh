// Appearance: the system's setting, or light or dark as someone picks it.
// Kept in this browser, and applied before the page draws so it never flashes.
// Any radio group named "theme" on the page shows and changes it.
(() => {
  const key = 'bosh-theme';
  const root = document.documentElement;
  let choice = 'system';
  try { choice = localStorage.getItem(key) || 'system'; } catch {}

  const apply = value => {
    if (value === 'light' || value === 'dark') root.dataset.theme = value;
    else delete root.dataset.theme;
  };
  const show = () => document.querySelectorAll('input[name="theme"]')
    .forEach(input => { input.checked = input.value === choice; });

  apply(choice);
  window.boshTheme = { show };
  document.addEventListener('DOMContentLoaded', show);
  document.addEventListener('change', event => {
    const input = event.target.closest('input[name="theme"]');
    if (!input) return;
    choice = input.value;
    apply(choice);
    try { localStorage.setItem(key, choice); } catch {}
  });
})();
