// Appearance: the system's setting, or light or dark as someone picks it.
// Kept in this browser, and applied before the page draws so it never flashes.
// Any radio group named "theme", or marked data-theme-choice, shows and changes it.
//
// The profile's theme, font set and text size (accounts.md → Appearance) are kept on
// the server and follow the profile everywhere. The mockup has no server, so
// it keeps them in local storage, per profile, standing in for it; the client
// keeps the last profile's in local storage too, only to draw them before the
// server answers. Applied here, before the page draws, as data-palette and
// data-fonts and data-size on the root. Pages before a profile is chosen (sign-in, "Who's
// watching?", setup) say so with data-before-profile and stay Bosh's.
(() => {
  const key = "bosh-theme";
  const root = document.documentElement;
  let choice = "system";
  try {
    choice = localStorage.getItem(key) || "system";
  } catch {}

  const apply = (value) => {
    if (value === "light" || value === "dark") root.dataset.theme = value;
    else delete root.dataset.theme;
  };
  const show = () =>
    document.querySelectorAll('input[name="theme"], input[data-theme-choice]').forEach((input) => {
      input.checked = input.value === choice;
    });

  // The profile's theme and font set. Two sample profiles start with their own,
  // so switching profile shows them following the profile.
  const lookKey = "bosh-mock-looks";
  const starting = {
    alex: { palette: "tide", fonts: "bosh" },
    kids: { palette: "plum", fonts: "clear", size: "larger" },
  };
  let looks = {};
  try {
    looks = JSON.parse(localStorage.getItem(lookKey)) || {};
  } catch {}
  const lookOf = (id) => ({ palette: "bosh", fonts: "bosh", size: "standard", ...starting[id], ...looks[id] });
  const paint = (look) => {
    if (look.palette && look.palette !== "bosh") root.dataset.palette = look.palette;
    else delete root.dataset.palette;
    if (look.fonts && look.fonts !== "bosh") root.dataset.fonts = look.fonts;
    else delete root.dataset.fonts;
    if (look.size === "larger") root.dataset.size = "larger";
    else delete root.dataset.size;
  };
  let profile = "simon";
  try {
    profile = sessionStorage.getItem("bosh-profile") || "simon";
  } catch {}

  apply(choice);
  if (!root.hasAttribute("data-before-profile")) paint(lookOf(profile));
  window.boshTheme = {
    show,
    look: lookOf,
    // Saving a profile's choice; the page redraws in it at once if it's the current profile's.
    save(id, change) {
      looks[id] = { ...lookOf(id), ...change };
      try {
        localStorage.setItem(lookKey, JSON.stringify(looks));
      } catch {}
      if (id === profile) paint(looks[id]);
    },
    // Switching profile draws the page in the new profile's choice.
    use(id) {
      profile = id;
      paint(lookOf(id));
    },
  };
  document.addEventListener("DOMContentLoaded", show);
  document.addEventListener("change", (event) => {
    const input = event.target.closest('input[name="theme"], input[data-theme-choice]');
    if (!input) return;
    choice = input.value;
    apply(choice);
    try {
      localStorage.setItem(key, choice);
    } catch {}
    show();
  });
})();

// A name's first letter as it's read, a flag or an emoji whole: a library's, in the collapsed sidebar.
window.boshFirstLetter = (name) => {
  const text = name.trim();
  const letters = Intl.Segmenter ? Array.from(new Intl.Segmenter().segment(text), (s) => s.segment) : [...text];
  return (letters[0] ?? "?").toUpperCase();
};

// A profile's initial, for its circle, as HTML: its first letter, a flag or an emoji upright, where letters are italic.
window.boshInitial = (name) => {
  const letter = window.boshFirstLetter(name);
  const shown = letter.replace(/[&<>]/g, (c) => `&#${c.charCodeAt(0)};`);
  return /\p{Emoji}\uFE0F|\p{Emoji_Presentation}(?!\uFE0E)/u.test(letter)
    ? `<span style="font-style: normal">${shown}</span>`
    : shown;
};
