// Requests through Radarr and Sonarr (phase 7; DESIGN.md → Requests;
// specs/automation.md#phase-7-requests-through-radarr-and-sonarr,
// specs/catalog.md#requests-rows). Loaded after the feature scripts; it adds:
//
// - the one Request control and its states, on a work's page, a show's
//   missing seasons, a box set's films that aren't here, a person's other
//   work, More like this, Search everywhere, and My List;
// - the page of a title that isn't here (#tmdb/<id>), which becomes the
//   work's page, with its progress, once it's requested;
// - Requests (#requests): the profile's requests as a row of cards, then rows
//   of titles that aren't here to request (RQ9, in Discover's place);
// - a row's See all (#requests/list/<kind>): its whole list as a grid (RQ12);
// - All requests (#requests/all, #requests/all/everyone), every request grouped;
// - and Settings → Automation.
//
// The mockup's switches, in the address:
//   ?rq=off       No Radarr or Sonarr connection: nothing offers Request,
//                 and Settings has no Automation.
//   ?rq=radarr    Only Radarr: films can be requested, shows can't.
//   ?rq=trouble   Radarr can't be reached.
//   ?rq=failing   Radarr answers, but it's having trouble.
//   ?rq=empty     Nobody has requested anything yet.
//   ?rq=gone      Silo's season 2 was requested: one of its episodes came and
//                 was deleted since, and the other is on its way. On Requests,
//                 Contact came and was deleted, Ted Lasso's seasons lost one,
//                 and a film's folder can't be reached for now.
//   ?rq=done      Nothing in progress: Simon's requests are watched or followed.
//   ?lists=none   TMDB's lists not fetched yet: Requests has no rows.
//   ?lists=thin   Only one of Requests' rows has a line's worth.
//   ?lists=done   Every title on TMDB's lists is here or requested: See all's
//                 empty state.
//   ?lists=slow   A See all still loading.
//   ?tmdb=off     No TMDB key: no rows and no titles that aren't here, apart
//                 from the pages of those already requested; Connections says
//                 TMDB has no key.
//
// Titles that aren't here have TMDB's posters; the mockup stands its stock
// pictures in for them, lettered with the title. Air and release dates of
// titles that aren't here are made up. The real client gets all of this
// from the server, which has already applied the profile's limits.
(() => {
  const esc = escapeText;
  const params = new URLSearchParams(location.search);
  const rqMode = params.get("rq") || "";
  // TMDB's lists for Requests' rows: ?lists=none not fetched yet, ?lists=thin only one row long enough.
  const lists = params.get("lists") || "";
  // ?tmdb=off: no TMDB key. Settings → Connections (admin.js) holds the key, so adding or
  // removing one there is seen here too.
  const tmdbOff = () => (window.boshAdmin?.hasTmdbKey ? !window.boshAdmin.hasTmdbKey() : params.get("tmdb") === "off");
  const isTV = () => document.documentElement.classList.contains("tv");
  const isPhone = () => matchMedia("(max-width: 680px)").matches;
  const plural = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;

  const P = {
    request: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18 M12 8v8 M8 12h8",
    ask: "M12 5v14 M5 12h14",
    requests: "M5 4h14v16H5z M9 9h6 M9 13h6 M9 17h3",
    check: "M5 12.5l4.5 4.5L19 7.5",
    clock: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18 M12 7.5V12l3 2",
    search: "M15.5 15.5 21 21 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0",
    arrive: "M3 12h11 M10 8l4 4-4 4 M14 4h6v16h-6",
    alert: "M12 4 2.8 19.5h18.4z M12 10v4.5 M12 17.2h.01",
    play: "M8 5.5v13l10-6.5z",
    remove: "M6.5 6.5l11 11M17.5 6.5l-11 11",
    again: "M4 12a8 8 0 1 0 2.4-5.7M4 4v5h5",
    down: "M7 10l5 5 5-5",
    film: "M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4",
    tv: "M3 7h18v13H3z M8 2l4 5 4-5",
  };
  const ic = (name, cls = "rq-icon") =>
    `<svg class="${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${P[name]}"/></svg>`;

  // A live region of its own, for what changes after a press.
  const live = document.createElement("p");
  live.className = "sr-only";
  live.setAttribute("role", "status");
  document.body.append(live);
  const say = (text) => {
    live.textContent = "";
    setTimeout(() => (live.textContent = text), 60);
  };

  /* ---------- The server's side: connections, libraries' import targets ---------- */

  // Radarr and Sonarr connections (Settings → Automation). Root folder and
  // quality profile are the connection's own; a library may name another
  // of its root folders.
  const RQ = {
    connections:
      rqMode === "off"
        ? []
        : [
            {
              id: "radarr",
              kind: "radarr",
              name: "Radarr",
              address: "http://192.168.1.20:7878",
              key: "a41f",
              root: "/movies",
              roots: [
                ["/movies", "4.2 TB free"],
                ["/kids", "4.2 TB free"],
                ["/movies-4k", "1.1 TB free"],
              ],
              profile: "HD-1080p",
              profiles: ["Any", "SD", "HD-720p", "HD-1080p", "Ultra-HD", "HD - 720p/1080p"],
              version: "5.14",
              health: { trouble: "unreachable", refused: "refused", failing: "failing" }[rqMode] ?? "ok",
              checked: "2 minutes ago",
            },
            ...(rqMode === "radarr"
              ? []
              : [
                  {
                    id: "sonarr",
                    kind: "sonarr",
                    name: "Sonarr",
                    address: "http://192.168.1.20:8989",
                    key: "7c02",
                    root: "/tv",
                    roots: [["/tv", "4.2 TB free"]],
                    profile: "HD-1080p",
                    profiles: ["Any", "SD", "HD-720p", "HD-1080p", "Ultra-HD"],
                    version: "4.0",
                    health: "warning",
                    message: "No indexer is available with RSS sync on. Sonarr won't find new episodes as they air.",
                    checked: "2 minutes ago",
                  },
                ]),
          ],
    // Each library's import target: the connection that takes its requests, and the root folder in it.
    targets: {
      library: { connection: "radarr", root: "/movies" },
      "kids-movies": { connection: "radarr", root: "/kids" },
      shows: { connection: "sonarr", root: "/tv" },
    },
    // Adding the first connection, before any is saved.
    adding: null,
    saved: "",
  };
  const conn = (id) => RQ.connections.find((c) => c.id === id);
  const connected = () => RQ.connections.length > 0;
  // The libraries a request of this kind could go to, for this profile.
  const targetsFor = (kind) =>
    accessibleLibraries.filter((l) => {
      const t = RQ.targets[l.id];
      if (!t || !conn(t.connection)) return false;
      return kind === "show" ? l.id === "shows" : l.items !== undefined && l.id !== "shows";
    });
  // Kids and Theo have limits (kids.js), Robin a label limit (household.js):
  // only a profile that sees the whole server meets titles that aren't here.
  const limited = () => ["kids", "theo", "robin"].includes(mock.profile.id);
  // The Wanting limit: an administrator's main profile always may; the
  // mockup lets Alex and Jamie request, the others not.
  // Whose Wanting limit lets them request (Can do → Requests); an administrator always may.
  const wantingIds = new Set(["alex", "jamie"]);
  const wanting = () => mock.profile.admin || wantingIds.has(mock.profile.id);
  const mayRequest = () => connected() && wanting();
  // Titles that aren't here: only with requests on, to a profile that may request and sees everything,
  // and while there's a TMDB key to find them with (?tmdb=off has none).
  const mayBeyond = () => mayRequest() && !limited();
  const beyond = () => mayBeyond() && !tmdbOff();
  const me = () => mock.profile.id;
  const nameOf = (id) => (id === me() ? "you" : (sampleProfiles[id] || moreProfiles?.[id])?.name || id);

  /* ---------- Titles that aren't here: TMDB references ---------- */

  // [kind, title, year, stand-in picture, overview, release or air date if still to come]
  const T = {
    "tm-catching-fire": [
      "movie",
      "The Hunger Games: Catching Fire",
      2013,
      "forest.jpg",
      "Katniss Everdeen and Peeta Mellark become targets of the Capitol after their victory in the 74th Hunger Games sparks a rebellion in the districts of Panem.",
    ],
    "tm-mockingjay-1": [
      "movie",
      "The Hunger Games: Mockingjay – Part 1",
      2014,
      "north.jpg",
      "Katniss Everdeen reluctantly becomes the symbol of a mass rebellion against the autocratic Capitol.",
    ],
    "tm-mockingjay-2": [
      "movie",
      "The Hunger Games: Mockingjay – Part 2",
      2015,
      "night.jpg",
      "With the nation of Panem in a full scale war, Katniss confronts President Snow in the final showdown.",
    ],
    "tm-sunrise": [
      "movie",
      "The Hunger Games: Sunrise on the Reaping",
      2026,
      "tide.jpg",
      "Twenty-four years before the events of The Hunger Games, the Second Quarter Quell calls twice the tributes into the arena.",
    ],
    "tm-home-alone-3": [
      "movie",
      "Home Alone 3",
      1997,
      "city.jpg",
      "Alex Pruitt, home with chickenpox, finds himself the only one who can stop a gang of international spies.",
    ],
    "tm-dune-2": [
      "movie",
      "Dune: Part Two",
      2024,
      "lake.jpg",
      "Paul Atreides unites with Chani and the Fremen while on a warpath of revenge against the conspirators who destroyed his family.",
    ],
    "tm-dune-3": [
      "movie",
      "Dune: Part Three",
      2026,
      "north.jpg",
      "Paul Atreides, now emperor, faces the war his visions foretold.",
      "2026-12-18",
    ],
    "tm-arrival": [
      "movie",
      "Arrival",
      2016,
      "tide.jpg",
      "A linguist works with the military to communicate with alien lifeforms after twelve mysterious spacecraft appear around the world.",
    ],
    "tm-interstellar": [
      "movie",
      "Interstellar",
      2014,
      "night.jpg",
      "A team of explorers travels through a wormhole in space in an attempt to ensure humanity's survival.",
    ],
    "tm-inception": [
      "movie",
      "Inception",
      2010,
      "city.jpg",
      "A thief who steals corporate secrets through dream-sharing technology is given the inverse task of planting an idea.",
    ],
    "tm-oppenheimer": [
      "movie",
      "Oppenheimer",
      2023,
      "lake.jpg",
      "The story of J. Robert Oppenheimer's role in the development of the atomic bomb during World War II.",
    ],
    "tm-past-lives": [
      "movie",
      "Past Lives",
      2023,
      "forest.jpg",
      "Two deeply connected childhood friends are wrested apart, then reunited for one fateful week twenty years later.",
    ],
    "tm-paddington-2": [
      "movie",
      "Paddington 2",
      2017,
      "city.jpg",
      "Paddington picks up a series of odd jobs to buy the perfect present for his Aunt Lucy's birthday, only for it to be stolen.",
    ],
    "tm-silver-linings": [
      "movie",
      "Silver Linings Playbook",
      2012,
      "tide.jpg",
      "After a stint in a mental institution, Pat Solitano moves back in with his parents and tries to reconcile with his ex-wife.",
    ],
    "tm-martian": [
      "movie",
      "The Martian",
      2015,
      "north.jpg",
      "An astronaut stranded on Mars must find a way to survive and signal to Earth that he is alive.",
    ],
    "tm-knives-out": [
      "movie",
      "Knives Out",
      2019,
      "night.jpg",
      "A detective investigates the death of a patriarch of an eccentric, combative family.",
    ],
    "tm-andor": [
      "show",
      "Andor",
      2022,
      "night.jpg",
      "The tale of the burgeoning rebellion against the Empire, and how people and planets became involved.",
    ],
    "tm-the-bear": [
      "show",
      "The Bear",
      2022,
      "city.jpg",
      "A young chef from the fine dining world comes home to Chicago to run his family's sandwich shop.",
    ],
    "tm-bad-sisters": [
      "show",
      "Bad Sisters",
      2022,
      "tide.jpg",
      "The Garvey sisters have always looked out for one another. When one of their husbands turns up dead, the brothers-in-law investigate.",
    ],
    "tm-shogun": [
      "show",
      "Shōgun",
      2024,
      "lake.jpg",
      "In Japan in the year 1600, Lord Yoshii Toranaga fights for his life as his enemies on the Council of Regents unite against him.",
    ],
    "tm-mr-robot": [
      "show",
      "Mr. Robot",
      2015,
      "forest.jpg",
      "A cyber-security engineer is recruited by a mysterious anarchist to join a group of hacktivists.",
    ],
    "tm-blade-runner": [
      "movie",
      "Blade Runner 2049",
      2017,
      "city.jpg",
      "A young blade runner's discovery of a long-buried secret leads him to track down a former blade runner who's been missing for thirty years.",
    ],
    "tm-sicario": [
      "movie",
      "Sicario",
      2015,
      "tide.jpg",
      "An idealistic FBI agent is enlisted by a government task force to aid in the escalating war against drugs at the border.",
    ],
    "tm-annihilation": [
      "movie",
      "Annihilation",
      2018,
      "forest.jpg",
      "A biologist signs up for a dangerous expedition into a mysterious zone where the laws of nature don't apply.",
    ],
    "tm-contact": [
      "movie",
      "Contact",
      1997,
      "night.jpg",
      "A radio astronomer receives the first message from another world, and the plans for a machine.",
    ],
    // Films coming to cinemas: made up for the mockup, with made-up dates.
    "tm-paper-moons": [
      "movie",
      "Paper Moons",
      2026,
      "night.jpg",
      "Two rival astronomers share a telescope for one winter.",
      "2026-12-04",
    ],
    "tm-glass-harbour": [
      "movie",
      "Glass Harbour",
      2026,
      "lake.jpg",
      "A ferry captain finds the town she left has kept her secret.",
      "2026-12-11",
    ],
    "tm-northbound": [
      "movie",
      "Northbound",
      2027,
      "north.jpg",
      "A night train, a stolen painting, and nine stops to the border.",
      "2027-01-08",
    ],
    "tm-low-tide": [
      "movie",
      "Low Tide",
      2027,
      "tide.jpg",
      "A family returns to the island they swore they'd sold.",
      "2027-01-22",
    ],
    "tm-quiet-hour": [
      "movie",
      "The Quiet Hour",
      2027,
      "forest.jpg",
      "A forest ranger hears a radio call from a station closed for forty years.",
      "2027-02-05",
    ],
    "tm-city-of-kites": [
      "movie",
      "City of Kites",
      2027,
      "city.jpg",
      "A boy and his grandmother build a kite big enough to carry a letter.",
      "2027-02-19",
    ],
  };
  // Only its own references: an address such as #tmdb/constructor names none,
  // rather than reaching the object's prototype.
  Object.setPrototypeOf(T, null);
  // A show's seasons, as TMDB lists them, for the season choice.
  const seasonsOf = {
    "tm-andor": [1, 2],
    "tm-the-bear": [1, 2, 3, 4],
    "tm-bad-sisters": [1, 2],
    "tm-shogun": [1],
    "tm-mr-robot": [1, 2, 3, 4],
  };
  // A box set's films that aren't here, by their title (box-sets.js keeps them without ids).
  const byTitle = Object.fromEntries(Object.entries(T).map(([id, t]) => [t[1].toLowerCase(), id]));

  /* ---------- Requests, and the wants they made ---------- */

  // state: requested · searching · downloading · importing · available · gone · failed
  // gone: some of it came and was deleted since. away: its files can't be reached for now.
  const R = {
    list:
      rqMode === "empty" || rqMode === "off"
        ? []
        : [
            {
              id: "r1",
              ref: "tm-dune-2",
              library: "library",
              by: ["simon", "alex"],
              state: "downloading",
              pct: 42,
              left: "about 25 min",
              when: "2 hours ago",
            },
            {
              id: "r2",
              ref: "tm-andor",
              what: "Season 2",
              library: "shows",
              by: ["alex"],
              state: "importing",
              when: "this morning",
            },
            {
              id: "r3",
              ref: "tm-dune-3",
              library: "library",
              by: ["simon"],
              state: "requested",
              when: "yesterday",
            },
            {
              id: "r4",
              ref: "show-silo",
              what: "Season 3",
              library: "shows",
              by: ["simon"],
              state: "searching",
              when: "2 days ago",
            },
            {
              id: "r5",
              ref: "tm-past-lives",
              library: "library",
              by: ["alex"],
              state: "failed",
              why: "Radarr found no copy that fits its HD-1080p profile.",
              plain: "No copy turned up in the quality this server takes.",
              when: "3 days ago",
            },
            {
              id: "r6",
              ref: "film-1880810604",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "4 days ago",
              done: "yesterday",
              // Simon has watched it: gone from Yours, still on Everyone's until it goes.
              watched: ["simon"],
            },
            {
              id: "r7",
              ref: "tm-the-bear",
              what: "Coming episodes",
              library: "shows",
              // Alex asked too: its page names who made it, its row both.
              by: ["robin", "alex"],
              state: "requested",
              when: "last week",
            },
            // Following: a whole show, all that's out of it here and the rest fetched as each airs.
            {
              id: "r8",
              ref: "show-ted-lasso",
              what: "Whole show",
              airing: true,
              library: "shows",
              by: ["simon"],
              state: "requested",
              when: "last week",
            },
            {
              id: "r9",
              ref: "film-6821732138",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "5 days ago",
              done: "4 days ago",
            },
            {
              id: "r10",
              ref: "film-6793590242",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "6 days ago",
              done: "5 days ago",
            },
            {
              id: "r11",
              ref: "film-6808034868",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "last week",
              done: "6 days ago",
            },
            {
              id: "r12",
              ref: "film-6791110621",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "last week",
              done: "last week",
            },
            {
              id: "r13",
              ref: "film-6825120884",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "2 weeks ago",
              done: "last week",
            },
            {
              id: "r14",
              ref: "film-1338530881",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "2 weeks ago",
              done: "2 weeks ago",
            },
            {
              id: "r15",
              ref: "film-1886871755",
              library: "library",
              by: ["simon"],
              state: "available",
              when: "3 weeks ago",
              done: "2 weeks ago",
            },
            {
              id: "r18",
              ref: "tm-mockingjay-1",
              library: "library",
              by: ["simon"],
              state: "failed",
              why: "Radarr's download client removed the download before it finished.",
              plain: "The copy stopped before it finished.",
              when: "last week",
            },
            // Robin's, made while Robin could request: Robin sees them, and makes no more.
            {
              id: "r16",
              ref: "tm-paddington-2",
              library: "library",
              by: ["robin"],
              state: "downloading",
              pct: 70,
              left: "about 10 min",
              when: "2 weeks ago",
            },
            {
              id: "r17",
              ref: "film-6779829484",
              library: "library",
              by: ["robin"],
              state: "available",
              when: "3 weeks ago",
              done: "2 weeks ago",
            },
          ],
  };
  if (rqMode === "gone") {
    R.list.unshift(
      {
        id: "r21",
        ref: "show-silo",
        what: "Season 2",
        library: "shows",
        by: ["simon"],
        state: "downloading",
        pct: 60,
        left: "about 10 min",
        when: "yesterday",
        gone: true,
      },
      {
        id: "r22",
        ref: "show-ted-lasso",
        what: "Seasons 1 and 2",
        library: "shows",
        by: ["simon"],
        state: "available",
        when: "5 days ago",
        done: "4 days ago",
        gone: true,
      },
      { id: "r23", ref: "tm-contact", library: "library", by: ["simon"], state: "gone", when: "2 weeks ago" },
    );
    R.list.find((r) => r.id === "r9").away = true;
  }
  // Nothing in progress (?rq=done): Simon's only requests are watched or followed.
  if (rqMode === "done") R.list = R.list.filter((r) => ["r6", "r7", "r8"].includes(r.id));
  // A request for a title only one of the household asked for.
  const hasCome = (r) => r.state === "available" || r.state === "gone";
  const wantOf = (ref) => R.list.find((r) => r.ref === ref && !hasCome(r));
  const mine = (r) => r.by.includes(me());
  // Watched: the profile has watched all it asked for (the film, every episode
  // of the seasons). The request stays as it was; it only leaves Yours.
  const watchedBy = (r, who) => (r.watched || []).includes(who);
  const onYours = (r) => mine(r) && !watchedBy(r, me());
  // A whole show or its coming episodes: followed until the show has ended and all of it came.
  const follows = (r) =>
    titleOf(r.ref).kind === "show" && (!r.what || ["Whole show", "Coming episodes"].includes(r.what));
  // Who may remove a request: whoever asked, or an administrator.
  const canRemove = (r) => mine(r) || mock.admin;
  // What a request for some of a show's seasons says (0 is its specials), and the one that asks for season n.
  const seasonWhat = (n) => (n === 0 ? "Specials" : `Season ${n}`);
  const seasonsWhat = (seasons) =>
    seasons.length > 1 ? `Seasons ${seasons.slice(0, -1).join(", ")} and ${seasons.at(-1)}` : seasonWhat(seasons[0]);
  const asksFor = (what, n) =>
    what === seasonWhat(n) || (/^Seasons /.test(what) && what.match(/\d+/g).includes(String(n)));
  const seasonRequest = (id, n) => R.list.find((r) => r.ref === id && asksFor(r.what, n));
  const titleOf = (ref) => {
    if (T[ref]) return { kind: T[ref][0], title: T[ref][1], year: T[ref][2], art: T[ref][3] };
    const f = films.find((x) => x[0] === ref);
    if (f)
      return { kind: "movie", title: bareTitle(f[1], f[2]), year: f[2], poster: `${f[0]}.jpg`, here: `#title/${f[0]}` };
    const s = shows.find((x) => x.id === ref);
    if (s) return { kind: "show", title: s.title, year: s.year, poster: s.poster, here: `#show/${s.id}` };
    return { kind: "movie", title: ref, year: "" };
  };
  const libName = (id) =>
    accessibleLibraries.find((l) => l.id === id)?.name || serverSample.libraries.find((l) => l.id === id)?.name || id;
  const dateLabel = (iso) =>
    new Intl.DateTimeFormat("en", { month: "long", day: "numeric", timeZone: "UTC" }).format(new Date(iso));

  // What a state says: its words, a line under them, its tone, and its
  // words where there's little room (a season's tile, a card).
  function stateText(r) {
    const s = stateWords(r);
    return { ...s, short: { downloading: "On its way", importing: "Almost ready" }[r.state] || s.head };
  }
  function stateWords(r) {
    const t = T[r.ref];
    const comes = t?.[5] && t[5] > today ? t[5] : "";
    switch (r.state) {
      case "requested":
        return {
          head: "Requested",
          sub: comes
            ? `Out ${dateLabel(comes)}`
            : r.what === "Coming episodes" || r.airing
              ? "As each one airs"
              : "Waiting for a copy",
          tone: "wait",
          icon: "clock",
        };
      case "searching":
        return { head: "Looking for a copy", sub: "", tone: "wait", icon: "search" };
      case "downloading":
        return {
          head: `On its way · ${r.pct}%`,
          sub: r.left ? `${r.left[0].toUpperCase()}${r.left.slice(1)} left` : "",
          tone: "go",
          icon: "arrive",
        };
      case "importing":
        return { head: `Adding to ${libName(r.library)}`, sub: "Almost ready", tone: "go", icon: "arrive" };
      case "available":
        if (r.away) return { head: "Can’t play right now", sub: "", tone: "wait", icon: "alert" };
        if (r.gone) return { head: "Partly here", sub: r.done ? `Since ${r.done}` : "", tone: "wait", icon: "request" };
        return { head: "Ready to watch", sub: r.done ? `Since ${r.done}` : "", tone: "done", icon: "check" };
      case "gone":
        return { head: "Not here", sub: "", tone: "wait", icon: "request" };
      case "failed":
        // Radarr's or Sonarr's own words are for administrators; others get what it means.
        return { head: "Couldn’t get it", sub: (mock.admin ? r.why : r.plain) || "", tone: "bad", icon: "alert" };
    }
    return { head: "", sub: "", tone: "", icon: "clock" };
  }
  const whoAsked = (r) => {
    const names = r.by.map(nameOf);
    const list = names.length > 1 ? names.slice(0, -1).join(", ") + " and " + names.at(-1) : names[0];
    return `Requested by ${list}`;
  };

  // On a show's page, only who made it: others who share some of it may have asked for less.
  const whoMade = (r) => whoAsked({ by: [mine(r) ? me() : r.by[0]] });

  /* ---------- Asking: what's requested, and where to ---------- */

  let seq = Math.max(0, ...R.list.map((r) => +r.id.slice(1)));
  function ask(ref, { library, what } = {}) {
    if (location.hash.startsWith("#requests")) {
      keptOnRows.add(ref);
      keptAt = location.hash;
    }
    const kind = titleOf(ref).kind;
    const libs = targetsFor(kind);
    const lib = library || libs[0]?.id;
    // A want is one title, into one library, for one choice of what (a season, all of it…):
    // asking for another season of a show makes a want of its own; asking for the same joins it.
    const same = R.list.find(
      (r) => r.ref === ref && r.library === lib && (r.what || "") === (what || "") && r.state !== "available",
    );
    // From its card or row: what of it has gone.
    const lost = !what && R.list.find((r) => r.ref === ref && r.state === "available" && r.gone && mine(r));
    if (same) {
      if (same.state === "failed" || same.state === "gone") return again(same.id);
      // What had gone is wanted anew, on the same request.
      delete same.gone;
      if (!same.by.includes(me())) same.by.push(me());
    } else if (lost) {
      delete lost.gone;
      Object.assign(lost, { state: "requested", when: "just now" });
    } else
      R.list.unshift({ id: "r" + ++seq, ref, what, library: lib, by: [me()], state: "requested", when: "just now" });
    say(`Requested ${titleOf(ref).title}${libs.length > 1 ? ` for ${libName(lib)}` : ""}.`);
  }
  // Request again: the failed want itself, sent again as it was, while its library
  // still takes requests.
  const canAgain = (r) => mayRequest() && targetsFor(titleOf(r.ref).kind).some((l) => l.id === r.library);
  function again(id) {
    const r = R.list.find((x) => x.id === id);
    if (!r || !canAgain(r)) return;
    // Asked again, it's the newest: first in On the way.
    Object.assign(r, { state: "requested", why: "", plain: "", when: "just now" });
    R.list.splice(R.list.indexOf(r), 1);
    R.list.unshift(r);
    if (!r.by.includes(me())) r.by.push(me());
    const many = targetsFor(titleOf(r.ref).kind).length > 1;
    say(`Requested ${titleOf(r.ref).title} again${many ? ` for ${libName(r.library)}` : ""}.`);
  }
  function removeRequest(id) {
    const r = R.list.find((x) => x.id === id);
    if (!r) return;
    const t = titleOf(r.ref).title;
    // Removing your own request takes you off the want, which goes with the last who asked;
    // an administrator's Remove on someone else's takes the whole request.
    if (r.by.length > 1 && mine(r)) r.by = r.by.filter((p) => p !== me());
    else R.list.splice(R.list.indexOf(r), 1);
    say(`Removed the request for ${t}.`);
  }

  // The choice a Request button opens, when it has one: a show's seasons,
  // and, with more than one library to go to, which.
  let menuSeq = 0;
  // A button that opens the choice, followed by the choice: `button(id)` draws the button.
  // A title can be met twice on one page (Requests' rows), so each menu has its own id.
  const withMenu = (ref, opts, button) => {
    const id = `rq-menu-${ref}-${++menuSeq}`;
    return button(id) + choiceMenu(ref, opts, id);
  };
  function choiceMenu(ref, { seasons, missing } = {}, id) {
    const kind = titleOf(ref).kind;
    const libs = targetsFor(kind);
    const libChoice =
      libs.length > 1
        ? `<fieldset class="rq-field"><legend>Add it to</legend>${libs
            .map(
              (l, i) =>
                `<label class="rq-opt"><input type="radio" name="rq-lib" value="${l.id}"${i === 0 ? " checked" : ""}><span>${esc(l.name)}</span></label>`,
            )
            .join("")}</fieldset>`
        : "";
    const showChoice =
      kind === "show"
        ? `<fieldset class="rq-field"><legend>Which episodes</legend>
        ${
          missing
            ? missing
                .map(
                  (n, i) =>
                    `<label class="rq-opt"><input type="radio" name="rq-what" value="Season ${n}"${i === 0 ? " checked" : ""}><span>Season ${n}<small>${missingNote(ref, n) || "Every episode"}</small></span></label>`,
                )
                .join("") +
              (missing.length > 1
                ? `<label class="rq-opt"><input type="radio" name="rq-what" value="${seasonsWhat(missing)}"><span>Everything that isn’t here<small>${missing.map((n) => `Season ${n}`).join(" and ")}</small></span></label>`
                : "")
            : `<label class="rq-opt"><input type="radio" name="rq-what" value="Whole show" checked><span>All of it<small>Every season, and new ones as they come</small></span></label>`
        }
        <label class="rq-opt"><input type="radio" name="rq-what" value="Coming episodes"><span>Only what’s still to come<small>From the next episode on</small></span></label>
        ${
          !missing && seasons?.length > 1
            ? `<label class="rq-opt"><input type="radio" name="rq-what" value="seasons"><span>Some seasons</span></label>
        <div class="rq-seasons" role="group" aria-label="Seasons">${seasons
          .map(
            (n) =>
              `<label class="rq-check"><input type="checkbox" name="rq-season" value="${n}"${n === seasons.at(-1) ? " checked" : ""}><span>Season ${n}</span></label>`,
          )
          .join("")}</div>`
            : ""
        }</fieldset>`
        : "";
    return `<div class="flyout more-menu rq-menu tv-panel btn-set" id="${id}" popover aria-label="Request ${esc(titleOf(ref).title)}">
      <form class="rq-form" data-rq-form="${ref}">${showChoice}${libChoice}
        <div class="rq-form-actions"><button class="btn primary rq-send">Request</button><button type="button" class="btn quiet" popovertarget="${id}" popovertargetaction="hide">Cancel</button></div>
      </form></div>`;
  }
  // A season's line in the choice, for a show here: how much of it is missing.
  const missingNote = (ref, n) => {
    const show = shows.find((s) => s.id === ref);
    if (!show) return "";
    return allMissing(show, n) ? "Every episode" : `Its ${plural(missingCount(show, n), "episode")} that aren’t here`;
  };
  const needsChoice = (ref) => titleOf(ref).kind === "show" || targetsFor(titleOf(ref).kind).length > 1;

  /* ---------- The Request control, in two sizes ---------- */

  // On a page, over the art: the on-art Request, or the request's state.
  function heroControl(ref, opts = {}) {
    const kind = titleOf(ref).kind;
    const r = wantOf(ref);
    if (r) return heroState(r);
    if (!mayRequest() || (!opts.missing && !beyond()) || !targetsFor(kind).length) return "";
    const label = opts.label || "Request";
    if (needsChoice(ref))
      return withMenu(
        ref,
        opts,
        (id) =>
          `<button class="action rq-ask" popovertarget="${id}" aria-haspopup="true">${ic("request", "rq-icon on-art")}${label}${ic("down", "rq-icon rq-caret")}</button>`,
      );
    return `<button class="action rq-ask" data-rq-ask="${ref}">${ic("request", "rq-icon on-art")}${label}</button>`;
  }
  function heroState(r) {
    const s = stateText(r);
    const bar =
      r.state === "downloading"
        ? `<progress max="100" value="${r.pct}" aria-label="On its way"></progress>`
        : r.state === "importing" || r.state === "searching"
          ? `<span class="rq-busy" aria-hidden="true"></span>`
          : "";
    const { kind } = titleOf(r.ref);
    const who = kind === "show" ? whoMade(r) : whoAsked(r);
    const where = targetsFor(kind).length > 1 ? ` · for ${esc(libName(r.library))}` : "";
    return `<div class="rq-status is-${s.tone}" data-rq-status="${r.id}">
      <p class="rq-status-head">${ic(s.icon)}<span>${esc(s.head)}</span></p>
      ${bar}
      <p class="rq-status-sub">${[s.sub && esc(s.sub), (r.what ? esc(r.what) + " · " : "") + esc(who) + where].filter(Boolean).join("<br>")}</p>
      <div class="rq-status-actions">${r.state === "failed" && canAgain(r) ? `<button class="action rq-ask" data-rq-again="${r.id}">${ic("again", "rq-icon on-art")}Request again</button>` : ""}</div>
    </div>`;
  }

  // Remove, beside My List: the asker's own, or anyone's for an administrator.
  function removeControl(ref) {
    const r = wantOf(ref);
    if (!r || !canRemove(r)) return "";
    return `<button type="button" class="sheet-secondary rq-remove" data-rq-remove="${r.id}">${ic("remove", "icon")}Remove request</button>`;
  }

  // On a card: a small Request under the title, or the state in a line.
  function cardControl(ref) {
    const r = wantOf(ref);
    if (r) {
      const s = stateText(r);
      // A card is narrow: being added says only that it's nearly there.
      const head = r.state === "importing" ? s.short : s.head;
      return `<p class="rq-line is-${s.tone}">${ic(s.icon)}<span>${esc(head)}</span></p>`;
    }
    if (!mayRequest() || !targetsFor(titleOf(ref).kind).length) return "";
    if (needsChoice(ref))
      return withMenu(
        ref,
        { seasons: seasonsOf[ref] },
        (id) =>
          `<button type="button" class="rq-small" popovertarget="${id}" aria-label="Request ${esc(titleOf(ref).title)}">${ic("request")}Request</button>`,
      );
    return `<button type="button" class="rq-small" data-rq-ask="${ref}" aria-label="Request ${esc(titleOf(ref).title)}">${ic("request")}Request</button>`;
  }
  // The stand-in for TMDB's poster: a stock picture, lettered as a poster is.
  const standIn = (ref, cls = "", extra = "") => {
    const t = T[ref];
    return `<span class="cover rq-cover ${cls}"><img src="${t[3]}" alt="" loading="lazy"><span class="rq-letter" aria-hidden="true">${esc(t[1])}</span>${extra}</span>`;
  };
  // A title that isn't here, as a card: its poster, title, year and "Not here", then Request.
  // `plain` leaves out "Not here" where every card is a title that isn't here (Requests' rows).
  function notHereCard(ref, part = "", plain = false) {
    const t = T[ref];
    if (!t) return "";
    const r = wantOf(ref);
    const state = r ? esc(stateText(r).short) : plain ? "" : "Not here";
    const drawn = !r && !part;
    const progress =
      r?.state === "downloading"
        ? `<progress class="rq-card-bar" max="100" value="${r.pct}" aria-hidden="true"></progress>`
        : "";
    return `<div class="card rq-card"><a class="entry" href="#tmdb/${ref}">${standIn(ref, "", progress)}<strong>${esc(t[1])}</strong> <small><span class="media-meta">${t[2]}</span>${part ? ` · <span class="credit-part">${esc(part)}</span>` : drawn && state ? ` · ${state}` : ""}</small>${unseen(!drawn && state)}</a>${cardControl(ref)}</div>`;
  }

  /* ---------- The page of a title that isn't here ---------- */

  // Not offered for want of Radarr or Sonarr: an administrator is shown where to add it.
  const setUp = (kind) => {
    const want = kind === "show" ? "sonarr" : "radarr";
    if (!mock.admin || RQ.connections.some((c) => c.kind === want)) return "";
    return `<a class="sheet-secondary" href="#settings/automation/new/${want}">${ic("ask", "icon")}Add ${kindName(want)}</a>`;
  };
  function tmdbPage([, ref]) {
    const t = T[ref];
    if (!t || !mayBeyond() || (!beyond() && !wantOf(ref))) {
      view.className = "library";
      view.innerHTML = emptyState(
        "search",
        "Nothing here",
        "This title isn’t on this server.",
        '<a class="empty-link" href="#search">Search</a>',
        "h1",
      );
      return;
    }
    const [kind, title, year, art, overview, comes] = t;
    const r = wantOf(ref);
    // Once it's requested the work is placed in its library, so the page goes back there.
    const back = r
      ? [`#${r.library}`, libName(r.library)]
      : [history.length > 1 ? "javascript:history.back()" : "#requests", "Back"];
    const facts = [
      `<span class="media-meta">${year}</span>`,
      `<span>${kind === "show" ? `${plural(seasonsOf[ref]?.length || 1, "season")}` : "Film"}</span>`,
      comes && comes > today ? `<span>Out ${dateLabel(comes)}</span>` : "",
      r ? "" : `<span class="rq-not-here">Not here</span>`,
    ]
      .filter(Boolean)
      .join('<span aria-hidden="true">·</span>');
    const onList = myListRefs.has(ref);
    const actions = `<div class="sheet-actions rq-actions">${heroControl(ref, { seasons: seasonsOf[ref] })}<button class="sheet-secondary" data-rq-list="${ref}" aria-pressed="${onList}">${onList ? ic("check", "icon") + "In My List" : ic("ask", "icon") + "My List"}</button>${removeControl(ref)}${setUp(kind)}</div>`;
    const story = `<p id="rq-synopsis">${esc(overview)}</p>`;
    view.className = "title rq-page";
    const phone = isPhone();
    view.innerHTML = `<div class="film-banner b-lead b-hero b-fallback rq-banner" data-fallback="blur">
      <img class="b-blur" src="${art}" alt="">
      <a href="${back[0]}" class="back">← ${esc(back[1])}</a>
      <div class="b-copy">
        <div class="sheet-info"><h1>${esc(title)}</h1><div class="sheet-facts">${facts}</div></div>
        ${phone ? "" : `<div class="b-blurb rq-blurb">${story}</div>${actions}`}
      </div>
      <div class="rq-poster">${standIn(ref, "rq-poster-art")}</div>
    </div>
    ${phone ? `<section class="film-sheet rq-sheet">${actions}<section class="sheet-story">${story}</section></section>` : ""}`;
  }

  /* ---------- The places a title that isn't here is met ---------- */

  // More like this: TMDB's recommendations, here or not, best first.
  const LIKE = {
    "film-521035514": ["tm-catching-fire", "tm-dune-2", "tm-arrival"],
    "film-6821732138": ["tm-oppenheimer", "tm-interstellar", "tm-dune-2"],
    "film-1880810604": ["tm-martian", "tm-arrival", "tm-interstellar"],
    "film-1538251548": ["tm-inception", "tm-interstellar", "tm-oppenheimer"],
    "show-slow-horses": ["tm-bad-sisters", "tm-andor", "tm-mr-robot"],
    "show-silo": ["tm-andor", "tm-shogun"],
  };
  // A person's other work, fetched with their details when the page is first opened.
  const OTHER = {
    "jennifer-lawrence": [
      ["tm-catching-fire", "Katniss Everdeen"],
      ["tm-mockingjay-1", "Katniss Everdeen"],
      ["tm-mockingjay-2", "Katniss Everdeen"],
      ["tm-silver-linings", "Tiffany Maxwell"],
    ],
    "christopher-nolan": [
      ["tm-oppenheimer", "Director, Writer"],
      ["tm-interstellar", "Director, Writer"],
      ["tm-inception", "Director, Writer"],
    ],
    "matt-damon": [
      ["tm-martian", "Mark Watney"],
      ["tm-oppenheimer", "Leslie Groves"],
      ["tm-interstellar", "Dr. Mann"],
    ],
  };
  // My List can keep a title that isn't here.
  const myListRefs = new Set(rqMode === "off" ? [] : ["tm-interstellar", "tm-shogun"]);
  // Search everywhere: TMDB's results for a query, the libraries' own left out.
  function tmdbSearch(q) {
    q = q.toLowerCase();
    return Object.keys(T).filter((ref) => T[ref][1].toLowerCase().includes(q));
  }

  function moreLikeThis(id) {
    const row = view.querySelector(".lo-like .poster-row");
    const refs = LIKE[id];
    if (!beyond() || !refs) return;
    if (!row || row.querySelector(".rq-card")) return;
    // Mixed in by their place in TMDB's order: here, the second, fourth and sixth.
    const cards = [...row.children];
    refs.forEach((ref, i) => {
      const at = cards[i * 2 + 1];
      const html = notHereCard(ref);
      if (at) at.insertAdjacentHTML("afterend", html);
      else row.insertAdjacentHTML("beforeend", html);
    });
  }
  function personOther(id) {
    const list = OTHER[id];
    if (!beyond() || !list || view.querySelector(".rq-other")) return;
    view
      .querySelector(".person-works")
      ?.insertAdjacentHTML(
        "afterend",
        `<section class="person-works rq-other" aria-labelledby="rq-other-h"><div class="person-works-head"><h2 id="rq-other-h">Not here <span class="credit-count">${plural(list.length, "title")}</span></h2></div><div class="grid">${list.map(([ref, part]) => notHereCard(ref, part)).join("")}</div></section>`,
      );
  }
  function boxSetMissing() {
    if (!beyond()) return;
    view.querySelectorAll(".bs-missing").forEach((li) => {
      if (li.querySelector(".rq-small, .rq-line")) return;
      const title = li.querySelector("strong")?.textContent || "";
      const ref = byTitle[title.toLowerCase()];
      if (!ref) return;
      const r = wantOf(ref);
      if (r) {
        li.querySelector("small").innerHTML = `<span class="media-meta">${T[ref][2]}</span>`;
        li.setAttribute("aria-label", `${title}, ${T[ref][2]}, ${stateText(r).head}`);
      }
      li.insertAdjacentHTML("beforeend", cardControl(ref));
    });
  }
  function myListExtra() {
    if (!beyond() || !myListRefs.size) return;
    const cards = [...myListRefs].map((ref) => notHereCard(ref)).join("");
    const grid = view.querySelector(".grid");
    if (grid) grid.insertAdjacentHTML("beforeend", cards);
    else
      view
        .querySelector(".empty-state")
        ?.replaceWith(Object.assign(document.createElement("div"), { className: "grid", innerHTML: cards }));
  }
  // Below the results, or in place of "No matches": look beyond the libraries.
  function searchEverywhere(parts) {
    if (!beyond() || view.querySelector(".rq-everywhere")) return;
    let q = "";
    try {
      q = decodeURIComponent(parts[1] || "");
    } catch {}
    if (!q) return;
    const base = "#search/" + encodeURIComponent(q);
    const on = parts[2] === "everywhere";
    if (!on) {
      const empty = view.querySelector(".empty-state");
      const action = `<div class="rq-everywhere btn-set"><a class="btn secondary" href="${base}/everywhere">${ic("search")}Search everywhere</a><p>Films and shows that aren’t here, to request</p></div>`;
      // With nothing here, looking beyond is the way on: it leads, and Edit search follows.
      if (empty) {
        empty.querySelector("a.empty-link")?.remove();
        empty.querySelector("[data-edit-search]")?.classList.add("empty-link");
        empty
          .querySelector("[data-edit-search]")
          ?.insertAdjacentHTML(
            "beforebegin",
            `<a class="rq-go-everywhere" href="${base}/everywhere">Search everywhere</a>`,
          );
      } else view.insertAdjacentHTML("beforeend", action);
      return;
    }
    const found = tmdbSearch(q);
    const empty = view.querySelector(".empty-state");
    if (empty) {
      // Nothing in the libraries: what's elsewhere is the page.
      view.innerHTML = `<div class="library-head search-head"><div class="search-line"><h1>Results for “${esc(q)}”</h1><p class="result-count" role="status">None here · ${plural(found.length, "elsewhere", "elsewhere")}</p></div></div>`;
    }
    view.insertAdjacentHTML(
      "beforeend",
      found.length
        ? `<section class="movie-shelf rq-everywhere rq-elsewhere" aria-labelledby="rq-else-h"><div class="heading"><h2 id="rq-else-h">Not here</h2><span class="rq-count">${plural(found.length, "title")}</span></div><div class="grid">${found.map((ref) => notHereCard(ref)).join("")}</div></section>`
        : `<section class="rq-everywhere rq-none"><p>Nothing called “${esc(q)}” elsewhere either.</p></section>`,
    );
  }

  /* ---------- A show here, with seasons that aren't ---------- */

  // Silo: season 2 is partly here (episodes 7 and 8, shows.js); the mockup
  // takes season 3's files away, so it's a whole season that isn't here.
  const silo = shows.find((s) => s.id === "show-silo");
  silo?.seasons.find((s) => s.number === 3)?.episodes.forEach((e) => (e[6] = { ...e[6], missing: true }));
  const missingSeasons = (show, specials = false) =>
    show.seasons
      .filter((s) => (s.number > 0 || specials) && s.episodes.some((e) => e[6]?.missing && e[3] <= today))
      .map((s) => s.number);
  const episodesOf = (show, n) => show.seasons.find((s) => s.number === n)?.episodes || [];
  const allMissing = (show, n) => episodesOf(show, n).every((e) => e[6]?.missing);
  const missingCount = (show, n) => episodesOf(show, n).filter((e) => e[6]?.missing).length;
  function showPage(id, season) {
    const show = shows.find((s) => s.id === id);
    if (!show || !mayRequest() || !targetsFor("show").length) return;
    // The hero's Request leaves specials out; their own panel asks for them.
    const missing = missingSeasons(show);
    const withSpecials = missingSeasons(show, true);
    if (!withSpecials.length) return;
    // Choosing another season, or opening an episode, redraws the season's panel
    // without a route: draw its box again for the season now chosen.
    const panel = view.querySelector("#season-panel");
    if (panel && !panel.rqWatched) {
      panel.rqWatched = true;
      new MutationObserver(() => {
        if (panel.isConnected && !panel.querySelector(".rq-season")) showPage(id);
      }).observe(panel, { childList: true });
    }
    // The hero: Request beside My List, until every missing season is asked for, and none has gone since.
    const open = missing.filter((n) => !seasonRequest(id, n) || seasonRequest(id, n).gone);
    const actions = view.querySelector(".sheet-actions");
    if (open.length && actions && !actions.querySelector(".rq-ask-quiet")) {
      const list = actions.querySelector("[data-save-film], .sheet-secondary:not(.tv-start)");
      list?.insertAdjacentHTML(
        "beforebegin",
        withMenu(
          id,
          { missing: open },
          (m) =>
            `<button class="sheet-secondary rq-ask-quiet" popovertarget="${m}" aria-haspopup="true">${ic("request", "icon")}Request</button>`,
        ),
      );
    }
    // The season in view: its state, or Request for its missing episodes.
    const n =
      Number(season?.replace("season-", "")) ||
      Number(view.querySelector(".season-tabs [aria-selected=true]")?.dataset.season);
    const r = seasonRequest(id, n);
    // Each tile of a season that isn't all here carries a mark.
    let marked = false;
    view.querySelectorAll(".season-tabs [data-season]").forEach((tab) => {
      const k = Number(tab.dataset.season);
      if (!withSpecials.includes(k) || tab.querySelector(".rq-tab-mark")) return;
      const got = seasonRequest(id, k);
      if (k === 0 && !got) return;
      const all = allMissing(show, k);
      tab.insertAdjacentHTML(
        "beforeend",
        `<small class="rq-tab-mark${got ? " is-asked" : ""}">${got ? stateText(got).short : all ? "Not here" : "Partly here"}</small>`,
      );
      if (all && !got) tab.classList.add("rq-tab-absent");
      marked = true;
    });
    // The marks widen the tabs: the chosen one goes back in view.
    if (marked) revealTab(view.querySelector(".season-tabs [aria-selected=true]"));
    if (!withSpecials.includes(n)) return;
    const st = r && stateText(r);
    // As on a page: its state, its bar, the sub-line, what was asked and who made it; Request again once it failed,
    // or Request season 2 where some of it came and has gone.
    const request = `<button type="button" class="btn primary" data-rq-season="${id}/${n}">${ic("request")}${n === 0 ? "Request specials" : `Request season ${n}`}</button>`;
    const bar =
      r?.state === "downloading"
        ? `<progress max="100" value="${r.pct}" aria-label="${esc(st.head)}"></progress>`
        : r?.state === "importing" || r?.state === "searching"
          ? `<span class="rq-busy" aria-hidden="true"></span>`
          : "";
    // The state and Remove are the whole request's: say what it covers, unless that's this season alone.
    const covers = r && r.what !== seasonWhat(n) && r.what;
    const who = r && whoMade(r);
    const count = missingCount(show, n);
    const html = r
      ? `<div class="rq-season btn-set is-${st.tone}">${ic(st.icon)}<p><strong>${esc(st.head)}</strong>${bar}<span>${[st.sub, covers, who].filter(Boolean).map(esc).join(" · ")}</span></p>${r.state === "failed" && canAgain(r) ? `<button type="button" class="btn primary" data-rq-again="${r.id}">${ic("again")}Request again</button>` : ""}${r.gone ? request : ""}${canRemove(r) ? `<button type="button" class="btn quiet small" data-rq-remove="${r.id}">${ic("remove")}Remove request</button>` : ""}</div>`
      : `<div class="rq-season btn-set">${ic("request")}<p><strong>${count === 1 ? "1 episode isn’t here" : `${count} episodes aren’t here`}</strong></p>${request}</div>`;
    if (!view.querySelector(".rq-season")) view.querySelector(".season-bar")?.insertAdjacentHTML("afterend", html);
    // The box says how many aren't here, so the season's line doesn't say it again.
    const summary = !r && view.querySelector(".season-summary");
    if (summary) summary.textContent = summary.textContent.replace(/ · \d+ not in the library$/, "");
  }

  /* ---------- Requests ---------- */

  let reqView = "mine";
  // The Requests page and its entry: while the profile may request, or has
  // requests it made while it could.
  // An administrator's page stays while anyone's request does, for Everyone's.
  const requestsShown = () => mayRequest() || R.list.some(onYours) || (mock.admin && R.list.length > 0);
  // Any requests for All requests to list: Yours, or for an administrator anyone's.
  const anyToList = () => R.list.some(onYours) || (mock.admin && R.list.length > 0);
  const notShown = () => {
    view.className = "library";
    view.innerHTML = emptyState(
      "search",
      "Nothing here",
      "This page isn’t open to this profile.",
      '<a class="empty-link" href="#home">Go to Home</a>',
      "h1",
    );
  };
  // A failed card, and Needs attention, open All requests at the request's line
  // (#requests/all/<id>, #requests/all/everyone/<id>): why, Request again and Remove are there.
  function requestsPage([, sub, whose, id]) {
    if (!requestsShown()) return notShown();
    if (sub === "everyone") return location.replace("#requests/all/everyone");
    if (sub === "all") return whose === "everyone" ? allRequestsPage("everyone", id) : allRequestsPage("mine", whose);
    if (sub === "list") return listPage(whose);
    reqView = "mine";
    // Your requests, as cards: what needs a decision, what's coming, what's
    // ready and not yet watched. Following and watched ones stay on All requests.
    const own = R.list.filter((r) => onYours(r) && (r.state === "failed" || !follows(r)));
    const yours = [
      ...own.filter((r) => r.state === "failed"),
      ...own.filter((r) => r.state !== "failed" && !hasCome(r)),
      ...own.filter((r) => r.state === "available"),
      ...own.filter((r) => r.state === "gone"),
    ];
    const allLink = `<a class="btn secondary small rq-all-link" href="#requests/all">${ic("requests")}All requests</a>`;
    // With no card to head, the link to All requests sits at the top while there are any.
    const head = `<div class="library-head"><div class="library-name">${ic("requests", "")}<h1>Requests</h1></div>${!yours.length && anyToList() ? allLink : ""}</div>`;
    view.className = "library rq-requests btn-set";
    const mineRow = yours.length
      ? `<section class="movie-shelf rq-shelf rq-yours"><div class="heading"><h2>Your requests</h2><a href="#requests/all">All requests</a>${shelfControls("Your requests")}</div><div class="poster-row">${yours.map(requestCard).join("")}</div></section>`
      : "";
    // Below, for a profile that may request titles that aren't here: rows of them to request.
    const rows = beyond() ? findRows() : [];
    const shelves = rows
      .map(
        ([kind, name, cards, more]) =>
          `<section class="movie-shelf rq-shelf"><div class="heading"><h2>${esc(name)}</h2>${more ? `<a href="#requests/list/${kind}">See all${unseen(esc(name))}</a>` : ""}${shelfControls(name)}</div><div class="poster-row">${cards.join("")}</div></section>`,
      )
      .join("");
    if (!mineRow && !shelves) {
      view.innerHTML = anyToList()
        ? // Requests, all followed, watched or another's, and nothing to request: only the way to them.
          `<div class="library-head"><div class="library-name">${ic("requests", "")}<h1>Requests</h1></div></div>` +
          emptyState(
            P.requests,
            "Nothing on its way",
            "",
            '<a class="empty-link" href="#requests/all">All requests</a>',
          )
        : head +
          emptyState(
            P.requests,
            "Nothing requested yet",
            // With no TMDB there's nothing beyond the libraries to search; an administrator is shown where to look.
            beyond()
              ? "Search for a film or show to request it."
              : mayBeyond() && mock.admin
                ? "Films and shows to request come from TMDB, which needs a key."
                : targetsFor("show").length
                  ? "Request a missing season from its show’s page."
                  : "",
            beyond()
              ? `<a class="empty-link" href="#search">Search</a>`
              : mayBeyond() && mock.admin
                ? `<a class="empty-link" href="#settings/connections">Go to Connections</a>`
                : "",
          );
      return;
    }
    view.innerHTML =
      head + mineRow + (shelves ? `<div class="rq-find" role="region" aria-label="To request">${shelves}</div>` : "");
    view.querySelectorAll(".poster-row").forEach((row) => shelfObserver.observe(row));
  }
  // A request as a card on Your requests: its state on the card, a bar while
  // it's on its way, Play once ready, Request once it's gone, and a warning
  // that leads to its line.
  function requestCard(r) {
    const t = titleOf(r.ref);
    const s = stateText(r);
    const href = t.here || `#tmdb/${r.ref}`;
    const bar =
      r.state === "downloading"
        ? `<progress class="rq-card-bar" max="100" value="${r.pct}" aria-hidden="true"></progress>`
        : "";
    const pic = t.poster
      ? `<span class="cover"><img src="${t.poster}" alt="" loading="lazy">${bar}</span>`
      : standIn(r.ref, "", bar);
    const what = t.kind === "show" && r.what ? r.what : "";
    const head = r.state === "importing" ? s.short : s.head;
    const plays = r.state === "available" && !r.away;
    const request = r.state === "gone" ? cardControl(r.ref) : "";
    // Play or Request at its foot: its caption says that some or all of it isn't here.
    const said = request || (plays && r.gone) ? s.head : "";
    const control =
      request ||
      (plays
        ? `<a class="rq-small" href="${href}" aria-label="Play ${esc(t.title)}">${ic("play")}Play</a>`
        : r.state === "failed"
          ? `<a class="rq-line is-bad rq-why" href="#requests/all/${r.id}" aria-label="${esc(t.title)}: couldn’t get it. See why">${ic(s.icon)}<span>${esc(head)}</span></a>`
          : `<p class="rq-line is-${s.tone}">${ic(s.icon)}<span>${esc(head)}</span></p>`);
    return `<div class="card rq-card" data-rq-id="${r.id}"><a class="entry" href="${href}">${pic}<strong>${esc(t.title)}</strong> <small><span class="media-meta">${t.year}</span>${what ? ` · ${esc(what)}` : ""}${said ? ` · ${said}` : ""}</small>${said ? "" : unseen(esc(s.head))}</a>${control}</div>`;
  }
  // All requests: every one, grouped, Yours and, for administrators, Everyone's.
  function allRequestsPage(whose, openRow) {
    reqView = mock.admin && whose === "everyone" ? "everyone" : "mine";
    // Newest first in every group: Ready to watch by when each arrived (the
    // sample's order), the rest by when asked.
    const shown = R.list.filter((r) => reqView === "everyone" || onYours(r));
    const groups = [
      ["failed", "Couldn’t get", shown.filter((r) => r.state === "failed")],
      ["way", "On the way", shown.filter((r) => r.state !== "failed" && !hasCome(r) && !follows(r))],
      ["ready", "Ready to watch", shown.filter((r) => r.state === "available" && !follows(r))],
      ["gone", "Not here", shown.filter((r) => r.state === "gone" && !follows(r))],
      ["following", "Following", shown.filter((r) => r.state !== "failed" && follows(r))],
    ].filter(([, , rows]) => rows.length);
    const seg = mock.admin
      ? `<nav class="section-links search-kinds rq-whose" aria-label="Whose requests"><a href="#requests/all"${reqView === "mine" ? ' aria-current="page"' : ""}>Yours<small>${R.list.filter(onYours).length}</small></a><a href="#requests/all/everyone"${reqView === "everyone" ? ' aria-current="page"' : ""}>Everyone’s<small>${R.list.length}</small></a></nav>`
      : "";
    view.className = "library rq-requests rq-all-page btn-set";
    const head = `<a class="back" href="#requests">← Requests</a><div class="library-head"><div class="library-name"><h1>All requests</h1></div>${seg}</div>`;
    view.innerHTML = groups.length
      ? head +
        groups
          .map(
            ([key, label, rows]) =>
              `<section class="rq-group" aria-labelledby="rq-g-${key}"><h2 id="rq-g-${key}">${label} <span class="rq-count">${rows.length}</span></h2><ul class="rq-rows">${rows.map(requestRow).join("")}</ul></section>`,
          )
          .join("")
      : head +
        emptyState(
          P.requests,
          reqView === "everyone" ? "Nobody has requested anything" : "Nothing requested yet",
          "",
          '<a class="empty-link" href="#requests">Go to Requests</a>',
        );
    // Opened from a card that couldn't be got: its line, in view and focused.
    // After the page is drawn, as the page's own focus comes first; the
    // address then drops the request, so going back or redrawing doesn't jump.
    if (openRow) {
      const row = view.querySelector(`.rq-row[data-rq-id="${openRow}"]`);
      history.replaceState(null, "", reqView === "everyone" ? "#requests/all/everyone" : "#requests/all");
      if (row)
        setTimeout(() => {
          row.classList.add("rq-arrived");
          setTimeout(() => row.classList.remove("rq-arrived"), 1600);
          row.scrollIntoView({ block: "center" });
          row.querySelector(".rq-row-title").focus({ preventScroll: true });
        });
    }
  }
  function requestRow(r) {
    const t = titleOf(r.ref);
    const s = stateText(r);
    // On Everyone's, who has watched it: it stays there until it goes, as the household's ledger.
    const saw = reqView === "everyone" ? r.by.filter((p) => watchedBy(r, p)) : [];
    if (saw.length)
      s.sub = [s.sub, r.by.length === 1 ? "Watched" : `Watched by ${saw.map(nameOf).join(" and ")}`]
        .filter(Boolean)
        .join(" · ");
    // Under Ready to watch, "Ready to watch" on every row would repeat the heading: its line says since when.
    // After any of it that isn't here.
    const line =
      r.state === "available" && !follows(r) && s.sub ? [r.gone && s.head, s.sub].filter(Boolean).join(" · ") : s.head;
    const sub = line.endsWith(s.sub) ? "" : s.sub;
    const href = t.here || `#tmdb/${r.ref}`;
    const pic = t.poster
      ? `<span class="cover rq-thumb"><img src="${t.poster}" alt="" loading="lazy"></span>`
      : standIn(r.ref, "rq-thumb");
    const what = [t.kind === "show" ? r.what || "Whole show" : "", `For ${libName(r.library)}`]
      .filter(Boolean)
      .join(" · ");
    const others =
      reqView === "everyone" || r.by.length > 1
        ? `<span class="rq-by">${esc(whoAsked(r))}, ${esc(r.when)}</span>`
        : `<span class="rq-by">Requested ${esc(r.when)}</span>`;
    const bar =
      r.state === "downloading"
        ? `<progress max="100" value="${r.pct}" aria-label="${esc(t.title)}: on its way"></progress>`
        : "";
    const actions = [
      r.state === "available" && !r.away ? `<a class="btn secondary small" href="${href}">${ic("play")}Play</a>` : "",
      hasCome(r) && (r.gone || r.state === "gone") && mayRequest()
        ? `<button type="button" class="btn secondary small" data-rq-ask="${r.ref}" aria-label="Request ${esc(t.title)}">${ic("request")}Request</button>`
        : "",
      r.state === "failed" && canAgain(r)
        ? `<button type="button" class="btn secondary small" data-rq-again="${r.id}">${ic("again")}Request again</button>`
        : "",
      // A ready one too where the profile may not request, or its limits keep some titles from it, and one followed.
      canRemove(r) && (r.state !== "available" || follows(r) || !mayBeyond())
        ? `<button type="button" class="btn quiet small rq-row-remove" data-rq-remove="${r.id}" aria-label="Remove the request for ${esc(t.title)}">${ic("remove")}Remove</button>`
        : "",
    ].join("");
    return `<li class="rq-row is-${s.tone}" data-rq-id="${r.id}">
      <a class="rq-row-art" href="${href}" tabindex="-1" aria-hidden="true">${pic}</a>
      <div class="rq-row-main"><a class="rq-row-title" href="${href}">${esc(t.title)} <span class="media-meta">${t.year}</span></a><span class="rq-row-what">${esc(what)}</span>${others}</div>
      <div class="rq-row-state"><p class="rq-line is-${s.tone}">${ic(s.icon)}<span>${esc(line)}</span></p>${bar}${sub ? `<p class="rq-row-sub">${esc(sub)}</p>` : ""}</div>
      <div class="rq-row-actions">${actions}</div>
    </li>`;
  }

  /* ---------- Requests' rows: titles that aren't here ---------- */

  // TMDB's lists, fetched once a day for the server (specs/catalog.md#requests-rows),
  // and TMDB's recommendations for what the profile requested lately.
  const LISTS = {
    trending: [
      "tm-dune-2",
      "tm-oppenheimer",
      "tm-shogun",
      "tm-knives-out",
      "tm-bad-sisters",
      "tm-interstellar",
      "tm-mr-robot",
      "tm-inception",
      "tm-silver-linings",
    ],
    popular: [
      "tm-oppenheimer",
      "tm-shogun",
      "tm-paddington-2",
      "tm-martian",
      "tm-knives-out",
      "tm-the-bear",
      "tm-home-alone-3",
      "tm-silver-linings",
      "tm-bad-sisters",
      "tm-sicario",
    ],
    cinemas: [
      "tm-paper-moons",
      "tm-glass-harbour",
      "tm-dune-3",
      "tm-northbound",
      "tm-low-tide",
      "tm-quiet-hour",
      "tm-city-of-kites",
    ],
    // From Dune: Part Two and Dune: Part Three, Simon's latest.
    like: [
      "tm-arrival",
      "tm-blade-runner",
      "tm-annihilation",
      "tm-sicario",
      "tm-contact",
      "tm-catching-fire",
      "tm-interstellar",
      "tm-martian",
    ],
  };
  // A row needs this many cards (one line) to show.
  const LINE = 6;
  // A row holds at most this many (the server's 20, fewer for the mock's
  // stock titles); See all shows only when its list holds more.
  const ROW = 7;
  // Titles requested from the rows, or a row's See all, on this visit keep
  // their card, with its state, until a page is opened again; then they're
  // only in the list above.
  const keptOnRows = new Set();
  let keptAt = "";
  addEventListener("hashchange", () => {
    if (location.hash !== keptAt) keptOnRows.clear();
  });
  const outDate = (ref) => (T[ref]?.[5] > today ? `Out ${dateLabel(T[ref][5])}` : "");
  // Each row's kind, its name, and its titles to request: only titles of a kind
  // some library takes requests for (with only Radarr, no shows), none here or
  // requested (bar those kept on this visit).
  const LIST_NAMES = {
    trending: "Trending this week",
    popular: "Popular",
    cinemas: "Coming to cinemas",
    like_requested: "More like what you requested",
  };
  function listed() {
    if (tmdbOff() || lists === "none" || lists === "done") return [];
    const requested = (ref) => R.list.some((r) => r.ref === ref) && !keptOnRows.has(ref);
    const requestable = (ref) => T[ref] && targetsFor(T[ref][0]).length && !requested(ref);
    return [
      ["trending", LISTS.trending],
      ["popular", LISTS.popular],
      ["cinemas", LISTS.cinemas, outDate],
      ["like_requested", R.list.some(mine) ? LISTS.like : []],
    ].map(([kind, refs, part]) => [kind, LIST_NAMES[kind], refs.filter(requestable), part]);
  }
  // A row's See all (RQ12): its whole list as a grid, in the list's own order
  // (nothing moved back for leading a row above), however few. The server keeps
  // 100 of each of TMDB's lists and 60 of More like what you requested; the mock's
  // are its stock titles.
  function listPage(kind) {
    const name = LIST_NAMES[kind];
    if (!name) return location.replace("#requests");
    if (!mayBeyond()) return notShown();
    document.title = `Bosh · ${name}`;
    view.className = "library rq-requests btn-set";
    const head = `<a class="back" href="#requests">← Requests</a><div class="library-head"><div class="library-name"><h1>${esc(name)}</h1></div></div>`;
    if (lists === "slow") {
      view.innerHTML = `<a class="back" href="#requests">← Requests</a><div class="library-head" aria-hidden="true"><span class="cl-skel line w30 tall"></span></div><div class="cl-skel-grid" aria-hidden="true">${'<span class="rq-bone-card"><span class="cl-skel poster"></span><span class="cl-skel line w80"></span><span class="cl-skel line rq-year-bone"></span><span class="cl-skel rq-pill-bone"></span></span>'.repeat(12)}</div><p class="sr-only" role="status">Loading…</p>`;
      return;
    }
    const [, , refs, part] = listed().find(([k]) => k === kind) || [];
    if (tmdbOff()) {
      view.innerHTML =
        head +
        emptyState(
          P.requests,
          "Nothing to list",
          mock.admin
            ? "Films and shows to request come from TMDB, which needs a key."
            : "Titles to request need TMDB. Ask whoever runs this server to connect it.",
          mock.admin ? '<a class="empty-link" href="#settings/connections">Go to Connections</a>' : "",
        );
      return;
    }
    if (!refs?.length) {
      view.innerHTML =
        head +
        emptyState(
          P.requests,
          "Nothing to request",
          "Nothing on this list can be requested now.",
          '<a class="empty-link" href="#search">Search</a>',
        );
      return;
    }
    view.innerHTML =
      head +
      `<ul class="grid rq-list" role="list">${refs.map((ref) => `<li>${notHereCard(ref, part?.(ref) || "", true)}</li>`).join("")}</ul>`;
  }
  function findRows() {
    const named = listed();
    // A row with fewer than a line is left out (the mock's ?lists=thin keeps only the first),
    // before working out what leads: a row not shown pushes nothing down.
    const kept = named.filter(([, , refs]) => refs.length >= LINE);
    const shown = lists === "thin" ? kept.slice(0, 1) : kept;
    // Each row leads with its own: a title in the first line of a row above goes to the end.
    // Coming to cinemas keeps its order, soonest first, though its first line counts below.
    const led = new Set();
    return shown.map(([kind, name, refs, part]) => {
      // The row's own first, then reordered: a row keeps its titles.
      const row = refs.slice(0, ROW);
      const order = part ? row : [...row.filter((ref) => !led.has(ref)), ...row.filter((ref) => led.has(ref))];
      order.slice(0, LINE).forEach((ref) => led.add(ref));
      const cards = order.map((ref) => notHereCard(ref, part?.(ref) || "", true));
      return [kind, name, cards, refs.length > ROW];
    });
  }

  /* ---------- The navigation ---------- */

  window.boshRequestsNav = () =>
    mock.state === "empty" || !requestsShown()
      ? ""
      : `<a href="#requests" data-destination="requests"><svg aria-hidden="true" viewBox="0 0 24 24"><path d="${P.requests}"/></svg><span class="rail-name">Requests</span></a>`;
  paintDestinations();

  // Discover went in RQ9: its old address opens Requests, where its titles to
  // request went, for a profile with rows to request; Home for everyone else.
  extraPages.discover = {
    title: () => "Home",
    active: "home",
    render: () => location.replace(beyond() && findRows().length ? "#requests" : "#home"),
  };
  extraPages.requests = {
    title: (parts) =>
      parts[1] === "all" ? "All requests" : parts[1] === "list" ? LIST_NAMES[parts[2]] || "Requests" : "Requests",
    active: "requests",
    render: requestsPage,
  };
  extraPages.tmdb = {
    title: (parts) => ((beyond() || (mayBeyond() && wantOf(parts[1]))) && T[parts[1]]?.[1]) || "Nothing here",
    active: "",
    render: tmdbPage,
  };

  /* ---------- Settings → Automation ---------- */

  const A = () => window.boshAdmin;
  /** Requests wait for it. */
  const isDown = (c) => ["unreachable", "refused", "failing"].includes(c.health);
  const healthPill = (c) =>
    c.health === "ok"
      ? '<span class="pill ok">Connected</span>'
      : c.health === "warning" || c.health === "failing"
        ? `<span class="pill caution-pill">Needs a look</span>`
        : c.health === "refused"
          ? '<span class="pill bad">Key refused</span>'
          : '<span class="pill bad">Can’t reach it</span>';
  const kindName = (k) => (k === "radarr" ? "Radarr" : "Sonarr");
  const forWhat = (k) => (k === "radarr" ? "films" : "shows");
  function automationPage(parts) {
    const [, , sub, kind] = parts;
    if (sub === "new" || (sub && conn(sub))) return connectionForm(sub === "new" ? null : conn(sub), kind);
    const libs = serverSample.libraries.filter((l) => l.kind === "movies" || l.kind === "shows");
    const kinds = new Set(RQ.connections.map((c) => c.kind));
    return `${A().areaHead("automation")}
      ${RQ.saved ? `<p class="notice done flash" role="status">${A().svg("check")}<span>${esc(RQ.saved)}</span></p>` : ""}
      <section class="pb-section" aria-labelledby="rq-conn-h">
        <div class="pb-head"><h2 id="rq-conn-h">Radarr and Sonarr</h2></div>
        <ul class="rq-conns">${RQ.connections
          .map(
            (c) => `<li class="rq-conn">
            <span class="rq-conn-mark">${ic(c.kind === "radarr" ? "film" : "tv")}</span>
            <div class="rq-conn-main"><p class="rq-conn-name"><strong>${esc(c.name)}</strong>${healthPill(c)}</p>
            <p class="rq-conn-line"><span class="mono">${esc(c.address)}</span> · <span class="mono">${esc(c.root)}</span></p>
            ${c.health === "unreachable" ? `<p class="rq-conn-why bad">Nothing answered at that address. Check the address and port, and that ${esc(kindName(c.kind))} is running. Requests for ${forWhat(c.kind)} wait until it answers.</p>` : ""}
            ${c.health === "refused" ? `<p class="rq-conn-why bad">${esc(kindName(c.kind))} answered, but refused the key. Copy it again from ${esc(possessive(kindName(c.kind), "’"))} Settings → General. Requests for ${forWhat(c.kind)} wait until it answers.</p>` : ""}
            ${c.health === "failing" ? `<p class="rq-conn-why warn">${esc(kindName(c.kind))} answered, but it’s having trouble. Requests for ${forWhat(c.kind)} wait until it’s working.</p>` : ""}
            ${c.health === "warning" ? `<p class="rq-conn-why warn">${esc(kindName(c.kind))} reports a problem. Its System → Status says what.</p>` : ""}</div>
            <a class="btn secondary small" href="#settings/automation/${c.id}" aria-label="Edit ${esc(c.name)}">Edit</a>
          </li>`,
          )
          .join("")}</ul>
        <div class="row-actions">${["radarr", "sonarr"]
          .map(
            (k) =>
              `<a class="btn ${kinds.has(k) ? "quiet" : "secondary"}" href="#settings/automation/new/${k}">${A().svg("plus")}Add ${kindName(k)}</a>`,
          )
          .join("")}</div>
      </section>
      <section class="pb-section" aria-labelledby="rq-lib-h">
        <div class="pb-head"><h2 id="rq-lib-h">Where requests go</h2></div>
        <ul class="rq-targets">${libs
          .map((l) => {
            const t = RQ.targets[l.id];
            const c = t && conn(t.connection);
            const choices = RQ.connections.filter((x) => x.kind === (l.kind === "shows" ? "sonarr" : "radarr"));
            const down = c && isDown(c);
            return `<li class="rq-target"><div><strong>${esc(l.name)}</strong><span>${c ? `${esc(c.name)} · <span class="mono">${esc(t.root)}</span>` : choices.length ? "Takes no requests" : `Needs ${l.kind === "shows" ? "Sonarr" : "Radarr"}`}</span>${down ? `<span class="rq-target-wait${c.health === "failing" ? " warn" : ""}">Requests wait for ${esc(c.name)}</span>` : ""}</div>${choices.length ? `<button type="button" class="btn quiet small" data-rq-target="${l.id}" aria-label="Change where requests for ${esc(l.name)} go">Change</button>` : ""}</li>`;
          })
          .join("")}</ul>
      </section>`;
  }
  // What a new connection's test finds: its root folders and quality profiles.
  const rootsOf = (kind) =>
    kind === "radarr"
      ? [
          ["/movies", "4.2 TB free"],
          ["/kids", "4.2 TB free"],
        ]
      : [["/tv", "4.2 TB free"]];
  const PROFILES = ["Any", "SD", "HD-720p", "HD-1080p", "Ultra-HD"];
  // A new connection's id: its kind, or the kind and the first number not taken.
  const freeId = (kind) => {
    let id = kind;
    for (let n = 2; conn(id); n++) id = `${kind}-${n}`;
    return id;
  };
  // A webhook's key: what makes its address one only that connection knows.
  const hookKey = () => Array.from({ length: 40 }, () => "0123456789abcdef"[Math.floor(Math.random() * 16)]).join("");
  // The server gives it by its own address on Radarr's or Sonarr's network,
  // on the port it listens on: never the browser's, which may be a domain
  // or this computer that Radarr can't reach.
  const SERVER_ON_THE_NETWORK = "http://192.168.1.10:2674";
  const hookAddress = (c) => `${SERVER_ON_THE_NETWORK}/api/v1/automation/hooks/${c.id}/${(c.hook ||= hookKey())}`;
  // A new connection's name: its service's, then "Radarr 2" and on, apart from those there.
  const freeName = (kind) => {
    const names = new Set(RQ.connections.map((c) => c.name.toLowerCase()));
    let name = kindName(kind);
    for (let n = 2; names.has(name.toLowerCase()); n++) name = `${kindName(kind)} ${n}`;
    return name;
  };
  // On a connection's page, after its form: the address Radarr or Sonarr
  // calls when something is grabbed or imported, so Bosh hears at once.
  function webhookSection(c) {
    const name = kindName(c.kind);
    return `<section class="pb-section rq-hook" aria-labelledby="rq-hook-h">
      <div class="pb-head"><h2 id="rq-hook-h">Webhook</h2></div>
      <p class="area-sub">Add this address in ${possessive(name, "’")} Settings → Connect as a webhook, so Bosh hears at once when something is grabbed or imported.</p>
      <div class="rq-hook-row"><code class="rq-hook-address">${esc(hookAddress(c))}</code><button type="button" class="btn secondary small" data-rq-hook-copy="${c.id}">Copy</button><button type="button" class="btn quiet small" data-rq-hook-renew="${c.id}">Make a new address</button></div>
    </section>`;
  }
  function connectionForm(c, kind) {
    kind = c?.kind || (kind === "sonarr" ? "sonarr" : "radarr");
    const name = kindName(kind);
    const port = kind === "radarr" ? "7878" : "8989";
    // What's been typed and tested on this form, kept through Test's redraw.
    const form = c?.id || "new-" + kind;
    const draft = RQ.adding?.form === form ? RQ.adding : {};
    const test = draft.test || (c ? "ok" : "");
    const tested = test === "ok";
    // The field a failed Test is about, described by its line.
    const badAddress = test === "unreachable" ? ' aria-invalid="true" aria-describedby="rq-test-why"' : "";
    const badKey = test === "refused";
    const roots = c?.roots || rootsOf(kind);
    const profiles = c?.profiles || PROFILES;
    const testLine =
      test === "ok"
        ? `<p class="rq-test ok" role="status">${A().svg("check")}<span>${name} ${c?.version || "5.14"} answered.</span></p>`
        : test === "refused"
          ? `<p class="rq-test bad" id="rq-test-why" role="status">${A().svg("alert")}<span>${name} answered, but refused the key. Copy it again from ${possessive(name, "’")} Settings → General.</span></p>`
          : test === "unreachable"
            ? `<p class="rq-test bad" id="rq-test-why" role="status">${A().svg("alert")}<span>Nothing answered at that address. Check the address and port, and that ${name} is running.</span></p>`
            : "";
    return `${A().areaHead("automation", { title: c ? `Edit ${c.name}` : `Add ${name}`, back: ["#settings/automation", "Automation"] })}
      <form class="rq-conn-form" data-rq-conn="${form}" novalidate>
        <div class="field"><label for="rq-name">Name</label><input id="rq-name" value="${esc(draft.name ?? c?.name ?? freeName(kind))}" autocomplete="off"></div>
        <div class="field"><label for="rq-address">Address</label><input id="rq-address" value="${esc(draft.address ?? c?.address ?? "")}" placeholder="http://192.168.1.20:${port}" autocomplete="off" spellcheck="false" autocapitalize="none"${badAddress}></div>
        <div class="field"><label for="rq-key">API key</label><div class="control"><input id="rq-key" type="password" class="has-toggle" value="${esc(draft.key ?? (c ? "••••••••••••••••••••••••••••" + c.key : ""))}" autocomplete="off" spellcheck="false" autocapitalize="none"${badKey ? ' aria-invalid="true"' : ""} aria-describedby="rq-key-hint${badKey ? " rq-test-why" : ""}"><button type="button" class="reveal" aria-pressed="false" aria-controls="rq-key">Show</button></div><p class="hint" id="rq-key-hint">In ${possessive(name, "’")} Settings → General.</p></div>
        <div class="row-actions"><button type="button" class="btn secondary" data-rq-test="${kind}">Test</button></div>
        ${testLine}
        ${
          tested
            ? `<div class="field"><label for="rq-profile">Quality</label><select id="rq-profile">${profiles.map((p) => `<option${p === (draft.profile || c?.profile || "HD-1080p") ? " selected" : ""}>${esc(p)}</option>`).join("")}</select><p class="hint">${possessive(name, "’")} quality profile for what people request.</p></div>
        <div class="field"><label for="rq-root">Root folder</label><select id="rq-root">${roots.map(([p, free]) => `<option value="${esc(p)}"${p === (draft.root || c?.root || roots[0][0]) ? " selected" : ""}>${esc(p)} · ${esc(free)}</option>`).join("")}</select><p class="hint">Where ${name} puts them, unless a library names another.</p></div>`
            : ""
        }
        <div class="row-actions rq-form-end"><button class="btn primary"${tested ? "" : " disabled"}>${c ? "Save" : `Add ${name}`}</button><button type="button" class="btn quiet" data-rq-cancel="${form}">Cancel</button>${c ? `<button type="button" class="btn quiet danger" data-rq-drop="${c.id}">Remove ${esc(c.name)}…</button>` : ""}</div>
      </form>
      ${c ? webhookSection(c) : ""}`;
  }
  // Automation is listed once a connection exists, or while the first is added.
  const automationListed = () => connected() || !!RQ.adding?.form.startsWith("new-");
  A().addArea(
    ["automation", "Automation", "What fetches requested films and shows, and where they go."],
    "Media",
    automationListed,
  );
  window.boshAreas ||= {};
  window.boshAreas.automation = {
    title: (parts) =>
      parts[2] === "new"
        ? `Add ${kindName(parts[3])}`
        : parts[2] && conn(parts[2])
          ? `Edit ${conn(parts[2]).name}`
          : "Automation",
    page: (parts) => {
      // A form's draft lasts while its form is open: leaving it, or opening another, starts afresh.
      const form = parts[2] === "new" ? `new-${parts[3] === "sonarr" ? "sonarr" : "radarr"}` : parts[2];
      if (RQ.adding?.form !== form) RQ.adding = form ? { form } : null;
      if (!automationListed())
        return `${A().areaHead("automation")}<p class="area-sub">Add Radarr or Sonarr from Connections first.</p>`;
      return automationPage(parts);
    },
    mount: () => {
      RQ.saved = "";
    },
  };
  // Connections offers the first one: requests begin here.
  function connectionsExtra() {
    if (!mock.admin || view.querySelector(".rq-first")) return;
    const body = view.querySelector(".settings-body");
    if (!body) return;
    body.insertAdjacentHTML(
      "beforeend",
      connected()
        ? `<section class="pb-section rq-first" aria-labelledby="rq-first-h"><div class="pb-head"><h2 id="rq-first-h">Radarr and Sonarr</h2></div><p class="area-sub">${RQ.connections.map((c) => esc(c.name)).join(" and ")}, in <a href="#settings/automation">Automation</a>.</p></section>`
        : `<section class="pb-section rq-first" aria-labelledby="rq-first-h"><div class="pb-head"><h2 id="rq-first-h">Radarr and Sonarr</h2></div><p class="area-sub">Let people request films and shows that aren’t here. Radarr gets films and Sonarr gets shows, into your libraries.</p><div class="row-actions"><a class="btn secondary" href="#settings/automation/new/radarr">${A().svg("plus")}Add Radarr</a><a class="btn secondary" href="#settings/automation/new/sonarr">${A().svg("plus")}Add Sonarr</a></div></section>`,
    );
  }
  window.boshRequests = {
    // For Can do → Requests (household.js): shown once a library takes requests.
    takes: () => Object.values(RQ.targets).some((t) => conn(t.connection)),
    may: (id) => wantingIds.has(id),
    setMay: (id, on) => (on ? wantingIds.add(id) : wantingIds.delete(id)),
    // What needs an administrator (the bell, admin.js).
    // Other people's requests that couldn't be got, too: Everyone's is only on All requests.
    attention: () => [
      ...RQ.connections.filter(isDown).map((c) => ({
        kind: "problem",
        icon: "offline",
        text: c.health === "failing" ? `${esc(c.name)} is having trouble` : `${esc(c.name)} can’t be reached`,
        sub: `Requests for ${forWhat(c.kind)} wait until ${c.health === "failing" ? "it’s working" : "it answers"}`,
        href: `#settings/automation/${c.id}`,
      })),
      ...R.list
        .filter((r) => r.state === "failed" && !mine(r))
        .map((r) => ({
          kind: "trouble",
          icon: "alert",
          text: `Couldn’t get ${esc(titleOf(r.ref).title)}`,
          sub: `${esc(whoAsked(r))}, ${esc(r.when)}`,
          href: `#requests/all/everyone/${r.id}`,
        })),
    ],
  };

  /* ---------- Presses ---------- */

  // Where focus goes after a press redraws the page: the same place, found again.
  // A card by its title and which of that title's cards it was; a Requests row by its
  // request (or, once removed, the row now in its place); a box set's missing film by
  // its place; otherwise the page's own actions.
  const FOCUSABLE = "button:not([disabled]), a[href]";
  function spot(el) {
    const card = el.closest(".rq-card");
    if (card) {
      // Among the cards of the same part of the page: Your requests' cards share the rows' links.
      const among = card.closest(".rq-yours") ? ".rq-yours .rq-card" : ".rq-card:not(.rq-yours .rq-card)";
      const href = card.querySelector("a.entry").getAttribute("href");
      const nth = [...view.querySelectorAll(among)]
        .filter((c) => c.querySelector(`a.entry[href="${href}"]`))
        .indexOf(card);
      return () => {
        const found = [...view.querySelectorAll(among)].filter((c) => c.querySelector(`a.entry[href="${href}"]`))[nth];
        return found && [...found.querySelectorAll(FOCUSABLE)].at(-1);
      };
    }
    const row = el.closest(".rq-row");
    if (row) {
      // The row again, wherever its group put it; once removed, the one now in its place.
      const i = [...view.querySelectorAll(".rq-row")].indexOf(row);
      return () => {
        const rows = [...view.querySelectorAll(".rq-row")];
        const same = view.querySelector(`.rq-row[data-rq-id="${row.dataset.rqId}"]`);
        return (same || rows[i] || rows[i - 1])?.querySelector(".rq-row-title") || headingOf(view.querySelector("h1"));
      };
    }
    const missing = el.closest(".bs-missing");
    if (missing) {
      // A box set's missing film: the same frame again, its state now where Request was.
      const i = [...view.querySelectorAll(".bs-missing")].indexOf(missing);
      return () => {
        const li = view.querySelectorAll(".bs-missing")[i];
        return li && ([...li.querySelectorAll(FOCUSABLE)].at(-1) || headingOf(li));
      };
    }
    if (el.closest(".rq-season"))
      return () => view.querySelector(".rq-season button") || view.querySelector(".season-tabs [aria-selected=true]");
    // The page's own: its Remove, else its Request, else the first of its actions.
    return () =>
      [".rq-actions [data-rq-remove]", ".rq-actions .rq-ask", ".rq-ask-quiet", ".sheet-actions button"]
        .map((sel) => view.querySelector(sel))
        .find(Boolean);
  }
  const headingOf = (h) => {
    h?.setAttribute("tabindex", "-1");
    return h;
  };
  // Redraw in place: the window's and each poster row's scroll kept, focus where it was.
  // A request made on Requests' rows joins the list above them: the window
  // scrolls by as much, so the card pressed stays under the pointer.
  const redraw = (from) => {
    const y = scrollY;
    // Each row's sideways scroll by its heading, as Your requests can appear above the rest.
    const nameOfRow = (r) => r.closest("section")?.querySelector("h2")?.textContent;
    const rows = new Map([...view.querySelectorAll(".poster-row")].map((r) => [nameOfRow(r), r.scrollLeft]));
    const find = from && spot(from);
    const card = from?.closest(".rq-find .rq-card");
    const before = card?.getBoundingClientRect().top;
    route();
    scrollTo(0, y);
    view.querySelectorAll(".poster-row").forEach((r) => (r.scrollLeft = rows.get(nameOfRow(r)) || 0));
    const found = find?.();
    const after = card && found?.closest(".rq-card")?.getBoundingClientRect().top;
    if (after !== undefined && before !== undefined) scrollBy(0, after - before);
    found?.focus({ preventScroll: true });
  };
  document.addEventListener("click", (e) => {
    const t = e.target.closest?.(
      "[data-rq-ask], [data-rq-again], [data-rq-remove], [data-rq-season], [data-rq-list], [data-rq-test], [data-rq-drop], [data-rq-target], [data-rq-cancel], [data-rq-hook-copy], [data-rq-hook-renew]",
    );
    if (!t) return;
    e.preventDefault();
    if (t.dataset.rqAsk) {
      ask(t.dataset.rqAsk);
      redraw(t);
    } else if (t.dataset.rqAgain) {
      again(t.dataset.rqAgain);
      redraw(t);
    } else if (t.dataset.rqRemove) {
      removeRequest(t.dataset.rqRemove);
      redraw(t);
    } else if (t.dataset.rqSeason) {
      const [id, n] = t.dataset.rqSeason.split("/");
      ask(id, { what: seasonWhat(Number(n)), library: "shows" });
      redraw(t);
    } else if (t.dataset.rqList) {
      const ref = t.dataset.rqList;
      if (myListRefs.has(ref)) myListRefs.delete(ref);
      else myListRefs.add(ref);
      say(myListRefs.has(ref) ? "Added to My List." : "Removed from My List.");
      redraw();
      view.querySelector(`[data-rq-list="${ref}"]`)?.focus({ preventScroll: true });
    } else if (t.dataset.rqTest) {
      const address = view.querySelector("#rq-address")?.value.trim();
      const key = view.querySelector("#rq-key")?.value.trim();
      RQ.adding = {
        form: t.closest("form").dataset.rqConn,
        name: view.querySelector("#rq-name")?.value.trim(),
        address,
        key,
        profile: view.querySelector("#rq-profile")?.value ?? RQ.adding?.profile,
        root: view.querySelector("#rq-root")?.value ?? RQ.adding?.root,
        test: !address ? "unreachable" : !key ? "refused" : "ok",
      };
      redraw();
      view.querySelector(".rq-conn-form [aria-invalid], [data-rq-test]")?.focus({ preventScroll: true });
    } else if (t.dataset.rqCancel) {
      RQ.adding = null;
      location.hash = connected() ? "#settings/automation" : "#settings/connections";
    } else if (t.dataset.rqHookCopy) {
      const c = conn(t.dataset.rqHookCopy);
      if (!navigator.clipboard) say("It couldn’t be copied.");
      else
        navigator.clipboard.writeText(hookAddress(c)).then(
          () => say("Copied."),
          () => say("It couldn’t be copied."),
        );
    } else if (t.dataset.rqHookRenew) {
      const c = conn(t.dataset.rqHookRenew);
      A().askFirst?.({
        title: "Make a new webhook address?",
        body: `The old address stops working at once, so ${kindName(c.kind)} hears nothing until it has the new one.`,
        confirm: "Make a new address",
        onConfirm: () => {
          c.hook = hookKey();
          route();
          say("A new address is made.");
        },
      });
    } else if (t.dataset.rqDrop) {
      const c = conn(t.dataset.rqDrop);
      A().askFirst?.({
        title: `Remove ${esc(c.name)}?`,
        body: `Requests for ${forWhat(c.kind)} sent to it stay there; new ones can’t be made until another takes its place.`,
        confirm: "Remove",
        onConfirm: () => {
          RQ.connections.splice(RQ.connections.indexOf(c), 1);
          // Its libraries take no requests until another takes its place.
          for (const [lib, t] of Object.entries(RQ.targets)) if (t.connection === c.id) delete RQ.targets[lib];
          RQ.saved = `Removed ${c.name}.`;
          paintDestinations();
          location.hash = connected() ? "#settings/automation" : "#settings/connections";
        },
      });
    } else if (t.dataset.rqTarget) targetDialog(t.dataset.rqTarget);
  });
  // A request's choice: a show's episodes and the library, then Request.
  // Opening the choice puts focus on what's chosen, not on its Request: the
  // person sees the choice before a second press sends it. After the shared
  // placer, which focuses a menu's first button.
  document.addEventListener(
    "toggle",
    (e) => {
      if (e.newState !== "open" || !e.target.matches?.(".rq-menu")) return;
      setTimeout(() => e.target.querySelector("input:checked")?.focus());
    },
    true,
  );
  // A changed address or key hasn't been tested: what was tested no longer counts.
  document.addEventListener("input", (e) => {
    const form = e.target.closest?.("[data-rq-conn]");
    if (!form || !e.target.matches("#rq-address, #rq-key")) return;
    RQ.adding = {
      ...(RQ.adding?.form === form.dataset.rqConn ? RQ.adding : { form: form.dataset.rqConn }),
      name: form.querySelector("#rq-name").value.trim(),
      address: form.querySelector("#rq-address").value.trim(),
      key: form.querySelector("#rq-key").value.trim(),
      test: "untested",
    };
    // As the form draws itself untested: no answer, no Quality or Root folder, no Save.
    form.querySelector(".rq-test")?.remove();
    form.querySelectorAll("[aria-invalid]").forEach((x) => {
      x.removeAttribute("aria-invalid");
      if (x.id === "rq-key") x.setAttribute("aria-describedby", "rq-key-hint");
      else x.removeAttribute("aria-describedby");
    });
    form.querySelectorAll("#rq-profile, #rq-root").forEach((x) => x.closest(".field").remove());
    form.querySelector(".rq-form-end .primary").disabled = true;
  });
  document.addEventListener("submit", (e) => {
    const form = e.target.closest?.("[data-rq-form], [data-rq-conn]");
    if (!form) return;
    e.preventDefault();
    if (form.dataset.rqForm) {
      const ref = form.dataset.rqForm;
      let what = form.querySelector("[name=rq-what]:checked")?.value;
      if (what === "seasons") {
        const picked = [...form.querySelectorAll("[name=rq-season]:checked")].map((x) => x.value);
        // Nothing ticked asks for nothing: say so, and leave the choice open.
        if (!picked.length) {
          say("Choose a season to request.");
          form.querySelector("[name=rq-season]")?.focus();
          return;
        }
        what = seasonsWhat(picked);
      }
      const library = form.querySelector("[name=rq-lib]:checked")?.value;
      const menu = form.closest("[popover]");
      const opener = document.querySelector(`[popovertarget="${menu.id}"]`);
      menu.hidePopover();
      ask(ref, { what, library });
      redraw(opener);
    } else if (form.dataset.rqConn) {
      const id = form.dataset.rqConn;
      const name = view.querySelector("#rq-name").value.trim();
      if (id.startsWith("new-")) {
        const kind = id.slice(4);
        const c = {
          id: freeId(kind),
          kind,
          name: name || freeName(kind),
          address: view.querySelector("#rq-address").value.trim(),
          key: view.querySelector("#rq-key").value.trim().slice(-4),
          root: view.querySelector("#rq-root").value,
          roots: rootsOf(kind),
          profile: view.querySelector("#rq-profile").value,
          profiles: PROFILES,
          version: "5.14",
          health: "ok",
          hook: hookKey(),
        };
        RQ.connections.push(c);
        // It takes the requests of each library of its kind that has nowhere to send them.
        serverSample.libraries
          .filter((l) => l.kind === (kind === "sonarr" ? "shows" : "movies") && !RQ.targets[l.id])
          .forEach((l) => (RQ.targets[l.id] = { connection: c.id, root: c.root }));
        RQ.adding = null;
        RQ.saved = `Added ${c.name}.`;
      } else {
        const c = conn(id);
        Object.assign(c, {
          name: name || c.name,
          address: view.querySelector("#rq-address").value.trim(),
          // A new key, pasted over the masked one, is kept (by its last four).
          ...(!view.querySelector("#rq-key").value.startsWith("•") && {
            key: view.querySelector("#rq-key").value.trim().slice(-4),
          }),
          root: view.querySelector("#rq-root").value,
          profile: view.querySelector("#rq-profile").value,
        });
        RQ.saved = `Saved ${c.name}.`;
      }
      paintDestinations();
      location.hash = "#settings/automation";
    }
  });
  function targetDialog(libId) {
    const lib = serverSample.libraries.find((l) => l.id === libId);
    const choices = RQ.connections.filter((x) => x.kind === (lib.kind === "shows" ? "sonarr" : "radarr"));
    const t = RQ.targets[libId] || {};
    // The root folders are the chosen connection's, drawn again as another is chosen.
    const rootOptions = (c, root) =>
      c
        ? `<option value="">The connection’s own (${esc(c.root)})</option>${c.roots.map(([p, free]) => `<option value="${esc(p)}"${p === root ? " selected" : ""}>${esc(p)} · ${esc(free)}</option>`).join("")}`
        : "";
    A().openDialog?.(
      `${A().closeX?.() || ""}<h2 id="adm-dialog-title">Where requests for ${esc(lib.name)} go</h2>
      <div class="rq-target-form" data-lib="${libId}">
      <div class="field"><label for="rq-t-conn">Send requests to</label><select id="rq-t-conn"><option value="">Takes no requests</option>${choices.map((c) => `<option value="${c.id}"${c.id === t.connection ? " selected" : ""}>${esc(c.name)}</option>`).join("")}</select></div>
      <div class="field"><label for="rq-t-root">Root folder</label><select id="rq-t-root">${rootOptions(conn(t.connection) || choices[0], t.root)}</select><p class="hint" id="rq-t-root-hint">Choose the folder that is one of the library’s, whatever Radarr or Sonarr calls it, so what arrives is found.</p></div></div>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn primary" data-rq-tsave="${libId}">Save</button></div>`,
      false,
    );
    A().editing?.();
    const pick = document.querySelector("#rq-t-conn");
    pick?.addEventListener("change", () => {
      const root = document.querySelector("#rq-t-root");
      root.innerHTML = rootOptions(conn(pick.value), "");
      root.closest(".field").hidden = !pick.value;
    });
  }
  document.addEventListener("click", (e) => {
    const save = e.target.closest?.("[data-rq-tsave]");
    if (!save) return;
    const libId = save.dataset.rqTsave,
      box = save.closest("dialog");
    const c = box.querySelector("#rq-t-conn").value;
    // No root folder chosen: the connection's own.
    if (c) RQ.targets[libId] = { connection: c, root: box.querySelector("#rq-t-root").value || conn(c).root };
    else delete RQ.targets[libId];
    RQ.saved = `Saved where requests for ${serverSample.libraries.find((l) => l.id === libId).name} go.`;
    A().closeDialog?.();
    route();
  });

  /* ---------- After every page ---------- */

  renderHooks.push((parts) => {
    const [r0, id, sub] = parts;
    if (r0 === "title" && id) moreLikeThis(id);
    if (r0 === "show" && id) {
      moreLikeThis(id);
      showPage(id, sub);
    }
    if (r0 === "person" && id) personOther(id);
    if (r0 === "box-set" && id && !sub) boxSetMissing();
    if (r0 === "my-list") myListExtra();
    if (r0 === "search") searchEverywhere(parts);
    if (r0 === "settings" && id === "connections" && !sub) connectionsExtra();
    // Leaving Automation's forms drops an unsaved draft; Settings' list is drawn
    // again, as the first connection's Automation goes with it.
    const onForm =
      r0 === "settings" && id === "automation" && parts.slice(2).join("/") === RQ.adding?.form.replace(/^new-/, "new/");
    if (RQ.adding && !onForm) {
      const was = automationListed();
      RQ.adding = null;
      if (r0 === "settings" && automationListed() !== was) route();
    }
  });
  // A phone turned wide, or a wide window narrowed, redraws the page of a title that isn't here.
  matchMedia("(max-width: 680px)").addEventListener("change", () => {
    if (location.hash.startsWith("#tmdb/")) route();
  });

  /* ---------- The mockup's panel ---------- */

  const go = (q, h) => {
    const url = new URL(location.href);
    url.search = q ? "?" + q : "";
    url.hash = h;
    return url.pathname + url.search + url.hash;
  };
  const stateSelect = `<label>Dune: Part Two’s request <select id="mock-rq-state">${[
    ["", "Not requested"],
    ["requested", "Requested"],
    ["searching", "Looking for a copy"],
    ["downloading", "On its way, 42%"],
    ["importing", "Adding to Movies"],
    ["failed", "Couldn’t get it"],
  ]
    .map(([v, l]) => `<option value="${v}"${(wantOf("tm-dune-2")?.state || "") === v ? " selected" : ""}>${l}</option>`)
    .join("")}</select></label>`;
  const group = addMock(
    "Requests (RQ1, RQ9, RQ12)",
    `
    <a href="${go("", "#requests")}">Requests: your requests as a row, then titles to request</a>
    <a href="${go("rq=done", "#requests")}">Requests: nothing in progress, All requests at the top</a>
    <a href="${go("rq=gone", "#requests")}">Requests: a film deleted since it came, a show with a season deleted, and one that can’t play</a>
    <a href="${go("rq=gone", "#requests/all")}">All requests: the same, with Not here</a>
    <a href="${go("", "#requests/all")}">All requests: yours (Following, a watched one gone)</a>
    <a href="${go("rq=empty", "#requests")}">Requests: none yet, only the rows</a>
    <a href="${go("lists=thin", "#requests")}">Requests: one row long enough</a>
    <a href="${go("lists=none", "#requests")}">Requests: lists not fetched yet</a>
    <a href="${go("rq=empty&lists=none", "#requests")}">Requests: none yet, lists not fetched yet</a>
    <a href="${go("rq=empty&tmdb=off", "#requests")}">Requests: none yet, no TMDB</a>
    <a href="${go("", "#requests/list/trending")}">See all: Trending this week</a>
    <a href="${go("", "#requests/list/popular")}">See all: Popular, in its own order</a>
    <a href="${go("", "#requests/list/cinemas")}">See all: Coming to cinemas, with dates</a>
    <a href="${go("", "#requests/list/like_requested")}">See all: More like what you requested</a>
    <a href="${go("lists=done", "#requests/list/trending")}">See all: everything here or requested</a>
    <a href="${go("tmdb=off", "#requests/list/trending")}">See all: no TMDB</a>
    <a href="${go("lists=slow", "#requests/list/trending")}">See all: loading</a>
    <a href="${go("", "#requests/all/everyone")}">All requests: everyone’s, for administrators, the watched one still there</a>
    <a href="${go("", "#home")}">Home: Because you watched, Coming soon, Top Unwatched</a>
    <a href="${go("", "#tmdb/tm-dune-2")}">A film that isn’t here, requested and on its way</a>
    <a href="${go("", "#tmdb/tm-arrival")}">A film that isn’t here: Request, choosing a library</a>
    <a href="${go("", "#tmdb/tm-shogun")}">A show that isn’t here: which seasons</a>
    <a href="${go("", "#tmdb/tm-past-lives")}">A request that failed, with why</a>
    <a href="${go("", "#tmdb/tm-dune-3")}">Requested, not out yet</a>
    <a href="${go("rq=radarr", "#tmdb/tm-shogun")}">A show with only Radarr: not offered</a>
    ${stateSelect}
    <a href="${go("", "#show/show-silo/season-2")}">Silo: 2 episodes not here, Request season 2</a>
    <a href="${go("rq=gone", "#show/show-silo/season-2")}">Silo: season 2 on its way, with an episode that came and was deleted</a>
    <a href="${go("", "#show/show-ted-lasso/season-0")}">Ted Lasso: a special not here, Request specials</a>
    <a href="${go("", "#show/show-silo/season-3")}">Silo: season 3 requested, looking for a copy</a>
    <a href="${go("", "#box-set/hunger-games")}">A box set’s films that aren’t here</a>
    <a href="${go("", "#person/jennifer-lawrence")}">A person’s other work</a>
    <a href="${go("", "#title/film-521035514")}">More like this, with titles that aren’t here</a>
    <a href="${go("", "#search/hunger")}">Search: Search everywhere below the results</a>
    <a href="${go("", "#search/hunger/everywhere")}">Search everywhere: titles that aren’t here</a>
    <a href="${go("", "#search/dune/everywhere")}">Search everywhere with nothing here</a>
    <a href="${go("", "#my-list")}">My List with titles that aren’t here</a>
    <a href="${go("", "#settings/automation")}">Settings → Automation</a>
    <a href="${go("rq=trouble", "#settings/automation")}">Automation: Radarr can’t be reached</a>
    <a href="${go("rq=refused", "#settings/automation")}">Automation: Radarr refused the key</a>
    <a href="${go("rq=failing", "#settings/automation")}">Automation: Radarr answers, but is having trouble</a>
    <a href="${go("", "#settings/automation/new/radarr")}">Adding a second Radarr: named Radarr 2</a>
    <a href="${go("", "#settings/automation/radarr")}">Edit Radarr</a>
    <a href="${go("rq=off", "#settings/connections")}">No connection yet: Connections offers the first</a>
    <a href="${go("rq=off", "#settings/automation/new/radarr")}">Adding the first: Radarr</a>
    <p class="mock-note">Alex may request (only their own requests); Robin and Kids have limits, so they meet nothing that isn’t here, and Requests has no rows for them.</p>
    <button type="button" data-as="alex">See it as Alex</button>
    <button type="button" data-as="kids">See it as Kids</button>
    <button type="button" data-as="simon">See it as Simon</button>
    <p class="mock-note">Posters of titles that aren’t here are the mockup’s stock pictures, lettered; release dates are made up.</p>`,
  );
  group.addEventListener("click", (e) => {
    const as = e.target.closest("[data-as]");
    if (!as) return;
    try {
      sessionStorage.setItem("bosh-profile", as.dataset.as);
    } catch {}
    location.reload();
  });
  group.querySelector("#mock-rq-state").onchange = (e) => {
    const v = e.target.value;
    const r = R.list.find((x) => x.ref === "tm-dune-2");
    if (!v) {
      if (r) R.list.splice(R.list.indexOf(r), 1);
    } else if (r)
      Object.assign(r, {
        state: v,
        why: v === "failed" ? "Radarr found no copy that fits its HD-1080p profile." : "",
        ...(v === "downloading" && { pct: r.pct ?? 42, left: r.left ?? "about 25 min" }),
        plain: v === "failed" ? "No copy turned up in the quality this server takes." : "",
      });
    else
      R.list.unshift({
        id: "r1",
        ref: "tm-dune-2",
        library: "library",
        by: ["simon"],
        state: v,
        pct: 42,
        left: "about 25 min",
        when: "just now",
      });
    route();
  };

  route();
})();
