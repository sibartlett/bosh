// Shows as phase 1b2 builds them (PLAN.md): the cases a real library has
// that the sample shows didn't. Loaded after kids.js and before states.js,
// so every page and the player read the same shows.
//
// An episode is [number, title, minutes, aired, summary, still, notes]; the
// notes, when there are any:
//   missing   the show has the episode, but the library has no file for it
//   withPrev  in one file with the episode before it, with no chapters to
//             split them, so the two are one row and play together
//   labels    the owner's labels on this episode alone (catalog.md → Access)
(() => {
  const show = (id) => shows.find((s) => s.id === id);
  const note = (id, season, number, value) => {
    const ep = show(id)
      ?.seasons.find((s) => s.number === season)
      ?.episodes.find((e) => e[0] === number);
    if (ep) ep[6] = { ...ep[6], ...value };
  };

  // Specials (season 0): Ted Lasso's two NBC Sports shorts, before the show.
  show("show-ted-lasso")?.seasons.push({
    number: 0,
    episodes: [
      [
        1,
        "An American Coach in London",
        5,
        "2013-08-03",
        "NBC Sports hires a college football coach from Kansas to manage Tottenham Hotspur, ahead of its Premier League coverage.",
        "",
      ],
      [
        2,
        "The Return of an American Coach in London",
        6,
        "2014-08-16",
        "Ted Lasso is back for another season, now coaching in the Premier League for real.",
        "",
        { missing: true },
      ],
    ],
  });

  // Silo's second season is only partly here: no files for episodes 7 and 8.
  note("show-silo", 2, 7, { missing: true });
  note("show-silo", 2, 8, { missing: true });

  // Dark Matter's first two episodes came as one file, S01E01-E02, with no chapters.
  note("show-dark-matter", 1, 2, { withPrev: true });

  // The owner labeled one Ted Lasso episode Too sad, which Robin's limits hide
  // (household.js). A limited profile sees a smaller show, never a fenced
  // one: the episode is gone for Robin, as the server's queries leave it out.
  note("show-ted-lasso", 2, 8, { labels: ["Too sad"] });
  if (mock.profile.id === "robin") {
    const season = show("show-ted-lasso")?.seasons.find((s) => s.number === 2);
    if (season) season.episodes = season.episodes.filter((e) => !e[6]?.labels?.includes("Too sad"));
  }
})();

addMock(
  "Shows (phase 1b2)",
  `
  <a href="#shows">TV Shows, with their badges</a>
  <a href="#show/show-slow-horses">Slow Horses: Up next and progress</a>
  <a href="#show/show-slow-horses/season-5/episode-4">An episode opened from its address</a>
  <a href="#show/show-stick/season-2">Stick: an episode still to come</a>
  <a href="#show/show-silo/season-2">Silo: a season only partly here</a>
  <a href="#show/show-dark-matter/season-1">Dark Matter: two episodes in one file</a>
  <a href="#show/show-ted-lasso/season-0">Ted Lasso: Specials</a>
  <a href="#show/nm-severance">A show waiting for a match</a>
  <p class="mock-note">Robin's limits hide what's labeled Too sad: one Ted Lasso episode.</p>
  <button type="button" data-as="robin">See it as Robin</button>
  <button type="button" data-as="simon">See it as Simon</button>
  <a href="#show/show-ted-lasso/season-2">Ted Lasso, season 2</a>`,
).addEventListener("click", (e) => {
  const as = e.target.closest("[data-as]");
  if (!as) return;
  try {
    sessionStorage.setItem("bosh-profile", as.dataset.as);
  } catch {}
  location.reload();
});
