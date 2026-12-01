// What a limited profile sees (phase 1b's household test, PLAN.md): Home,
// a library, search and a work's page from the same few works, with no
// trace of the rest. Loaded after sample.js and before states.js, so the
// states and the player read the profile's own view of the catalog.
// The server does this in its queries; the mockup trims its sample data.
(() => {
  // Kids Movies' works, for everyone who sees that library.
  const kidsIds = [
    "film-1440401528",
    "film-286621192",
    "film-1592867461",
    "film-344796733",
    "film-581019360",
    "film-1338530881",
    "film-1886871755",
    "film-6779829484",
    "film-6791110621",
    "film-1817243265",
    "film-6800063149",
    "film-6805025142",
  ];
  const kidsLib = accessibleLibraries.find((l) => l.id === "kids-movies");
  serverSample.libraries.find((l) => l.id === "kids-movies").locations[0].files = 82;

  // Kids' limits (household.js): Kids Movies only, up to age 9, no unrated
  // works (Rudolph), nothing labeled Scary (The Sheep Detectives), Family
  // Night always (How to Train Your Dragon, rated 12A). Theo's: Kids Movies,
  // up to age 6, no unrated works, no labels, so nothing rated PG or 12A.
  const limited = ["kids", "theo"].includes(mock.profile.id);
  if (!limited) {
    kidsLib.items = kidsIds.map((id) => films.find((f) => f[0] === id));
    return;
  }
  const hidden =
    mock.profile.id === "kids"
      ? ["film-6800063149", "film-1592867461"]
      : ["film-6800063149", "film-1592867461", "film-344796733", "film-581019360", "film-1817243265", "film-286621192"];
  const sees = new Set(kidsIds.filter((id) => !hidden.includes(id)));
  for (let i = films.length - 1; i >= 0; i--) if (!sees.has(films[i][0])) films.splice(i, 1);
  shows.length = 0;
  kidsLib.items = films;
  // Its libraries, in the sidebar: Kids Movies, and its own playlists.
  for (let i = accessibleLibraries.length - 1; i >= 0; i--)
    if (!["kids-movies", "playlists"].includes(accessibleLibraries[i].id)) accessibleLibraries.splice(i, 1);
  paintDestinations();
  for (let i = playlists.length - 1; i >= 0; i--) {
    playlists[i].items = playlists[i].items.filter((id) => sees.has(id));
    if (!playlists[i].items.length) playlists.splice(i, 1);
  }
  for (let i = collections.length - 1; i >= 0; i--) {
    collections[i].items = collections[i].items.filter((id) => sees.has(id));
    if (!collections[i].items.length) collections.splice(i, 1);
  }
  // What it's in the middle of: Shrek.
  featured = films.find((f) => f[0] === "film-1338530881");
  heroStill = "stills/1338530881.jpg";
  resumePoint.percent = 38;
  resumePoint.remaining = "56 min left";
  // Toy Story 5: its HD copy, the only one in a library Kids sees, is on the
  // unplugged USB disk. The 4K copy in Movies isn't Kids' to see, so it's
  // unavailable here, and nothing says another copy exists.
  serverSample.unavailable.length = 0;
  serverSample.unavailable.push("film-6791110621");
  serverSample.copies["film-6791110621"] = serverSample.copies["film-6791110621"].filter(
    (c) => c.location !== "loc-movies",
  );
  // Nothing needing a match or with problems reaches a member.
  serverSample.needsMatch.length = 0;
  serverSample.noMetadata.length = 0;
})();

// A work's address that the profile can't see answers as one that doesn't
// exist, for everyone: "Nothing here", never "hidden".
renderHooks.push((parts) => {
  if (!["title", "show", "play"].includes(parts[0]) || !parts[1]) return;
  const known =
    parts[0] === "title"
      ? films.some((f) => f[0] === parts[1])
      : parts[0] === "show"
        ? shows.some((s) => s.id === parts[1])
        : films.some((f) => f[0] === parts[1]) || shows.some((s) => s.id === parts[1]);
  if (known) return;
  document.title = "Bosh · Nothing here";
  // Nowhere in the sidebar is where you are.
  document
    .querySelectorAll(":is(#destinations, .mobile-nav, #mobile-libraries) [aria-current]")
    .forEach((a) => a.removeAttribute("aria-current"));
  view.className = "library";
  view.innerHTML = emptyState(
    "search",
    "Nothing here",
    "This address doesn't lead to anything in your libraries. Search for what you were after, or go back Home.",
    '<a class="empty-action" href="#home">Go to Home</a>',
    "h1",
  );
});

addMock(
  "A limited profile (phase 1b)",
  `
  <p class="mock-note">The household test: Toy Story 5's HD copy is in Kids Movies on an unplugged USB disk; its 4K copy is in Movies, which Kids doesn't see.</p>
  <button type="button" data-as="kids">See it as Kids</button>
  <button type="button" data-as="simon">See it as Simon</button>
  <a href="#home">Home</a>
  <a href="#kids-movies">Kids Movies</a>
  <a href="?available=Available#kids-movies">Kids Movies, available only</a>
  <a href="#library">Movies (Simon's)</a>
  <a href="#search/toy">Search: “toy”</a>
  <a href="#search/tenet">Search: “tenet” (nothing, for Kids)</a>
  <a href="#title/film-6791110621">Toy Story 5's page</a>
  <a href="#play/film-6791110621/start">Starting Toy Story 5</a>
  <a href="#title/film-1538251548">Tenet's address, as Kids</a>`,
).addEventListener("click", (e) => {
  const as = e.target.closest("[data-as]");
  if (!as) return;
  try {
    sessionStorage.setItem("bosh-profile", as.dataset.as);
  } catch {}
  location.reload();
});
