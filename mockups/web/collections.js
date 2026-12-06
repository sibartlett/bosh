// Collections and playlists (catalog.md → Collections and playlists, Smart
// rules, Home and rows; web.md → Libraries): a library's Collections tab, a
// collection's page, the editor with its rule builder, the rows on Home and
// on a library's home, the profile's playlists and a playlist's page, and
// adding a title to a playlist from its page, a card and the player.
// Loaded last, after admin.js (window.boshAdmin) and queue.js. Everything is
// inside one function, so its names can't clash with the other scripts'.
// It replaces index.html's sample collections and playlists, and takes over
// its collection and playlist pages by reassigning their helpers and with
// extraPages; the real client gets all of this from the server.
(() => {
  const A = window.boshAdmin;
  const esc = escapeText;
  const isTV = () => document.documentElement.classList.contains("tv");
  const phone = () => matchMedia("(max-width:680px)").matches;
  // The profile looking. profiles.js switches between profiles that aren't
  // limited without loading the page again, then calls route(): see resync.
  let me = mock.profile;
  let limited = ["kids", "theo"].includes(me.id); // as kids.js decides
  const P = {
    collection: "M4 7V4h13 M7 10V7h13 M10 10h12v11H10z",
    playlist: "M3 5h16 M3 10h12 M3 15h7 M14 13l6 4-6 4z",
    rule: "M4 5h16l-6 7v6l-4 2v-8z",
    person: "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8z M4.5 20.5a7.5 7.5 0 0 1 15 0",
    play: "M8 5.5v13l10-6.5z",
    shuffle:
      "M4 7h3c4 0 6 10 10 10h3 M4 17h3c1.6 0 2.8-1.6 4-3.6 M13 9.6C14.2 8.1 15.4 7 17 7h3 M17.5 4.5 20 7l-2.5 2.5 M17.5 14.5 20 17l-2.5 2.5",
    grip: "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01",
    up: "M12 19V5 M6 11l6-6 6 6",
    down: "M12 5v14 M6 13l6 6 6-6",
    close: "M6.5 6.5l11 11M17.5 6.5l-11 11",
    plus: "M12 5v14M5 12h14",
    more: "M5 12h.01M12 12h.01M19 12h.01",
    check: "M5 12.5l4.5 4.5L19 7.5",
    edit: "M4 20h4L19 9l-4-4L4 16z M14 6l4 4",
    home: "M3 10l9-7 9 7v11h-7v-7h-4v7H3z",
    trash: "M4 7h16 M9 7V4h6v3 M6 7l1 13h10l1-13",
    box: "M3 7.5 12 3l9 4.5v9L12 21l-9-4.5z M3 7.5 12 12l9-4.5 M12 12v9",
    sync: "M20 11a8 8 0 1 0-2.3 5.7 M20 4v7h-7",
    info: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 11v5.5M12 7.6v.1",
    art: "M4 5h16v14H4z M4 15l5-5 4 4 2-2 5 5 M15 9h.01",
    library: "M4 4h4v16H4z M10 4h4v16h-4z M16.5 4.5l3.5-1 3 15.5-3.5 1z",
    lock: "M7 11V8a5 5 0 0 1 10 0v3 M5 11h14v10H5z",
    search: "M15.5 15.5 21 21 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0",
    link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
  };
  const ic = (name, cls = "cl-icon") =>
    `<svg class="${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${P[name]}"/></svg>`;
  // "Movies’ home", "Kids Movies’ home", "Simon’s server".
  const poss = (name, html = true) => {
    const n = html ? esc(name) : name;
    return /s$/i.test(name) ? `${n}’` : `${n}’s`;
  };
  const plural = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;
  const live = document.createElement("p");
  live.className = "sr-only";
  live.setAttribute("role", "status");
  document.body.append(live);
  const say = (text) => {
    live.textContent = "";
    setTimeout(() => {
      live.textContent = text;
    }, 60);
  };
  const flagged = (parts, flag) => parts.includes(flag);
  const film = (id) => films.find((f) => f[0] === id);
  const seen = (id) => Boolean(film(id));
  const watchState = (id) => formats[id]?.[0] || "Unwatched";
  const yearOf = (id) => film(id)?.[2] || 0;
  const creditsOf = (id) => filmCredits[id] || {};
  // Audience ratings, for Top Rated (sample values).
  const audience = (id) => 5 + ((parseInt(id.replace(/\D/g, "").slice(-3), 10) || 0) % 47) / 10;
  // The order films arrived in: the list's own order, newest first.
  const arrived = (id) => films.findIndex((f) => f[0] === id);

  /* ---------- The sample collections ---------- */
  // kind: manual (by hand) or smart (a rule). Box sets aren't collections:
  // box-sets.js draws them.
  // from: where it came from, for administrators (plex, or tool: a tool with a
  // token, by the name the administrator gave the token).
  // The rule is kept as data; `pick` stands in for the server evaluating it
  // for the profile looking, from films (which limits have already trimmed).
  const R = (match, items) => ({ match, items });
  const C = (field, op, value) => ({ field, op, value });
  const sample = [
    {
      id: "recently-added",
      library: "library",
      name: "Recently Added",
      added: 400,
      updated: 400,
      kind: "smart",
      builtIn: true,
      rule: { list: "movies", where: R("all", []), sort: "added", limit: 0 },
      pick: () => films.map((f) => f[0]),
    },
    {
      id: "recently-released",
      library: "library",
      name: "Recently Released",
      added: 400,
      updated: 400,
      kind: "smart",
      builtIn: true,
      rule: { list: "movies", where: R("all", [C("released", "last", [1, "years"])]), sort: "released", limit: 0 },
      pick: () => films.filter((f) => f[2] >= 2026).map((f) => f[0]),
    },
    {
      id: "top-rated",
      library: "library",
      name: "Top Rated",
      added: 400,
      updated: 400,
      kind: "smart",
      builtIn: true,
      rule: { list: "movies", where: R("all", [C("audience", "least", 7)]), sort: "audience", limit: 0 },
      pick: () =>
        films
          .map((f) => f[0])
          .filter((id) => audience(id) >= 7)
          .sort((a, b) => audience(b) - audience(a)),
    },
    {
      id: "top-unwatched",
      library: "library",
      name: "Top Unwatched",
      added: 400,
      updated: 400,
      kind: "smart",
      builtIn: true,
      rule: {
        list: "movies",
        where: R("all", [C("audience", "least", 7), C("watch", "is", "unwatched")]),
        sort: "audience",
        limit: 0,
      },
      pick: () =>
        films
          .map((f) => f[0])
          .filter((id) => audience(id) >= 7 && watchState(id) !== "Watched")
          .sort((a, b) => audience(b) - audience(a)),
      pickAll: () => films.map((f) => f[0]).filter((id) => audience(id) >= 7),
    },
    {
      id: "late-night",
      library: "library",
      name: "Late Night",
      added: 60,
      updated: 3,
      kind: "smart",
      summary: "Thrillers, horror and anything rated R that you haven’t seen yet, for when the house is asleep.",
      rule: {
        list: "movies",
        where: R("all", [
          R("any", [C("genre", "is", ["Thriller", "Horror"]), C("rating", "is", ["R"])]),
          C("watch", "is", "unwatched"),
        ]),
        sort: "added",
        limit: 20,
      },
      pick: () =>
        films
          .filter(
            (f) =>
              (["Thriller", "Horror"].includes(f[3]) || creditsOf(f[0]).rating === "R") &&
              watchState(f[0]) !== "Watched",
          )
          .map((f) => f[0])
          .slice(0, 20),
      pickAll: () =>
        films.filter((f) => ["Thriller", "Horror"].includes(f[3]) || creditsOf(f[0]).rating === "R").map((f) => f[0]),
    },
    {
      id: "holiday-favorites",
      library: "library",
      name: "Holiday Favorites",
      added: 30,
      updated: 30,
      kind: "manual",
      from: "plex",
      sort: "custom",
      plexWhy: "its Plex filter used “Unmatched”, which Bosh doesn’t have",
      // Its poster came from Plex with it (the mockup's stand-in picture).
      poster: "forest.jpg",
      plexPoster: "forest.jpg",
      items: ["film-344796733", "film-581019360", "film-1440401528", "film-286621192", "film-1592867461"],
    },
    {
      id: "trending",
      library: "library",
      name: "Trending This Week",
      added: 90,
      updated: 1,
      kind: "manual",
      from: "tool",
      tool: "Library sync",
      sort: "custom",
      items: [
        "film-6821732138",
        "film-1880810604",
        "film-6793590242",
        "film-6808034868",
        "film-6791110621",
        "film-6825120884",
      ],
    },
    {
      id: "animation",
      library: "library",
      name: "Animated Adventures",
      added: 12,
      updated: 9,
      kind: "manual",
      backdrop: "none", // an administrator chose no backdrop: the plain head
      sort: "custom",
      items: ["film-6791110621", "film-1338530881", "film-1886871755", "film-6779829484"],
    },
    // Covers in a grid: a chosen poster and backdrop, automatic covers of
    // one and two films, one whose first film's poster hasn't arrived (passed
    // over), and an empty one (only administrators see it).
    {
      id: "oscar-nights",
      library: "library",
      name: "Oscar Nights",
      added: 40,
      updated: 12,
      kind: "manual",
      sort: "custom",
      summary: "The ones that took the big prize, for a night in with the good glasses.",
      poster: "city.jpg",
      backdrop: "night.jpg",
      items: ["film-6830390267", "film-1538251548", "film-6801608783", "film-1715087295", "film-6817052242"],
    },
    {
      id: "double-bill",
      library: "library",
      name: "Double Bill",
      added: 8,
      updated: 8,
      kind: "manual",
      sort: "custom",
      items: ["film-6808370288", "film-6822549451"],
    },
    {
      id: "one-to-watch",
      library: "library",
      name: "One to Watch",
      added: 5,
      updated: 5,
      kind: "manual",
      sort: "custom",
      items: ["film-6788867495"],
    },
    {
      id: "rainy-day",
      library: "library",
      name: "Rainy Day",
      added: 20,
      updated: 4,
      kind: "manual",
      sort: "custom",
      items: ["film-6805950597", "film-1896844187", "film-6786409023", "film-6803706922"],
    },
    {
      id: "shelved",
      library: "library",
      name: "Shelved for Later",
      added: 2,
      updated: 2,
      kind: "manual",
      sort: "custom",
      items: [],
    },
    {
      id: "kids-recently-added",
      library: "kids-movies",
      name: "Recently Added",
      added: 200,
      updated: 200,
      kind: "smart",
      builtIn: true,
      rule: { list: "movies", where: R("all", []), sort: "added", limit: 0 },
      pick: () => (accessibleLibraries.find((l) => l.id === "kids-movies")?.items || []).map((f) => f[0]),
    },
    {
      id: "christmas",
      library: "kids-movies",
      name: "Christmas",
      added: 25,
      updated: 25,
      kind: "manual",
      sort: "custom",
      items: ["film-1440401528", "film-286621192", "film-1592867461", "film-344796733", "film-581019360"],
    },
    {
      id: "kids-animated",
      library: "kids-movies",
      name: "Animated Adventures",
      added: 14,
      updated: 6,
      kind: "manual",
      sort: "custom",
      items: ["film-6791110621", "film-1338530881", "film-1886871755", "film-6779829484", "film-6805025142"],
    },
  ];
  // Rows on Home and on each library's home, in the administrators' order.
  const rows = {
    home: ["recently-added", "kids-recently-added", "late-night", "holiday-favorites"],
    library: ["recently-released", "top-rated", "late-night", "holiday-favorites", "trending"],
    "kids-movies": ["kids-recently-added", "christmas", "kids-animated"],
  };
  // The sample states this file adds, in the address: ?cl=… (empty, loading,
  // error, nocollections, many: more than a screen holds, so the tab offers
  // a search).
  const clState = new URLSearchParams(location.search).get("cl") || "";
  collections.length = 0;
  if (clState !== "nocollections") collections.push(...sample);
  if (clState === "many") {
    const more = [
      "Oscar Winners",
      "The Nolan Films",
      "Edge of Your Seat",
      "Sunday Afternoon",
      "Rainy Day",
      "Date Night",
      "Feel-Good Picks",
      "Heist Films",
      "Space and Beyond",
      "Courtroom Drama",
      "Road Trips",
      "Based on a True Story",
      "Under 90 Minutes",
      "Cult Classics",
      "The ’80s",
      "The ’90s",
      "Foreign Language",
      "Musicals",
      "Sports Stories",
      "Westerns",
      "Whodunits",
      "Coming of Age",
      "Directors’ Debuts",
      "Long Weekend",
      "Critics’ Picks",
      "Época de Oro",
    ];
    more.forEach((name, i) =>
      collections.push({
        id: `more-${i}`,
        library: "library",
        name,
        kind: "manual",
        sort: "custom",
        added: 5 + i * 7,
        updated: 2 + ((i * 11) % 40),
        items: films.slice(i % 20, (i % 20) + 4).map((f) => f[0]),
      }),
    );
  }

  // What a profile sees of a collection: only in the libraries it sees, only
  // the works its limits let through. A collection with none isn't listed.
  const libOf = (c) => accessibleLibraries.find((l) => l.id === c.library);
  const allOf = (c) => (c.kind === "smart" ? c.pick() : c.items).filter(seen);
  // One made for whoever is looking that leaves this profile nothing is still
  // listed (its page says so), and administrators see empty ones too; only a
  // collection the profile's limits empty is left out.
  const couldHold = (c) => (c.pickAll?.() || []).filter(seen).length > 0;
  const visible = () =>
    collections.filter((c) => libOf(c) && (allOf(c).length || (viewerRule(c) && couldHold(c)) || mock.admin));
  const byId = (id) => collections.find((c) => c.id === id && libOf(c));
  // Built-in Recently Added left untouched is "Recently Added in <library>" on Home.
  const rowName = (c) =>
    c.builtIn && c.id.endsWith("recently-added") && !c.renamed ? `Recently Added in ${libOf(c).name}` : c.name;
  // Where the rule depends on who's looking (the viewer's own data).
  const viewerFields = new Set(["watch", "plays", "lastWatched", "myRating", "myList"]);
  const usesViewer = (node) => (node.items ? node.items.some(usesViewer) : viewerFields.has(node.field));
  const withoutViewer = (g) => ({
    ...g,
    items: g.items.filter((n) => n.items || !viewerFields.has(n.field)).map((n) => (n.items ? withoutViewer(n) : n)),
  });
  const viewerRule = (c) => c.kind === "smart" && usesViewer(c.rule.where);

  /* ---------- Playlists: the profile's own ---------- */
  // An entry is a film's id, or an episode as "show/season/episode", or a show.
  const playlistSamples = {
    simon: [
      {
        id: "family-night",
        name: "Family Night",
        kind: "manual",
        items: ["film-344796733", "film-581019360", "film-1338530881", "film-6791110621", "film-1886871755"],
      },
      {
        id: "sunday",
        name: "Sunday catch-up",
        kind: "manual",
        items: [
          "show-slow-horses/5/5",
          "show-slow-horses/5/6",
          "film-1880810604",
          "show-ted-lasso/3/1",
          "film-6825120884",
        ],
      },
      {
        id: "after-dark",
        name: "After Dark",
        kind: "manual",
        items: ["film-1538251548", "film-6807575287", "film-6817876384"],
      },
      {
        id: "unseen-thrillers",
        name: "Thrillers I haven’t seen",
        kind: "smart",
        rule: {
          list: "movies",
          where: R("all", [C("genre", "is", ["Thriller"]), C("watch", "is", "unwatched")]),
          sort: "released",
          limit: 0,
        },
        pick: () => films.filter((f) => f[3] === "Thriller" && watchState(f[0]) !== "Watched").map((f) => f[0]),
      },
    ],
    kids: [
      {
        id: "movie-night",
        name: "Movie night",
        kind: "manual",
        items: ["film-1338530881", "film-6791110621", "film-1886871755", "film-6779829484"],
      },
    ],
  };
  // Each profile's own; a profile without samples gets none.
  const loaded = {};
  function loadPlaylists() {
    playlists.length = 0;
    if (clState === "empty") return;
    loaded[me.id] ||= (playlistSamples[me.id] || (limited ? playlistSamples.kids : []) || []).map((p) => ({
      ...p,
      items: p.items ? [...p.items] : undefined,
    }));
    playlists.push(...loaded[me.id]);
  }
  loadPlaylists();
  const entryInfo = (spec) => {
    const [id, season, number] = spec.split("/");
    if (id.startsWith("show-")) {
      const show = shows.find((s) => s.id === id);
      if (!show) return null;
      if (!season)
        return {
          kind: "show",
          id,
          title: show.title,
          line: seasonCount(show),
          art: show.poster,
          minutes: 0,
          href: `#show/${id}`,
          play: `#play/${id}`,
        };
      const ep = show.seasons.find((s) => s.number === Number(season))?.episodes.find((e) => e[0] === Number(number));
      if (!ep) return null;
      return {
        kind: "episode",
        id: spec,
        title: ep[1],
        show: show.title,
        line: `${show.title} · ${episodeCode(Number(season), ep[0])}`,
        art: ep[5] || show.poster,
        still: true,
        minutes: ep[2],
        href: `#show/${id}/season-${season}/episode-${number}`,
        play: `#play/${id}/${season}/${number}/start`,
      };
    }
    const f = film(id);
    if (!f) return null;
    return {
      kind: "film",
      id,
      title: bareTitle(f[1], f[2]),
      line: `${f[2]} · ${f[3]}`,
      art: `${id}.jpg`,
      minutes: creditsOf(id).minutes || 110,
      href: `#title/${id}`,
      play: `#play/${id}/start`,
    };
  };
  const plItems = (p) => (p.kind === "smart" ? p.pick() : p.items).filter((s) => entryInfo(s));
  const runtime = (mins) => {
    const h = Math.floor(mins / 60),
      m = mins % 60;
    return h ? `${h} h${m ? ` ${m} min` : ""}` : `${m} min`;
  };
  const kindsOf = (specs) => {
    const k = new Set(specs.map((s) => entryInfo(s).kind));
    return k.size === 1 ? { film: "film", episode: "episode", show: "show" }[[...k][0]] : "title";
  };

  /* ---------- Covers ---------- */
  // One rule for every collection, by hand or by a rule (DESIGN.md → A
  // collection's cover): the poster an administrator chose, or brought from
  // Plex, shown whole with no name over it; otherwise an automatic cover, its
  // cover works' posters, four whole in a 2×2 (quad); and
  // only an empty collection gets a drawn one: the same frames, empty. Nothing
  // on a cover says how the collection is made. The arrangements offered:
  // fan2 (a tight fan, the front poster large and the two behind bleeding off
  // the edges), fan3 (the same on its own front poster, blurred), wings (the
  // front poster full height in the middle, the next two as panels either
  // side), frame (the front poster whole, over the next two filling the
  // cover), frame2 (the same, balanced), quad (four whole posters), row3
  // (three in a row, overlapping), and strips (three slices edge to edge).
  // ?cover= shows another across the mockup.
  const COVER_STYLES = ["fan2", "fan3", "wings", "frame", "frame2", "quad", "wall", "row3", "strips"];
  // The empty cover: two lights placed by the id, no text (chosen), a
  // spotlight, a title card, quiet tiles, or the collection's mark on a glow
  // (?empty=).
  const EMPTY_STYLES = ["aurora", "spotlight", "title", "tiles", "glow", "dashed"];
  const emptyStyle = EMPTY_STYLES.find((k) => k === new URLSearchParams(location.search).get("empty")) || "aurora";
  const coverStyle = COVER_STYLES.find((k) => k === new URLSearchParams(location.search).get("cover")) || "quad";
  const tones = ["forest", "deep", "night", "primary"];
  const toneOf = (id) => tones[[...id].reduce((t, ch) => t + ch.charCodeAt(0), 0) % tones.length];
  // Posters that haven't arrived, for the sample that shows one passed over.
  const noPoster = new Set(["film-6805950597"]);
  // A poster as the cover holds it: the picture, or the drawn placeholder
  // (the title in the display face) when none of the first works has one.
  const card = (id, i) =>
    id && !noPoster.has(id)
      ? `<span class="cc-card cc-${i}"><img src="${id}.jpg" alt=""></span>`
      : `<span class="cc-card cc-${i} cc-none"><span>${id ? esc(bareTitle(film(id)?.[1] || "", film(id)?.[2])) : ""}</span></span>`;
  // The works a cover shows: the first ones with a poster (one without is
  // passed over), three of them, four on quad and row3.
  // Each collection's cover works are picked once for its library, not per
  // page (specs/catalog.md → A collection's cover): oldest first, each takes
  // from its first eight the works no collection before it shows, in order,
  // then tops up with the rest, so Recently Added and Recently Released don't
  // look alike.
  // Picked again whenever a collection changes (its poster, works or rule).
  let picks = null;
  let picksSig = "";
  function picksOf(c) {
    // Switching profiles reloads the page, which drops the cache.
    const sig = JSON.stringify(collections);
    if (!picks || sig !== picksSig) {
      picks = new Map();
      picksSig = sig;
      const taken = new Map();
      const firsts = (x) =>
        allOf(x)
          .filter((id) => !noPoster.has(id))
          .slice(0, 8);
      const oldestFirst = [...collections].sort((a, b) => (b.added ?? 0) - (a.added ?? 0));
      for (const x of oldestFirst) {
        if (x.poster) continue;
        if (!taken.has(x.library)) taken.set(x.library, new Set());
        const shown = taken.get(x.library);
        const ids = firsts(x);
        const mine = [...ids.filter((id) => !shown.has(id)), ...ids.filter((id) => shown.has(id))].slice(0, 5);
        // Four cover works; a fifth only for the set-aside wall, unclaimed.
        mine.slice(0, 4).forEach((id) => shown.add(id));
        picks.set(x.id, mine);
      }
      // One with a chosen poster claims nothing, but Automatic's preview
      // shows what it would get, after all the others.
      for (const x of collections) {
        if (!x.poster) continue;
        const shown = taken.get(x.library) || new Set();
        const ids = firsts(x);
        picks.set(x.id, [...ids.filter((id) => !shown.has(id)), ...ids.filter((id) => shown.has(id))].slice(0, 5));
      }
    }
    return picks.get(c.id) || [];
  }
  function coverWorks(ids, picked = [], most = 3) {
    const withPoster = ids.filter((id) => !noPoster.has(id));
    const first = picked.filter((id) => withPoster.includes(id));
    const shown = [...first, ...withPoster.filter((id) => !first.includes(id))].slice(0, most);
    return shown.length ? shown : ids.slice(0, 1);
  }
  // Where an empty cover's two lights fall, from the collection's id (as
  // the server picks them, specs/catalog.md#a-collections-cover): FNV-1a
  // over the id, mixed, a byte of it for each coordinate, so a rename never
  // moves them.
  function hashOf(id) {
    let h = 0x811c9dc5;
    for (const ch of id) h = Math.imul(h ^ ch.charCodeAt(0), 0x01000193) >>> 0;
    // MurmurHash3's finalizer, so ids that differ by a character land apart.
    h = Math.imul(h ^ (h >>> 16), 0x85ebca6b) >>> 0;
    h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35) >>> 0;
    return (h ^ (h >>> 16)) >>> 0;
  }
  function lightsOf(id) {
    const h = hashOf(id);
    const at = (byte, lo, span) => lo + (((h >>> (8 * byte)) & 0xff) % span);
    return `--x1:${at(0, 5, 91)}%;--y1:${at(1, 5, 41)}%;--x2:${at(2, 5, 91)}%;--y2:${at(3, 55, 41)}%`;
  }
  // An empty collection's or playlist's cover. The chosen one, two lights,
  // is made by the server like a composed cover; the others were weighed.
  // On one of four dark fields picked by the collection.
  function emptyCover(style, key, name, cls, how = emptyStyle) {
    const tone = `tone-${toneOf(key || "x")}`;
    if (how === "tiles")
      return `<span class="cover collection-cover cc-auto cc-empty cc-e-tiles ${tone} ${cls}"><span></span><span></span><span></span><span></span></span>`;
    if (how === "title")
      return `<span class="cover collection-cover cc-auto cc-empty cc-e-title ${tone} ${cls}"><span class="cc-e-name" aria-hidden="true">${esc(name || "Untitled")}</span></span>`;
    const label = esc(name || "Untitled");
    if (how === "spotlight")
      return `<span class="cover collection-cover cc-auto cc-empty cc-e-spot ${tone} ${cls}"><span class="cc-e-beam"></span><span class="cc-e-label" aria-hidden="true">${label}</span></span>`;
    if (how === "aurora")
      // No text at all, so every language is treated alike.
      return `<span class="cover collection-cover cc-auto cc-empty cc-e-aurora ${tone} ${cls}"><span class="cc-e-lights" style="${lightsOf(key || "x")}"></span></span>`;
    if (how === "glow")
      return `<span class="cover collection-cover cc-auto cc-empty cc-e-glow ${tone} ${cls}">${ic("collection", "cc-e-mark")}</span>`;
    return null;
  }
  function autoCover(ids, cls, style = coverStyle, key = "", picked = [], name = "") {
    const framed = style === "frame" || style === "frame2";
    if (!ids.length) {
      const drawn = emptyCover(style, key, name, cls);
      if (drawn) return drawn;
      // Empty: the arrangement's frames, drawn, on one of the theme's dark fields.
      const frames = style === "quad" ? 4 : 3;
      return `<span class="cover collection-cover cc-auto cc-empty ${style} n${frames} tone-${toneOf(key || "x")} ${cls}">${Array.from({ length: frames }, (_, i) => `<span class="cc-card cc-${i}"></span>`).join("")}</span>`;
    }
    // Four whole posters on Q; G takes a fourth to fill its open corners.
    let all = coverWorks(ids, picked, style === "wall" ? 5 : style === "quad" || style === "row3" ? 4 : 3);
    // The wall needs five; with fewer it's the 2×2.
    if (style === "wall" && all.length < 5) style = "quad";
    const shown = style === "row3" ? all.slice(0, 3) : all;
    const n = shown.length;
    const color = window.boshCoverColor?.(shown[0]) || "";
    // The front poster itself, enlarged and blurred, as the field: always on
    // fan3; on the others that fill the cover only for a lone film, which has
    // nothing beside it.
    const blur =
      !noPoster.has(shown[0]) &&
      (style === "fan3" ||
        (style === "row3" && !all[3]) ||
        (n === 1 && (style === "wings" || framed || style === "quad")))
        ? `<span class="cc-blur" aria-hidden="true"><img src="${shown[0]}.jpg" alt=""></span>`
        : "";
    // G's open corners show the next poster, dimmed, filling the cover.
    const fillId = style === "row3" ? all[3] : null;
    const fill =
      fillId && !noPoster.has(fillId)
        ? `<span class="cc-fill" aria-hidden="true"><img src="${fillId}.jpg" alt=""></span>`
        : "";
    // Wings and frame fill both sides: with two films, the second takes both,
    // unless one wing is asked for (a wider front).
    const sided = (style === "wings" || framed) && n === 2 && !cls.includes("onewing");
    const cards = sided ? [shown[0], shown[1], shown[1]] : shown;
    const ghost = n === 1 && !blur ? '<span class="cc-card cc-ghost"></span>' : "";
    return `<span class="cover collection-cover cc-auto ${style} n${n}${sided ? " sided" : ""} ${cls}"${color ? ` style="--field:${color}"` : ""}>${blur}${fill}${cards.map(card).join("")}${ghost}</span>`;
  }
  // A chosen poster. The mockup's stock pictures (not a film's poster, an
  // upload or a link) are lettered with the name to stand in for a poster's
  // own title, as box sets' are; Bosh draws nothing over it.
  // The stock stand-ins for a poster made for a collection, lettered with its
  // title; an upload or a link (tide, north) is shown as it is.
  const STOCK = new Set(["city.jpg", "forest.jpg"]);
  const stock = (src) => STOCK.has(src);
  const chosenCover = (src, name, cls) =>
    `<span class="cover collection-cover cc-chosen ${cls}"><img src="${src}" alt="">${stock(src) ? `<span class="cc-art-name" aria-hidden="true">${esc(name)}</span>` : ""}</span>`;
  function coverArt(c, cls = "", style = coverStyle) {
    if (c.poster) return chosenCover(c.poster, c.name, cls);
    // Each viewer's own works: one made for whoever is looking shows theirs.
    // Empty for this profile (all watched): the first it would hold.
    const ids = allOf(c).length ? allOf(c) : (c.pickAll?.() || []).filter(seen);
    return autoCover(ids, cls, style, c.id, picksOf(c), c.name);
  }
  function mosaic(specs, cls = "", name = "", key = "") {
    // Each picture once: two episodes of one show give its poster once.
    const arts = [
      ...new Set(
        specs
          .map((s) => entryInfo(s))
          .map((i) => (i.kind === "episode" ? shows.find((x) => x.id === i.id.split("/")[0]).poster : i.art)),
      ),
    ].slice(0, 4);
    if (!arts.length) return emptyCover("quad", key, name, `cc-sq ${cls}`, "aurora");
    if (arts.length < 4) return `<span class="pl-cover ${cls}" aria-hidden="true"><img src="${arts[0]}" alt=""></span>`;
    return `<span class="pl-cover four ${cls}" aria-hidden="true">${arts.map((a) => `<img src="${a}" alt="">`).join("")}</span>`;
  }

  /* ---------- index.html's helpers, as collections ---------- */
  // A collection's poster: its cover, its name and how many works.
  collectionPoster = function (c) {
    const n = allOf(c).length;
    const what = c.kind === "smart" && mock.admin ? "Smart · " : "";
    const card = `<a class="entry" href="#collection/${c.id}" aria-label="${esc(c.name)}, ${what}${plural(n, "film")}">${coverArt(c)}<strong>${esc(c.name)}</strong><small>${what}${plural(n, "film")}</small></a>`;
    // Administrators' cards have a menu (not on a TV): what the page's More has for the card.
    if (!mock.admin || isTV()) return card;
    return `<div class="card">${card}<button type="button" class="card-more" data-cl-card-more="${c.id}" aria-label="More for ${esc(c.name)}" title="More" tabindex="-1">${ic("more")}</button></div>`;
  };
  playlistRow = function (p) {
    const items = plItems(p);
    return `<a class="pl-row" href="#playlists/${p.id}">${mosaic(items, "", p.name, p.id)}<span class="pl-row-text"><strong>${esc(p.name)}</strong><small>${p.kind === "smart" ? `${ic("rule", "cl-icon tiny")}Updates itself · ` : ""}${plural(items.length, kindsOf(items))}${items.length ? ` · ${runtime(items.reduce((t, s) => t + entryInfo(s).minutes, 0))}` : ""}</small></span>${ic("more", "cl-icon chevron")}</a>`;
  };
  collectionPage = function (id) {
    if (id) {
      location.replace(`#collection/${id}`);
      return "";
    }
    return "";
  };
  // A library's Recommended is drawn by the render hook below.
  recommendedMovies = () => "";
  window.boshCollections = () => visible();
  window.boshHomeRows = () =>
    rows.home
      .map(byId)
      .filter(Boolean)
      .map((c) => ({ id: c.id, name: rowName(c), items: allOf(c).slice(0, 30) }))
      .filter((c) => c.items.length);

  /* ---------- Pages a library draws ---------- */
  const libRoute = (parts) => accessibleLibraries.find((l) => l.id === parts[0] && l.id !== "playlists");
  const kindWord = (lib) => (lib.id === "shows" ? "show" : "film");
  // The library's Collections tab: one grid, A to Z unless another order is
  // chosen; a search once there are more than a screen holds.
  const TAB_ORDERS = [
    ["title", "A to Z"],
    ["added", "Recently added"],
    ["updated", "Recently updated"],
  ];
  const FIND_PAST = 24;
  const tabOrder = () =>
    TAB_ORDERS.find(([k]) => k === new URLSearchParams(location.search).get("order"))?.[0] || "title";
  let tabFind = "";
  const fold = (text) => text.normalize("NFD").replace(/[̀-ͯ]/g, "").toLocaleLowerCase().replace(/[’']/g, "");
  const sortName = (name) => name.toLocaleLowerCase().replace(/^(the|a|an) /, "");
  function tabList(lib) {
    const order = tabOrder();
    const words = fold(tabFind.trim());
    return visible()
      .filter((c) => c.library === lib.id && (!words || fold(c.name).includes(words)))
      .sort(
        (a, b) =>
          (order === "added" ? a.added - b.added : order === "updated" ? a.updated - b.updated : 0) ||
          sortName(a.name).localeCompare(sortName(b.name)),
      );
  }
  function tabResults(lib) {
    const found = tabList(lib);
    if (!found.length)
      return `<div class="cl-nothing-found"><p>No collection’s name has “${esc(tabFind.trim())}” in it.</p><button type="button" class="link-button" data-cl-clear>Clear the search</button></div>`;
    return `<div class="grid cl-tab">${found.map(collectionPoster).join("")}</div>`;
  }
  const tabCount = (n) => (tabFind.trim() ? `${n} found` : plural(n, "collection"));
  function collectionsTab(lib) {
    const mine = visible().filter((c) => c.library === lib.id);
    if (clState === "loading")
      return `<div class="cl-skel-grid cl-tab" aria-hidden="true">${'<span class="cl-skel poster"></span>'.repeat(6)}</div><p class="sr-only" role="status">Loading collections…</p>`;
    if (!mine.length) {
      return mock.admin
        ? emptyState(
            "collection",
            `No collections in ${lib.name} yet`,
            `A collection gathers ${kindWord(lib)}s you choose, or every one a rule finds, such as unwatched thrillers. Put one on Home and everyone sees it as a row.`,
            `<a href="#collection/new/${lib.id}">New collection</a>`,
          )
        : emptyState(
            "collection",
            "No collections here yet",
            `Collections gather ${kindWord(lib)}s that go together. ${serverSample.owner || "Simon"}, who runs this server, makes them.`,
          );
    }
    const searchable = mine.length > FIND_PAST || tabFind;
    const order = tabOrder();
    const bar =
      `<div class="tools cl-tabtools"><label>Sort <select data-cl-taborder>${TAB_ORDERS.map(([k, l]) => `<option value="${k}"${k === order ? " selected" : ""}>${l}</option>`).join("")}</select></label>` +
      (searchable
        ? `<span class="cl-find">${ic("search")}<input type="search" data-cl-find value="${esc(tabFind)}" placeholder="Find a collection" aria-label="Find a collection in ${esc(lib.name)}" autocomplete="off" maxlength="200"></span>`
        : "") +
      `<small role="status" data-cl-count>${tabCount(tabList(lib).length)}</small>` +
      (mock.admin && !isTV()
        ? `<a class="btn secondary adm" href="#collection/new/${lib.id}">${ic("plus", "adm-icon")}New collection</a>`
        : "") +
      "</div>";
    return `<h2 class="sr-only">Collections in ${esc(lib.name)}</h2>${bar}<div data-cl-results>${tabResults(lib)}</div>`;
  }
  // Typing finds as it goes: the grid and the count change, the field keeps its place.
  document.addEventListener("input", (e) => {
    const t = e.target.closest?.("[data-cl-find]");
    if (!t) return;
    tabFind = t.value;
    const lib = libRoute(location.hash.slice(1).split("/"));
    if (!lib) return;
    view.querySelector("[data-cl-results]").innerHTML = tabResults(lib);
    view.querySelector("[data-cl-count]").textContent = tabCount(tabList(lib).length);
  });
  document.addEventListener("change", (e) => {
    const s = e.target.closest?.("[data-cl-taborder]");
    if (!s) return;
    const u = new URL(location.href);
    if (s.value === "title") u.searchParams.delete("order");
    else u.searchParams.set("order", s.value);
    history.replaceState(null, "", u);
    route();
    view.querySelector("[data-cl-taborder]")?.focus();
  });
  document.addEventListener("click", (e) => {
    if (!e.target.closest?.("[data-cl-clear]")) return;
    tabFind = "";
    route();
    view.querySelector("[data-cl-find]")?.focus();
  });
  window.addEventListener("hashchange", () => {
    tabFind = "";
  });
  function recommendedTab(lib) {
    const r = (rows[lib.id] || [])
      .map(byId)
      .filter(Boolean)
      .filter((c) => allOf(c).length);
    const resume = lib.items?.some((f) => f[0] === featured[0])
      ? `<section class="movie-shelf"><h2>Continue Watching</h2><button class="resume-card" data-play="${featured[0]}/resume" aria-label="Resume ${esc(featured[1])}, ${resumePoint.remaining}"><img src="${heroStill}" alt=""><progress max="100" value="${resumePoint.percent}" aria-label="Playback progress"></progress><strong${titleLangOf(featured[0])}>${titleText(featured[0], esc(featured[1]))}</strong><small>${resumePoint.remaining}</small></button></section>`
      : "";
    const shelves = r
      .map(
        (c) =>
          `<section class="movie-shelf"><div class="heading"><h2>${esc(c.name)}</h2><a href="#collection/${c.id}" aria-label="View ${esc(c.name)} collection">View collection</a>${shelfControls(esc(c.name))}</div><div class="poster-row">${movieCards({ items: allOf(c).slice(0, 30) })}</div></section>`,
      )
      .join("");
    const foot =
      mock.admin && !isTV()
        ? `<p class="cl-arrange adm"><a class="btn quiet" href="#rows/${lib.id}">${ic("edit", "adm-icon")}Arrange the rows on ${poss(lib.name)} home</a></p>`
        : "";
    return resume + shelves + foot;
  }
  renderHooks.push((parts) => {
    const lib = libRoute(parts);
    if (!lib || lib.items?.length === 0) return;
    const section = parts[1];
    if (section !== "collections" && section !== "recommended") return;
    if (lib.id === "shows" && section === "recommended") return; // TV Shows keeps its own rows
    view.querySelectorAll(".library-head ~ *").forEach((n) => n.remove());
    view.insertAdjacentHTML("beforeend", section === "collections" ? collectionsTab(lib) : recommendedTab(lib));
    view.querySelectorAll(".poster-row").forEach((row) => shelfObserver.observe(row));
  });
  // Home: the administrators' rows come from window.boshHomeRows (index.html);
  // administrators get a way to arrange them at Home's foot.
  renderHooks.push((parts) => {
    if (!["home", ""].includes(parts[0]) || !mock.admin || isTV() || mock.state === "empty" || mock.state === "loading")
      return;
    if (!view.querySelector(".hero")) return;
    view.insertAdjacentHTML(
      "beforeend",
      `<p class="cl-arrange adm"><a class="btn quiet" href="#rows/home">${ic("edit", "adm-icon")}Arrange Home’s rows</a></p>`,
    );
  });
  // A work's page: the collections it's in, after its cast.
  renderHooks.push((parts) => {
    if (parts[0] !== "title" || !film(parts[1])) return;
    const ins = visible().filter((c) => allOf(c).includes(parts[1]));
    if (!ins.length) return;
    view.insertAdjacentHTML(
      "beforeend",
      `<section class="movie-shelf cl-in"><div class="heading"><h2>In ${ins.length === 1 ? "a collection" : "collections"}</h2></div><div class="poster-row">${ins.map(collectionPoster).join("")}</div></section>`,
    );
  });

  /* ---------- Skeletons, empty and error ---------- */
  const skeletonPage = (square) =>
    `<div class="cl-head" aria-hidden="true"><span class="cl-skel ${square ? "square" : "poster"} cl-head-art"></span><div class="cl-head-text"><span class="cl-skel line w60 tall"></span><span class="cl-skel line w30"></span><span class="cl-skel line w80"></span><span class="cl-skel line w40"></span></div></div><div class="cl-skel-grid" aria-hidden="true">${'<span class="cl-skel poster"></span>'.repeat(12)}</div><p class="sr-only" role="status">Loading…</p>`;
  const outOfDate = () =>
    clState === "error"
      ? `<div class="adm"><div class="notice trouble cl-stale" role="status">${ic("sync", "adm-icon")}<div><p><strong>This page couldn’t be brought up to date.</strong> The server said: “The catalog is busy with a scan; try again in a moment.”</p><button type="button" class="btn secondary" data-cl-retry>Retry</button></div></div></div>`
      : "";
  const nothingHere = () => {
    document.title = "Bosh · Nothing here";
    document
      .querySelectorAll("#destinations a[aria-current], .mobile-home[aria-current]")
      .forEach((a) => a.removeAttribute("aria-current"));
    view.className = "library";
    view.innerHTML = emptyState(
      "search",
      "Nothing here",
      "This address doesn’t lead to anything in your libraries. Search for what you were after, or go back Home.",
      '<a class="empty-action" href="#home">Go to Home</a>',
      "h1",
    );
  };

  /* ---------- The rule, in words ---------- */
  const FIELDS = [
    [
      "The title",
      [
        ["title", "Title", "text"],
        ["year", "Year", "number"],
        ["decade", "Decade", "choice", ["1990s", "2000s", "2010s", "2020s"]],
        [
          "genre",
          "Genre",
          "tag",
          [
            "Action & Adventure",
            "Comedy",
            "Documentary",
            "Drama",
            "Horror",
            "Kids & Family",
            "Sci-Fi & Fantasy",
            "Thriller",
          ],
        ],
        ["label", "Label", "tag", ["Scary", "Family Night", "Too sad"], "admin"],
        ["collection", "Collection", "tag", null],
        ["studio", "Studio", "tag", ["A24", "Legendary", "Pixar", "Warner Bros."]],
        ["country", "Country", "tag", ["United Kingdom", "United States"]],
        ["rating", "Content rating", "tag", ["G", "PG", "PG-13", "R"]],
        ["duration", "Length", "minutes"],
      ],
    ],
    [
      "People",
      [
        ["actor", "Actor", "person"],
        ["director", "Director", "person"],
        ["writer", "Writer", "person"],
        ["producer", "Producer", "person"],
      ],
    ],
    [
      "Dates",
      [
        ["released", "Released", "date"],
        ["episodeReleased", "Episode release date", "date", null, "shows"],
        ["added", "Added", "date"],
      ],
    ],
    [
      "Ratings",
      [
        ["critics", "Critics’ rating", "score"],
        ["audience", "Audience rating", "score"],
      ],
    ],
    [
      "The copy",
      [
        ["resolution", "Resolution", "choice", ["4K", "1080p", "720p", "SD"]],
        ["hdr", "HDR", "choice", ["HDR", "Dolby Vision", "SDR"]],
        ["edition", "Edition", "text"],
        ["audioLang", "Audio language", "tag", ["English", "French", "Japanese", "Spanish"]],
        ["subLang", "Subtitle language", "tag", ["English", "French", "Spanish"]],
      ],
    ],
    [
      "For whoever is looking",
      [
        ["watch", "Watch state", "watch", ["unwatched", "in progress", "watched"]],
        ["plays", "Times watched", "number"],
        ["lastWatched", "Last watched", "date"],
        ["myRating", "Their rating", "score"],
        ["myList", "My List", "mylist"],
      ],
    ],
  ];
  const fieldDef = (key) => FIELDS.flatMap(([, f]) => f).find((f) => f[0] === key) || ["?", key, "text"];
  const OPS = {
    text: [
      ["is", "is"],
      ["not", "is not"],
      ["contains", "contains"],
      ["lacks", "doesn’t contain"],
    ],
    tag: [
      ["is", "is"],
      ["not", "is not"],
    ],
    person: [
      ["is", "is"],
      ["not", "is not"],
    ],
    choice: [
      ["is", "is"],
      ["not", "is not"],
    ],
    number: [
      ["is", "is"],
      ["least", "is at least"],
      ["most", "is at most"],
      ["between", "is between"],
    ],
    minutes: [
      ["least", "is at least"],
      ["most", "is at most"],
      ["between", "is between"],
    ],
    score: [
      ["least", "is at least"],
      ["most", "is at most"],
    ],
    date: [
      ["last", "is in the last"],
      ["notLast", "isn’t in the last"],
      ["before", "is before"],
      ["after", "is after"],
    ],
    watch: [
      ["is", "is"],
      ["not", "isn’t"],
    ],
    mylist: [
      ["in", "has it"],
      ["out", "doesn’t have it"],
    ],
  };
  const opWord = (type, op) => (OPS[type].find((o) => o[0] === op) || OPS[type][0])[1];
  function valueWords(f, c) {
    const [, , type] = f;
    const v = c.value;
    if (type === "tag" || type === "person") return (v || []).map((x) => `“${esc(x)}”`).join(" or ") || "…";
    if (type === "date")
      return ["last", "notLast"].includes(c.op) ? `${v?.[0] ?? "…"} ${v?.[1] || "days"}` : esc(v || "…");
    if (type === "minutes") return c.op === "between" ? `${v?.[0] ?? "…"} and ${v?.[1] ?? "…"} min` : `${v ?? "…"} min`;
    if (type === "number" && c.op === "between") return `${v?.[0] ?? "…"} and ${v?.[1] ?? "…"}`;
    if (type === "score") return `${v ?? "…"} out of 10`;
    if (type === "mylist") return "";
    return esc(v ?? "…");
  }
  function condWords(c) {
    const f = fieldDef(c.field),
      [, label, type] = f;
    if (type === "watch") {
      const yes = c.op !== "not";
      if (c.value === "in progress") return `the person looking ${yes ? "is" : "isn’t"} part way through it`;
      return `the person looking ${(c.value === "watched") === yes ? "has" : "hasn’t"} watched it`;
    }
    if (type === "mylist") return `it’s ${c.op === "out" ? "not " : ""}in their My List`;
    if (c.field === "episodeReleased") return `an episode’s release date ${opWord(type, c.op)} ${valueWords(f, c)}`;
    if (c.field === "myRating") return `their rating ${opWord(type, c.op)} ${valueWords(f, c)}`;
    return `${label.toLowerCase().replace("critics’", "critics’")} ${opWord(type, c.op)} ${valueWords(f, c)}`;
  }
  function groupWords(g, top) {
    const parts = g.items
      .map((n) => (n.items ? (n.items.length ? `(${groupWords(n)})` : "") : condWords(n)))
      .filter(Boolean);
    return parts.join(g.match === "all" ? " and " : " or ");
  }
  const SORTS = [
    ["added", "Date added, newest first"],
    ["released", "Release date, newest first"],
    ["title", "Title, A to Z"],
    ["audience", "Audience rating, highest first"],
    ["contentRating", "Content rating, youngest first"],
    ["custom", "Their own order"],
  ];
  const LISTS = {
    movies: ["Movies", "movie"],
    shows: ["Shows", "show"],
    seasons: ["Seasons", "season"],
    episodes: ["Episodes", "episode"],
  };
  // The rule as a lead and a short list, one line for each condition at the top:
  // "The first 20 movies, newest added first, where: · genre is … · …".
  const sortShort = {
    added: "newest added first",
    released: "newest released first",
    title: "A to Z",
    audience: "highest rated first",
    contentRating: "rated for the youngest first",
  };
  function ruleHtml(rule) {
    const top = rule.where,
      lines = top.items.map((n) => (n.items ? (n.items.length ? groupWords(n) : "") : condWords(n))).filter(Boolean);
    const lead = `${rule.limit ? `The first ${rule.limit}` : "All the"} ${LISTS[rule.list][0].toLowerCase()}, ${sortShort[rule.sort] || sortShort.added}`;
    if (!lines.length) return `<span class="cl-rule-lead">${lead}.</span>`;
    return `<span class="cl-rule-lead">${lead}, where${top.match === "any" && lines.length > 1 ? " any of these is true" : ""}:</span><ul class="cl-rule-list">${lines.map((l) => `<li>${l}</li>`).join("")}</ul>`;
  }

  /* ---------- A collection's backdrop ---------- */
  // c.backdrop: a picture chosen, "none", or unset for automatic: its first
  // film's backdrop in the collection's own order, not the viewer's sort (of
  // its first eight; each viewer's own works), as its cover is.
  const filmBackdrop = (id) => (typeof providerBackdrops === "object" ? providerBackdrops[id]?.src : "") || "";
  function backdropOf(c, ids) {
    if (c.backdrop === "none") return "";
    if (c.backdrop) return c.backdrop;
    const first = ids.slice(0, 8).find(filmBackdrop);
    return first ? filmBackdrop(first) : "";
  }

  /* ---------- Choose artwork: a collection's poster and backdrop ---------- */
  // The work's Choose artwork, for a collection (DESIGN.md → Choosing a
  // collection's artwork): Poster and Backdrop tabs, Automatic first, then
  // what Plex brought, its films' pictures, a picture from this computer, or
  // one from a link. Nothing changes until Save. From the editor, the
  // primary is "Use these" and the choice waits for the editor's Save.
  let art = null; // { c, saved: {poster, backdrop}, now: {…}, inEditor }
  const linkPicture = { poster: "north.jpg", backdrop: "lake.jpg" };
  function artOptions(c, kind, ids) {
    const opts = [];
    if (kind === "poster") {
      if (c.plexPoster) opts.push([c.plexPoster, chosenCover(c.plexPoster, c.name, ""), "From Plex", "1000 × 1500"]);
      ids
        .filter((id) => !noPoster.has(id))
        .slice(0, 8)
        .forEach((id) =>
          opts.push([
            `${id}.jpg`,
            `<img src="${id}.jpg" alt="">`,
            bareTitle(film(id)[1], film(id)[2]),
            "Its film’s poster",
          ]),
        );
    } else {
      ids
        .slice(0, 8)
        .filter(filmBackdrop)
        .forEach((id) =>
          opts.push([
            filmBackdrop(id),
            `<img src="${filmBackdrop(id)}" alt="">`,
            bareTitle(film(id)[1], film(id)[2]),
            "Its film’s backdrop",
          ]),
        );
    }
    // The picture chosen now, when it's none of these (one uploaded or fetched before).
    const saved = art?.saved?.[kind];
    if (saved && saved !== "none" && !opts.some(([v]) => v === saved))
      opts.unshift([
        saved,
        kind === "poster" ? chosenCover(saved, c.name, "") : `<img src="${saved}" alt="">`,
        "Your choice",
        "Shown now",
      ]);
    if (art?.uploaded?.[kind] && !opts.some(([v]) => v === art.uploaded[kind]))
      opts.push([
        art.uploaded[kind],
        `<img src="${art.uploaded[kind]}" alt="">`,
        "From this computer",
        kind === "poster" ? "1400 × 2100" : "2560 × 1440",
      ]);
    if (art?.linked?.[kind] && !opts.some(([v]) => v === art.linked[kind]))
      opts.push([
        art.linked[kind],
        `<img src="${art.linked[kind]}" alt="">`,
        "From a link",
        kind === "poster" ? "2000 × 3000" : "3840 × 2160",
      ]);
    return opts;
  }
  function artGrid(c, kind) {
    const ids = allOf(c);
    const on = art.now[kind] || "";
    const auto =
      kind === "poster"
        ? autoCover(ids, "", coverStyle, c.id, picksOf(c), c.name)
        : (() => {
            const b = ids.slice(0, 8).find(filmBackdrop);
            return b
              ? `<img src="${filmBackdrop(b)}" alt="">`
              : `<span class="add-tile cc-no-backdrop">${ic("art")}None yet</span>`;
          })();
    const tile = (value, pic, from, what) =>
      `<label class="art-opt"><input type="radio" name="cl-art-${kind}" value="${esc(value)}"${value === on ? " checked" : ""}>${pic}<span><strong>${esc(from)}</strong><small>${what}</small></span></label>`;
    return `<fieldset class="art-grid art-${kind} cl-art-grid"><legend class="adm-sr">${kind === "poster" ? "Poster" : "Backdrop"}</legend>
      ${tile("", auto, "Automatic", kind === "poster" ? "Its first films’ posters, kept up to date" : "Its first film’s, kept up to date")}
      ${kind === "backdrop" ? tile("none", `<span class="add-tile cc-no-backdrop">${ic("close")}No backdrop</span>`, "None", "The plain head") : ""}
      ${artOptions(c, kind, ids)
        .map(([v, pic, from, what]) => tile(v, pic, from, what))
        .join("")}
      <label class="art-opt add"><input type="file" accept="image/*" class="adm-sr" data-cl-art-file="${kind}"><span class="add-tile">${ic("plus")}Add a picture</span><span><strong>From this computer</strong><small>JPEG, PNG or WebP</small></span></label>
      <div class="art-opt add"><button type="button" class="add-tile cl-art-link-tile" data-cl-art-link="${kind}" aria-expanded="${art.linkOpen === kind}" aria-controls="cl-art-link-${kind}">${ic("link")}From a link</button><span><strong>From a link</strong><small>A picture on the web</small></span></div>
    </fieldset>
    <form class="cl-art-link" id="cl-art-link-${kind}" data-cl-art-link-form="${kind}"${art.linkOpen === kind ? "" : " hidden"} novalidate>
      <div class="field"><label for="cl-art-url-${kind}">A link to the picture</label><span class="cl-art-link-row"><input id="cl-art-url-${kind}" type="url" inputmode="url" placeholder="https://" autocomplete="off" value="${esc(art.url?.[kind] || "")}"${art.linkError === kind ? ` aria-invalid="true" aria-describedby="cl-art-url-err-${kind}"` : ""}><button type="submit" class="btn secondary">Fetch it</button></span>
      ${art.linkError === kind ? `<p class="field-error" id="cl-art-url-err-${kind}">${A.svg("alert")}That link isn’t a picture Bosh can read. Use a link that ends in the picture itself: JPEG, PNG or WebP.</p>` : `<p class="hint">Bosh keeps its own copy, so the picture stays if the link goes.</p>`}</div>
    </form>`;
  }
  const artDirty = () =>
    Boolean(art) && (art.now.poster !== art.saved.poster || art.now.backdrop !== art.saved.backdrop);
  function drawArt(redraw = false) {
    const c = art.c;
    const tab = art.tab || "poster";
    const dirty = artDirty();
    (redraw ? A.redrawDialog : A.openDialog)(`${A.closeX()}<h2 id="adm-dialog-title">Choose artwork</h2>
      <p class="dialog-lede">Without a choice, Bosh makes them from ${poss(c.name)} first films.</p>
      <div class="art-tabs" role="tablist" aria-label="Kind of picture"><button type="button" role="tab" id="tab-poster" aria-selected="${tab === "poster"}" aria-controls="panel-poster"${tab === "poster" ? "" : ' tabindex="-1"'}>Poster</button><button type="button" role="tab" id="tab-backdrop" aria-selected="${tab === "backdrop"}" aria-controls="panel-backdrop"${tab === "backdrop" ? "" : ' tabindex="-1"'}>Backdrop</button></div>
      <div role="tabpanel" id="panel-poster" aria-labelledby="tab-poster"${tab === "poster" ? "" : " hidden"}>${artGrid(c, "poster")}</div>
      <div role="tabpanel" id="panel-backdrop" aria-labelledby="tab-backdrop"${tab === "backdrop" ? "" : " hidden"}>${artGrid(c, "backdrop")}</div>
      <div class="dialog-foot end dialog-save"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn primary" data-cl-art-save aria-disabled="${!dirty}">${art.inEditor ? "Use these" : "Save"}</button></div>`);
  }
  function openArt(c, { inEditor = false, tab = "poster", from = "" } = {}) {
    const saved = inEditor
      ? { poster: draft.poster ?? (c?.poster || ""), backdrop: draft.backdrop ?? (c?.backdrop || "") }
      : { poster: c.poster || "", backdrop: c.backdrop || "" };
    art = {
      c: c || { id: "new", name: draft.name || "the collection", items: [], kind: "manual" },
      saved,
      now: { ...saved },
      inEditor,
      tab,
      linked: {},
      uploaded: {},
      url: {},
      from,
    };
    A.setOtherDraft({
      dirty: artDirty,
      what: `${poss(art.c.name)} artwork`,
      closed: () => {
        art = null;
      },
      // Opened from a card's ⋯ (hidden once its menu closes): back to the card.
      returnTo: () =>
        from ? view.querySelector(`[data-cl-card-more="${from}"]`)?.closest(".card")?.querySelector(".entry") : null,
    });
    drawArt();
  }
  // The sample states open the dialog on a tab, or with the link field open.
  let artSampled = false;
  function artSampleState() {
    const st = new URLSearchParams(location.search).get("art");
    if (artSampled) return;
    artSampled = Boolean(st);
    if (!st || !location.hash.startsWith("#collection/")) return;
    const c = byId(location.hash.slice(1).split("/")[1]);
    if (!c) return;
    openArt(c, { tab: st.startsWith("backdrop") ? "backdrop" : "poster" });
    if (st === "link" || st === "linkerror") {
      art.linkOpen = "poster";
      art.url.poster = st === "linkerror" ? "https://example.com/oscar-nights" : "https://example.com/oscar-nights.jpg";
      if (st === "linkerror") art.linkError = "poster";
      drawArt(true);
    }
    if (st === "chosen" && allOf(c).length) {
      art.now.poster = `${allOf(c)[1] ?? allOf(c)[0]}.jpg`;
      drawArt(true);
    }
  }
  const redrawArt = (focusSel) => {
    const dialog = A.dialogEl();
    const top = dialog.scrollTop;
    art.tab = dialog.querySelector(".art-tabs [aria-selected=true]")?.id === "tab-backdrop" ? "backdrop" : "poster";
    drawArt(true);
    dialog.scrollTop = top;
    if (focusSel) dialog.querySelector(focusSel)?.focus();
  };
  document.addEventListener("change", (e) => {
    if (!art) return;
    const r = e.target.closest?.("input[name^='cl-art-']");
    if (r) {
      art.now[r.name.slice(7)] = r.value;
      const dirty = art.now.poster !== art.saved.poster || art.now.backdrop !== art.saved.backdrop;
      A.dialogEl().querySelector("[data-cl-art-save]")?.setAttribute("aria-disabled", String(!dirty));
      return;
    }
    const f = e.target.closest?.("[data-cl-art-file]");
    if (f && f.files.length) {
      const kind = f.dataset.clArtFile;
      art.uploaded[kind] = kind === "poster" ? "tide.jpg" : "north.jpg";
      art.now[kind] = art.uploaded[kind];
      redrawArt(`input[name='cl-art-${kind}'][value='${art.now[kind]}']`);
      A.say("Added. It’s chosen; Save to use it.");
    }
  });
  document.addEventListener("click", (e) => {
    if (!art) return;
    const t = e.target;
    const l = t.closest?.("[data-cl-art-link]");
    if (l) {
      const kind = l.dataset.clArtLink;
      art.linkOpen = art.linkOpen === kind ? null : kind;
      redrawArt(art.linkOpen ? `#cl-art-url-${kind}` : `[data-cl-art-link='${kind}']`);
      return;
    }
    if (t.closest?.("[data-cl-art-save]")) {
      const b = t.closest("[data-cl-art-save]");
      if (b.getAttribute("aria-disabled") === "true") return;
      const { c, now, saved, inEditor, from } = art;
      art = null;
      A.setOtherDraft(null);
      A.closeDialog();
      if (inEditor) {
        draft.poster = now.poster;
        draft.backdrop = now.backdrop;
        redrawEditor();
        view.querySelector("[data-cl-art-ed]")?.focus();
        say("The cover changes when you save the collection.");
        return;
      }
      c.poster = now.poster || undefined;
      c.backdrop = now.backdrop || undefined;
      c.updated = 0;
      route();
      // Back to the card it was opened from (its ⋯ shows only on hover), else
      // More; after the dialog's own close has run.
      setTimeout(() =>
        (from
          ? view.querySelector(`[data-cl-card-more="${from}"]`)?.closest(".card")?.querySelector(".entry")
          : view.querySelector(".sheet-more")
        )?.focus(),
      );
      const words = ["Saved."];
      if (now.poster !== saved.poster)
        words.push(now.poster ? "This poster shows for everyone." : "Bosh makes the cover from its first films again.");
      if (now.backdrop !== saved.backdrop)
        words.push(
          now.backdrop === "none"
            ? "The page shows no backdrop."
            : now.backdrop
              ? "This backdrop shows for everyone."
              : backdropOf(c, allOf(c))
                ? "Bosh uses its first film’s backdrop again."
                : "The page shows no backdrop.",
        );
      say(words.join(" "));
      return;
    }
  });
  document.addEventListener("submit", (e) => {
    const form = e.target.closest?.("[data-cl-art-link-form]");
    if (!form || !art) return;
    e.preventDefault();
    const kind = form.dataset.clArtLinkForm;
    const url = form.querySelector("input").value.trim();
    art.url[kind] = url;
    if (!/^https?:\/\/.+\.(jpe?g|png|webp)(\?.*)?$/i.test(url)) {
      art.linkError = kind;
      redrawArt(`#cl-art-url-${kind}`);
      return;
    }
    art.linkError = null;
    art.linkOpen = null;
    art.linked[kind] = linkPicture[kind];
    art.now[kind] = linkPicture[kind];
    redrawArt(`input[name='cl-art-${kind}'][value='${linkPicture[kind]}']`);
    A.say("Fetched. It’s chosen; Save to use it.");
  });

  /* ---------- A collection's page ---------- */
  let editingOrder = null,
    note = null; // the id of the collection whose order is being changed
  // A tool is named as the administrator named its token, never by the app it
  // is (DESIGN.md → Principles); without a name, "another tool".
  const toolName = (c) => esc(c.tool || "another tool");
  const sorts = { custom: "Collection order", released: "Release date", title: "Title", added: "Date added" };
  function collectionHeader(c, ids, sortedIds) {
    const years = ids.map(yearOf).filter(Boolean),
      span = years.length
        ? Math.min(...years) === Math.max(...years)
          ? `${Math.min(...years)}`
          : `${Math.min(...years)}–${Math.max(...years)}`
        : "";
    const mins = ids.reduce((t, id) => t + (creditsOf(id).minutes || 0), 0);
    const lib = libOf(c);
    // What only administrators read: where it comes from and what keeps it.
    const adminLine = !mock.admin
      ? ""
      : c.kind === "smart"
        ? `<div class="cl-source">${ic("rule")}<div class="cl-source-body"><span class="cl-source-name">Updates itself${viewerRule(c) ? ' <span class="cl-viewer">' + ic("person", "cl-icon tiny") + "Different for each person</span>" : ""}</span>${ruleHtml(c.rule)}</div></div>`
        : c.from === "tool"
          ? `<div class="cl-source">${ic("sync")}<p><span class="cl-source-name">Kept by ${toolName(c)}</span> A tool makes this collection on its own schedule: what you change here lasts until its next run.</p></div>`
          : c.from === "plex"
            ? `<div class="cl-source">${ic("info")}<p><span class="cl-source-name">Brought from Plex as a fixed list</span> It was smart in Plex, but ${esc(c.plexWhy)}, so it came as the films it held then. <a href="#collection/${c.id}/edit/rule">Give it a rule</a></p></div>`
            : "";
    // What a watcher reads when the collection is different for each person.
    const viewerLine =
      !mock.admin && viewerRule(c)
        ? `<p class="cl-for-you">${ic("person", "cl-icon tiny")}Made for whoever is looking: it leaves out what you’ve watched.</p>`
        : "";
    const actions = ids.length
      ? `<div class="cl-actions"><a class="action cl-play" href="#play/${(sortedIds || ids)[0]}/start" data-cl-play="${c.id}">${ic("play")}Play</a><a class="sheet-secondary cl-shuffle" href="#play/${ids[Math.floor(ids.length / 2)]}/start">${ic("shuffle")}Shuffle</a>${mock.admin && !isTV() ? collectionMore(c) : ""}</div>`
      : mock.admin && !isTV()
        ? `<div class="cl-actions">${collectionMore(c)}</div>`
        : "";

    // The backdrop behind the head, fitted as a work's: the one chosen, else
    // its first film's; without one (or with None chosen), the plain back link.
    const backdrop = backdropOf(c, ids);
    const back = `<a class="back" href="#${lib.id}/collections">← ${poss(lib.name)} collections</a>`;
    return `<div class="cl-top${backdrop ? " has-banner" : ""}">${backdrop ? `<div class="cl-banner"><img src="${backdrop}" alt="">${back}</div>` : back}
  <div class="cl-head">${coverArt(c, "cl-head-art")}<div class="cl-head-text">
    <h1>${esc(c.name)}</h1>
    ${ids.length ? `<p class="cl-facts">${plural(ids.length, "film")}${span ? ` <span aria-hidden="true">·</span> <span class="media-meta">${span}</span>` : ""}${mins ? ` <span aria-hidden="true">·</span> <span class="media-meta">${runtime(mins)}</span>` : ""}</p>` : ""}
    ${c.summary ? `<p class="cl-summary">${esc(c.summary)}</p>` : ""}${viewerLine}${adminLine}${actions}<p class="cl-note" role="status">${note ? note : ""}</p></div></div></div>`;
  }
  function collectionMore(c) {
    const lib = libOf(c),
      onHome = rows.home.includes(c.id),
      onLib = (rows[c.library] || []).includes(c.id);
    return `<button class="sheet-secondary sheet-more" popovertarget="cl-more">${ic("more")}More</button>
  <div class="flyout more-menu" id="cl-more" popover aria-label="More for ${esc(c.name)}"><div class="menu-top"><h2 class="menu-head">${esc(c.name)}</h2><button type="button" class="menu-done" popovertarget="cl-more" popovertargetaction="hide">Done</button></div>
  <a href="#collection/${c.id}/edit">${ic("edit")}<span>Edit${c.kind === "smart" ? " the rule" : ""}<small>${c.from === "tool" ? `${c.tool ? toolName(c) : "The tool"} puts it back at its next run` : c.kind === "smart" ? "Its name and rule" : "Its name and summary"}</small></span></a>
  ${c.kind === "manual" && c.sort === "custom" ? `<button type="button" data-cl-order>${ic("grip")}<span>Change the order<small>${c.from === "tool" ? `${c.tool ? toolName(c) : "The tool"} puts it back at its next run` : "Drag, or move one at a time"}</small></span></button>` : ""}
  <hr><p class="menu-head">Show as a row on</p>
  <button type="button" role="menuitemcheckbox" aria-checked="${onHome}" data-cl-pin="home">${ic(onHome ? "check" : "home")}<span>Home<small>${onHome ? `Row ${rows.home.indexOf(c.id) + 1} of ${rows.home.length}, for everyone` : "For everyone, after My List"}</small></span></button>
  <button type="button" role="menuitemcheckbox" aria-checked="${onLib}" data-cl-pin="${esc(c.library)}">${ic(onLib ? "check" : "library")}<span>${poss(lib.name)} home<small>${onLib ? `Row ${rows[c.library].indexOf(c.id) + 1} of ${rows[c.library].length}` : "In Recommended"}</small></span></button>
  <hr><button type="button" data-cl-art>${ic("art")}<span>Choose artwork<small>Its poster and backdrop</small></span></button>
  <button type="button" data-cl-delete class="cl-danger">${ic("trash")}<span>Delete the collection<small>Not its films: they stay in ${esc(lib.name)}</small></span></button></div>`;
  }
  function collectionView(c) {
    const ids = allOf(c);
    const sortKey = new URLSearchParams(location.search).get("sort") || (c.kind === "smart" ? "rule" : c.sort);
    const sorted = [...ids];
    if (sortKey === "title") sorted.sort((a, b) => film(a)[1].localeCompare(film(b)[1]));
    if (sortKey === "released") sorted.sort((a, b) => yearOf(a) - yearOf(b));
    if (sortKey === "added") sorted.sort((a, b) => arrived(a) - arrived(b));
    const sortChoices = [
      c.kind === "smart" ? ["rule", "The rule’s order"] : [c.sort, sorts[c.sort]],
      ...Object.entries(sorts).filter(([k]) => k !== c.sort && k !== "custom"),
    ];
    let body;
    if (!ids.length && c.kind !== "smart") {
      body = emptyState(
        "collection",
        `Nothing in ${c.name} yet`,
        "To add a film, choose Add to a collection in More on its page, or on its card.",
        `<a href="#${c.library}/library">Browse ${esc(libOf(c).name)}</a>`,
      ); // only administrators reach an empty one
    } else if (!ids.length) {
      body =
        viewerRule(c) && couldHold(c)
          ? emptyState(
              "check",
              `You’ve watched everything in ${c.name}`,
              limited
                ? "It fills again as new films arrive."
                : "It fills again as new films arrive, or as you forget the old ones.",
              `<a href="#${c.library}">Browse ${esc(libOf(c).name)}</a>`,
            )
          : emptyState(
              "rule",
              "Nothing matches this rule yet",
              `It fills by itself as films that match arrive.${mock.admin ? " Or loosen the rule." : ""}`,
              mock.admin ? `<a href="#collection/${c.id}/edit">Edit the rule</a>` : "",
            );
    } else if (editingOrder === c.id && c.kind === "manual" && mock.admin) {
      body = `<div class="adm cl-order-head"><p>Drag a film, or use its arrows. Changes save as you go, and everyone sees the new order.</p><button type="button" class="btn primary" data-cl-order-done>Done</button></div>${orderList(
        c.items.filter(seen).map((id) => entryInfo(id)),
        { removable: true },
      )}`;
    } else {
      body = `<div class="tools cl-tools"><label>Sort <select data-cl-sort>${sortChoices.map(([k, l]) => `<option value="${k}"${k === sortKey ? " selected" : ""}>${l}</option>`).join("")}</select></label></div><div class="grid">${sorted.map((id) => entry(film(id))).join("")}</div>`;
    }
    return collectionHeader(c, ids, sorted) + body;
  }
  // Empty states use index.html's emptyState, with the icons this file adds.
  const baseEmpty = emptyState;
  emptyState = function (symbol, title, description, action = "", level = "h2") {
    if (!["rule", "check", "playlist"].includes(symbol)) return baseEmpty(symbol, title, description, action, level);
    return baseEmpty("collection", title, description, action, level).replace(
      /<path d="[^"]*"\/>/,
      `<path d="${P[symbol]}"/>`,
    );
  };
  extraPages.collection = {
    title: (parts) =>
      parts[1] === "new"
        ? "New collection"
        : `${byId(parts[1])?.name || "Nothing here"}${parts[2] === "edit" ? " · Edit" : ""}`,
    get active() {
      const [, id, x] = location.hash.slice(1).split("/");
      return id === "new" ? x || "library" : byId(id)?.library || "";
    },
    render(parts) {
      const [, id, sub] = parts;
      view.className = "library cl-page";
      if (id === "new" || sub === "edit") {
        if (!mock.admin) return nothingHere();
        const c = id === "new" ? null : byId(id);
        if (id !== "new" && !c) return nothingHere();
        return editor({
          what: "collection",
          item: c,
          library: id === "new" ? parts[2] || "library" : c.library,
          parts,
        });
      }
      const c = byId(id);
      // Nothing in it this profile may see: as if it didn't exist (limits never show).
      if (!c || (!allOf(c).length && !mock.admin && !(viewerRule(c) && couldHold(c)))) return nothingHere();
      if (clState === "loading") {
        view.innerHTML = skeletonPage();
        return;
      }
      view.innerHTML = outOfDate() + collectionView(c);
    },
  };

  /* ---------- Reordering a list (a playlist, a collection by hand) ---------- */
  function orderList(items, { removable = true } = {}) {
    const touch = matchMedia("(pointer:coarse)").matches;
    return `<ol class="ord" data-ord>${items
      .map(
        (
          it,
          i,
        ) => `<li class="ord-row${it.unavailable ? " off" : ""}" data-entry="${esc(it.id)}" draggable="${!isTV() && !touch}">
    <span class="ord-grip" aria-hidden="true">${ic("grip")}</span><span class="ord-n" aria-hidden="true">${i + 1}</span>
    <a class="ord-main" href="${it.play}" aria-label="Play ${esc(it.kind === "episode" ? it.line + ", " + it.title : it.title)}"><span class="ord-art${it.still ? " still" : ""}"><img src="${it.art}" alt=""></span>
      <span class="ord-text"><strong>${esc(it.title)}</strong><small>${esc(it.line)}${it.minutes ? ` · ${runtime(it.minutes)}` : ""}</small></span></a>
    <span class="ord-ctl"><button type="button" class="ord-btn" data-ord-move="-1" aria-label="Move ${esc(it.title)} up"${i === 0 ? ' aria-disabled="true"' : ""}>${ic("up")}</button><button type="button" class="ord-btn" data-ord-move="1" aria-label="Move ${esc(it.title)} down"${i === items.length - 1 ? ' aria-disabled="true"' : ""}>${ic("down")}</button>${removable ? `<button type="button" class="ord-btn" data-ord-remove aria-label="Remove ${esc(it.title)}">${ic("close")}</button>` : ""}</span>
    <button type="button" class="ord-btn ord-menu" data-ord-menu aria-expanded="false" aria-label="More for ${esc(it.title)}">${ic("more")}</button></li>`,
      )
      .join("")}</ol>`;
  }
  // The list being ordered: the playlist's or the collection's items.
  function orderTarget() {
    const [r, id] = location.hash.slice(1).split("/");
    if (r === "playlists") {
      const p = playlists.find((x) => x.id === id);
      return p && p.kind === "manual" ? { list: p.items, name: p.name, redraw: () => drawPlaylist(p) } : null;
    }
    if (r === "collection") {
      const c = byId(id);
      return c?.kind === "manual"
        ? {
            list: c.items,
            name: c.name,
            redraw: () => {
              view.innerHTML = collectionView(c);
            },
          }
        : null;
    }
    return null;
  }
  let undo = null;
  function afterChange(t, focusSel, text, undoFn) {
    undo = undoFn || null;
    note = text
      ? `${esc(text)}${undoFn ? ' <button type="button" class="link-button" data-cl-undo>Undo</button>' : ""}`
      : null;
    t.redraw();
    note = null;
    if (focusSel)
      (view.querySelector(focusSel) || view.querySelector(".cl-note button") || view.querySelector("h1"))?.focus();
  }
  document.addEventListener("click", (e) => {
    const t = e.target;
    // Phones: a row's ⋯ swaps in its Move and Remove; elsewhere puts them away.
    const om = t.closest("[data-ord-menu]");
    view.querySelectorAll(".ord-row.show-ctl").forEach((r) => {
      if (!r.contains(t)) {
        r.classList.remove("show-ctl");
        r.querySelector("[data-ord-menu]")?.setAttribute("aria-expanded", "false");
      }
    });
    if (om) {
      const r = om.closest(".ord-row");
      const open = r.classList.toggle("show-ctl");
      om.setAttribute("aria-expanded", String(open));
      if (open) r.querySelector(".ord-btn:not([aria-disabled=true]):not(.ord-menu)")?.focus();
      return;
    }
    const mv = t.closest("[data-ord-move]");

    if (mv) {
      if (mv.getAttribute("aria-disabled") === "true") return;
      const target = orderTarget();
      if (!target) return;
      const spec = mv.closest("[data-entry]").dataset.entry,
        by = Number(mv.dataset.ordMove),
        wasOpen = mv.closest(".ord-row").classList.contains("show-ctl");
      const i = target.list.indexOf(spec),
        j = i + by;
      if (i < 0 || j < 0 || j >= target.list.length) return;
      [target.list[i], target.list[j]] = [target.list[j], target.list[i]];
      afterChange(target, null);
      const row = view.querySelector(`[data-entry="${CSS.escape(spec)}"]`);
      if (wasOpen) row?.classList.add("show-ctl");

      const again = row?.querySelector(`[data-ord-move="${by}"]`);
      (again?.getAttribute("aria-disabled") === "true"
        ? row.querySelector(`[data-ord-move="${-by}"]`)
        : again
      )?.focus();
      say(`Moved to ${j + 1} of ${target.list.length}.`);
      return;
    }
    const rm = t.closest("[data-ord-remove]");
    if (rm) {
      const target = orderTarget();
      if (!target) return;
      const spec = rm.closest("[data-entry]").dataset.entry,
        i = target.list.indexOf(spec);
      if (i < 0) return;
      target.list.splice(i, 1);
      const next = target.list[i] || target.list[i - 1];
      afterChange(
        target,
        next ? `[data-entry="${CSS.escape(next)}"] .ord-main` : null,
        `Removed ${entryInfo(spec)?.title || "it"}.`,
        () => target.list.splice(i, 0, spec),
      );
      if (!next) view.querySelector(".cl-note button")?.focus();
      return;
    }
    if (t.closest("[data-cl-undo]")) {
      const u = undo;
      undo = null;
      const target = orderTarget();
      if (u) u();
      if (target) afterChange(target, "h1");
      else route();
      say("Undone.");
      return;
    }
    if (t.closest("[data-cl-order]")) {
      document.getElementById("cl-more")?.hidePopover();
      editingOrder = location.hash.slice(1).split("/")[1];
      route();
      view.querySelector("[data-cl-order-done]")?.focus();
      return;
    }
    if (t.closest("[data-cl-order-done]")) {
      editingOrder = null;
      route();
      view.querySelector(".sheet-more")?.focus();
      say("Done. The new order is saved.");
      return;
    }
    if (t.closest("[data-cl-retry]")) {
      const u = new URL(location.href);
      u.searchParams.delete("cl");
      location.replace(u);
      return;
    }
    const pin = t.closest("[data-cl-pin]");
    if (pin) {
      const c = byId(location.hash.slice(1).split("/")[1]);
      const where = pin.dataset.clPin;
      rows[where] ||= [];
      const on = rows[where].includes(c.id);
      if (on) rows[where] = rows[where].filter((x) => x !== c.id);
      else rows[where].push(c.id);
      const place = where === "home" ? "Home" : `${poss(libOf(c).name, false)} home`;
      document.getElementById("cl-more")?.hidePopover();
      afterChange(
        {
          redraw: () => {
            view.innerHTML = collectionView(c);
          },
        },
        ".sheet-more",
        on
          ? `Taken off ${place}.`
          : `On ${place}, as its last row. Arrange the rows from ${where === "home" ? "Home’s foot" : "Recommended"}.`,
        () => {
          if (on) rows[where].push(c.id);
          else rows[where] = rows[where].filter((x) => x !== c.id);
        },
      );
      return;
    }
    if (t.closest("[data-cl-delete]")) {
      const c = byId(location.hash.slice(1).split("/")[1]);
      document.getElementById("cl-more")?.hidePopover();
      const placed = ["home", c.library]
        .filter((w) => (rows[w] || []).includes(c.id))
        .map((w) => (w === "home" ? "Home" : `${poss(libOf(c).name, false)} home`));
      return A.askFirst({
        title: `Delete ${esc(c.name)}?`,
        confirm: "Delete the collection",
        body: `<p>The collection goes for everyone${placed.length ? `, and its row on ${placed.join(" and ")}` : ""}. Its ${plural(allOf(c).length, "film")} stay in ${esc(libOf(c).name)}.</p>${c.builtIn ? "<p>It’s one of the four Bosh starts with: New collection can make it again.</p>" : "<p>This can’t be undone.</p>"}`,
        onConfirm: () => {
          const lib = c.library;
          collections.splice(collections.indexOf(c), 1);
          for (const k in rows) rows[k] = rows[k].filter((x) => x !== c.id);
          location.hash = `#${lib}/collections`;
          setTimeout(() => say(`Deleted ${c.name}.`), 100);
        },
      });
    }
    if (t.closest("[data-cl-art]")) {
      document.getElementById("cl-more")?.hidePopover();
      const c = byId(location.hash.slice(1).split("/")[1]);
      if (c) openArt(c);
    }
  });
  document.addEventListener("change", (e) => {
    const s = e.target.closest("[data-cl-sort]");
    if (!s) return;
    const u = new URL(location.href);
    u.searchParams.set("sort", s.value);
    history.replaceState(null, "", u);
    route();
    view.querySelector("[data-cl-sort]")?.focus();
  });
  // Dragging a row (desk): dropped on another row, it takes that row's place.
  let dragged = null;
  document.addEventListener("dragstart", (e) => {
    const r = e.target.closest?.(".ord-row");
    if (!r) return;
    dragged = r.dataset.entry;
    r.classList.add("dragging");
    e.dataTransfer.effectAllowed = "move";
  });
  document.addEventListener("dragover", (e) => {
    if (dragged && e.target.closest?.(".ord-row")) {
      e.preventDefault();
      view.querySelectorAll(".ord-row.over").forEach((r) => r.classList.remove("over"));
      e.target.closest(".ord-row").classList.add("over");
    }
  });
  document.addEventListener("dragend", () => {
    dragged = null;
    view.querySelectorAll(".ord-row.dragging,.ord-row.over").forEach((r) => r.classList.remove("dragging", "over"));
  });
  document.addEventListener("drop", (e) => {
    const r = e.target.closest?.(".ord-row");
    if (!dragged || !r) return;
    e.preventDefault();
    const target = orderTarget();
    if (!target) return;
    const from = target.list.indexOf(dragged),
      to = target.list.indexOf(r.dataset.entry);
    if (from < 0 || to < 0) return;
    target.list.splice(to, 0, target.list.splice(from, 1)[0]);
    const spec = dragged;
    dragged = null;
    afterChange(target, `[data-entry="${CSS.escape(spec)}"] .ord-main`);
    say(`Moved to ${to + 1} of ${target.list.length}.`);
  });

  /* ---------- Playlists ---------- */
  function playlistsPage() {
    view.className = "library cl-page";
    const head = `<div class="library-head"><div class="library-name">${ic("playlist", "")}<h1>Playlists</h1></div>${playlists.length && !isTV() ? `<a class="pl-new btn secondary" href="#playlists/new">${ic("plus", "adm-icon")}New playlist</a>` : ""}</div>`;
    if (clState === "loading") {
      view.innerHTML =
        head +
        `<div aria-hidden="true">${'<div class="cl-skel-plrow"><span class="cl-skel square"></span><span class="cl-skel line w40"></span></div>'.repeat(4)}</div><p class="sr-only" role="status">Loading playlists…</p>`;
      return;
    }
    if (!playlists.length) {
      view.innerHTML =
        head +
        emptyState(
          "playlist",
          "No playlists yet",
          "A playlist is yours alone: films and episodes in the order you choose, to play one after another. Add a title from More on its page, or start one here.",
          isTV() ? "" : '<a href="#playlists/new">New playlist</a>',
        );
      return;
    }
    view.innerHTML = head + `<div class="pl-list adm">${playlists.map(playlistRow).join("")}</div>`;
  }
  function drawPlaylist(p) {
    const items = plItems(p),
      infos = items.map(entryInfo);
    const mins = infos.reduce((t, i) => t + i.minutes, 0);
    const owner = "Your playlist";

    const more = isTV()
      ? ""
      : `<button class="sheet-secondary sheet-more" popovertarget="pl-more">${ic("more")}More</button>
    <div class="flyout more-menu" id="pl-more" popover aria-label="More for ${esc(p.name)}"><div class="menu-top"><h2 class="menu-head">${esc(p.name)}</h2><button type="button" class="menu-done" popovertarget="pl-more" popovertargetaction="hide">Done</button></div>
    <a href="#playlists/${p.id}/edit">${ic("edit")}<span>${p.kind === "smart" ? "Edit the rule<small>Its name and rule</small>" : "Rename<small>Its name</small>"}</span></a>
    ${p.kind === "manual" ? `<button type="button" data-pl-tosmart>${ic("rule")}<span>Make it update itself<small>A rule picks what’s in it, in place of the titles you chose</small></span></button>` : ""}
    <hr><button type="button" data-pl-delete class="cl-danger">${ic("trash")}<span>Delete the playlist<small>Not what’s in it</small></span></button></div>`;
    const rule =
      p.kind === "smart"
        ? `<div class="cl-source">${ic("rule")}<div class="cl-source-body"><span class="cl-source-name">Updates itself</span>${ruleHtml(p.rule)}</div></div>`
        : "";
    const actions = items.length
      ? `<div class="cl-actions"><a class="action cl-play" href="${infos[0].play}${p.kind === "manual" && infos.every((i) => i.kind === "film") ? `/pl-${p.id}` : ""}">${ic("play")}Play</a>${items.length > 1 ? `<a class="sheet-secondary cl-shuffle" href="${infos[Math.min(2, infos.length - 1)].play}">${ic("shuffle")}Shuffle</a>` : ""}${more}</div>`
      : `<div class="cl-actions">${more}</div>`;
    const body = !items.length
      ? p.kind === "smart"
        ? emptyState(
            "rule",
            "Nothing matches right now",
            "It fills by itself as titles that match its rule arrive, or as you watch what it leaves out.",
            `<a href="#playlists/${p.id}/edit">Edit the rule</a>`,
          )
        : emptyState(
            "playlist",
            `Nothing in ${p.name} yet`,
            "To add a film or an episode, choose Add to a playlist in More on its page, or on its card.",
          )
      : p.kind === "smart"
        ? `<ol class="ord fixed">${infos.map((it, i) => `<li class="ord-row"><span class="ord-n" aria-hidden="true">${i + 1}</span><a class="ord-main" href="${it.play}" aria-label="Play ${esc(it.title)}"><span class="ord-art${it.still ? " still" : ""}"><img src="${it.art}" alt=""></span><span class="ord-text"><strong>${esc(it.title)}</strong><small>${esc(it.line)} · ${runtime(it.minutes)}</small></span></a></li>`).join("")}</ol>`
        : orderList(infos);
    view.innerHTML = `${outOfDate()}<a class="back" href="#playlists">← Playlists</a>
  <div class="cl-head pl-head">${mosaic(items, "cl-head-art", p.name, p.id)}<div class="cl-head-text"><h1>${esc(p.name)}</h1>
  <p class="cl-facts">${owner} <span aria-hidden="true">·</span> ${plural(items.length, kindsOf(items))}${mins ? ` <span aria-hidden="true">·</span> <span class="media-meta">${runtime(mins)}</span>` : ""}</p>${rule}${actions}<p class="cl-note" role="status">${note || ""}</p></div></div>${body}`;
  }
  extraPages.playlists = {
    title: (parts) =>
      parts[1] === "new"
        ? "New playlist"
        : parts[1]
          ? playlists.find((p) => p.id === parts[1])?.name || "Nothing here"
          : "Playlists",
    active: "playlists",
    render(parts) {
      const [, id, sub] = parts;
      if (!id) return playlistsPage();
      view.className = "library cl-page";
      if (id === "new") return editor({ what: "playlist", item: null, parts });
      const p = playlists.find((x) => x.id === id);
      if (!p) return nothingHere();
      if (sub === "edit") return editor({ what: "playlist", item: p, parts });
      if (clState === "loading") {
        view.innerHTML = skeletonPage(true);
        return;
      }
      drawPlaylist(p);
    },
  };
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (t.closest("[data-pl-delete]")) {
      const p = playlists.find((x) => x.id === location.hash.split("/")[1]);
      document.getElementById("pl-more")?.hidePopover();
      return A.askFirst({
        title: `Delete ${esc(p.name)}?`,
        confirm: "Delete the playlist",
        body: `<p>The playlist goes; what was in it stays in your libraries. This can’t be undone.</p>`,
        onConfirm: () => {
          playlists.splice(playlists.indexOf(p), 1);
          location.hash = "#playlists";
          setTimeout(() => say(`Deleted ${p.name}.`), 100);
        },
      });
    }
    if (t.closest("[data-pl-tosmart]")) {
      const id = location.hash.split("/")[1];
      location.hash = `#playlists/${id}/edit/rule`;
    }
  });

  /* ---------- The editor: a collection's or a playlist's name, and its rule ---------- */
  let draft = null;
  const blankRule = (list) => ({ list, where: R("all", [C("genre", "is", [])]), sort: "added", limit: 0 });
  function evaluate(rule, as) {
    // The server evaluates it for the profile looking; here, roughly, over films.
    if (rule.list !== "movies") return [];
    const test = (n, f) =>
      n.items
        ? n.items.length
          ? n.match === "all"
            ? n.items.every((x) => test(x, f))
            : n.items.some((x) => test(x, f))
          : true
        : cond(n, f);
    const cond = (c, f) => {
      const v = c.value,
        neg = ["not", "out", "lacks", "notLast"].includes(c.op);
      let r = true;
      if (c.field === "genre") r = !(v || []).length || v.includes(f[3]);
      else if (c.field === "year")
        r =
          c.op === "least"
            ? f[2] >= v
            : c.op === "most"
              ? f[2] <= v
              : c.op === "between"
                ? f[2] >= v?.[0] && f[2] <= v?.[1]
                : f[2] === Number(v);
      else if (c.field === "rating") r = !(v || []).length || v.includes(creditsOf(f[0]).rating);
      else if (c.field === "decade") r = !v || `${Math.floor(f[2] / 10) * 10}s` === v;
      else if (c.field === "released")
        r = ["last", "notLast"].includes(c.op) ? f[2] >= 2027 - (v?.[1] === "years" ? v[0] : 1) : true;
      else if (c.field === "audience") r = audience(f[0]) >= (Number(v) || 0);
      else if (c.field === "resolution") r = !v || formats[f[0]]?.[1] === v;
      else if (c.field === "director" || c.field === "actor")
        r =
          !(v || []).length ||
          (v || []).some(
            (n) => (creditsOf(f[0]).director || "").includes(n) || (creditsOf(f[0]).cast || []).some((x) => x[0] === n),
          );
      else if (c.field === "watch") {
        const s = as === "kids" ? "Unwatched" : watchState(f[0]);
        r = c.value === "watched" ? s === "Watched" : c.value === "in progress" ? s === "In progress" : s !== "Watched";
        return c.op === "not" ? !r : r;
      } else if (c.field === "title") r = !v || f[1].toLowerCase().includes(String(v).toLowerCase());
      return neg && c.field !== "watch" && c.field !== "released" ? !r : r;
    };
    const pool =
      as === "kids"
        ? films.filter((f) => (accessibleLibraries.find((l) => l.id === "kids-movies")?.items || []).includes(f))
        : films;
    let out = pool.filter((f) => test(rule.where, f)).map((f) => f[0]);
    if (rule.limit) out = out.slice(0, rule.limit);
    return out;
  }
  // Conditions with nothing chosen yet: left out of the preview, named on their row when saving.
  function incomplete(where) {
    const out = [];
    const walk = (g, path) =>
      g.items.forEach((n, i) => {
        const at = [...path, i].join(".");
        if (n.items) return walk(n, [...path, i]);
        const [, label, type] = fieldDef(n.field);
        if ((type === "tag" || type === "person") && !n.value?.length)
          out.push({
            at,
            label,
            msg: `Choose ${type === "person" ? "a person" : `a ${label.toLowerCase()}`}, or remove this condition.`,
          });
        else if (["text", "number", "score"].includes(type) && (n.value === "" || n.value == null))
          out.push({ at, label, msg: `Fill in ${label.toLowerCase()}, or remove this condition.` });
      });
    walk(where, []);
    return out;
  }
  function editor({ what, item, library, parts }) {
    const isNew = !item;
    const wantRule = parts.includes("rule");
    const lib = library ? accessibleLibraries.find((l) => l.id === library) || accessibleLibraries[0] : null;
    if (!draft || draft.key !== location.hash) {
      draft = {
        key: location.hash,
        name: item?.name || "",
        summary: item?.summary || "",
        smart: wantRule || item?.kind === "smart" || false,
        rule: JSON.parse(JSON.stringify(item?.rule || blankRule(lib?.id === "shows" ? "shows" : "movies"))),
        home: item ? rows.home.includes(item.id) : false,
        libHome: item ? (rows[item.library] || []).includes(item.id) : false,
        as: me.id,
        errors: {},
        saveError: "",
        poster: item?.poster || "",
        backdrop: item?.backdrop || "",
      };
      if (flagged(parts, "check")) {
        // the server's check, failed: a name it can't find
        draft.rule.where.items.push(C("director", "is", ["Chris Nolan"]));
        serverCheck(draft, lib?.name || "your libraries");
      }
    }
    drawEditor({ what, item, lib, isNew });
  }
  // The editor's cover: what it shows now, and Choose artwork, whose choice
  // is saved with the rest of the editor.
  function coverField(d, item) {
    const shown = {
      ...(item || { id: "new", name: d.name, items: [], kind: "manual" }),
      poster: d.poster || undefined,
    };
    const empty = !d.poster && !(item && allOf(item).length);
    const words = d.poster
      ? "A chosen poster"
      : empty
        ? "An empty cover until it holds films; then one made from its first"
        : "A cover made from its first films";
    const back = d.backdrop === "none" ? "no backdrop" : d.backdrop ? "a chosen backdrop" : "its first film’s backdrop";
    return `<div class="field cl-ed-cover"><span class="cl-ed-label" id="cl-cover-l">Artwork</span><div class="cl-ed-cover-row">${coverArt(shown, "cl-ed-art")}<div><p id="cl-cover-d">${words}, with ${back}.</p><button type="button" class="btn secondary" data-cl-art-ed aria-describedby="cl-cover-l cl-cover-d">${ic("art", "adm-icon")}Choose artwork</button></div></div></div>`;
  }
  function drawEditor({ what, item, lib, isNew }) {
    const d = draft;
    if (d.errors.server) serverCheck(d, lib?.name || "your libraries");
    const label = what === "collection" ? "collection" : "playlist";
    const title = isNew
      ? `New ${label}${lib && what === "collection" ? ` in ${esc(lib.name)}` : ""}`
      : `Edit ${esc(item.name)}`;
    const kindChoice = `<fieldset class="seg cl-kind"><legend>What’s in it</legend><div class="seg-track">
      <label><input type="radio" name="cl-kind" value="manual"${d.smart ? "" : " checked"}><span>Titles you choose</span></label>
      <label><input type="radio" name="cl-kind" value="smart"${d.smart ? " checked" : ""}><span>Whatever a rule finds</span></label></div></fieldset>
      <p class="hint cl-kind-hint">${d.smart ? `A rule keeps it up to date: titles join and leave as ${what === "collection" ? "the library" : "your libraries"} change${what === "collection" ? ", and anything about the person looking is worked out for each person" : ""}.` : isNew ? `Starts empty: add titles from More on their page${what === "collection" ? "" : " or card"}.` : `${plural(item.items?.length || 0, "title")}, in the order you set.`}</p>`;
    const pins =
      what === "collection"
        ? `<fieldset class="choice cl-pins"><legend>Show it as a row on</legend>
      <label><input type="checkbox" data-d="home"${d.home ? " checked" : ""}><span>Home<small>For everyone, after My List, in the order set from Home’s foot</small></span></label>
      <label><input type="checkbox" data-d="libHome"${d.libHome ? " checked" : ""}><span>${poss(lib.name)} home<small>In Recommended, in the order set there</small></span></label></fieldset>`
        : "";
    const fields = `<div class="field"><label for="cl-name">Name</label><input id="cl-name" data-d="name" value="${esc(d.name)}" maxlength="100" autocomplete="off"${d.errors.name ? ' aria-invalid="true" aria-describedby="cl-name-err"' : ""}>${d.errors.name ? `<p class="field-error" id="cl-name-err">${A.svg("alert")}Give the ${label} a name.</p>` : ""}</div>
    ${what === "collection" ? `<div class="field"><label for="cl-sum">Summary <span class="optional">(optional)</span></label><textarea id="cl-sum" data-d="summary" rows="2" maxlength="500">${esc(d.summary)}</textarea></div>` : ""}
    ${what === "collection" ? coverField(d, item) : ""}`;
    const count = d.smart ? evaluate(d.rule, d.as) : [];
    const listWord = LISTS[d.rule.list][1];
    const waiting = d.smart ? incomplete(d.rule.where) : [];
    const waitNote = waiting.length
      ? `<p class="cl-prev-wait">So far: ${[...new Set(waiting.map((x) => x.label))].join(" and ")} ${waiting.length === 1 ? "is" : "are"} left out until chosen.</p>`
      : "";
    const preview = d.smart
      ? `<aside class="cl-preview" aria-labelledby="cl-prev-h">
      <h2 id="cl-prev-h">Preview</h2>
      <p class="cl-count" aria-live="polite"><b>${count.length}</b> ${count.length === 1 ? listWord : listWord + "s"}${usesViewer(d.rule.where) ? ` for ${esc(sampleProfiles[d.as]?.name || me.name)}` : ""}</p>
      ${
        usesViewer(d.rule.where)
          ? `<p class="cl-viewer-note">${ic("person", "cl-icon tiny")}Part of the rule is about the person looking, so each person sees their own.</p>${
              what === "collection" && mock.admin
                ? `<div class="field cl-as"><label for="cl-as">See it as</label><select id="cl-as" data-d="as">${Object.values(
                    sampleProfiles,
                  )
                    .map((p) => `<option value="${p.id}"${p.id === d.as ? " selected" : ""}>${esc(p.name)}</option>`)
                    .join("")}</select></div>`
                : ""
            }`
          : ""
      }
      ${waitNote}<div class="cl-words">${ruleHtml(d.rule)}</div>
      <div class="cl-prev-art" aria-hidden="true">${count
        .slice(0, 8)
        .map((id) => `<img src="${id}.jpg" alt="">`)
        .join("")}</div>
      ${count.length > 8 ? `<p class="cl-prev-more">and ${count.length - 8} more</p>` : ""}</aside>`
      : "";
    const builder = d.smart
      ? `<section class="cl-rule" aria-labelledby="cl-rule-h"><h2 id="cl-rule-h">The rule</h2>
      <details class="cl-rule-sum"><summary><b>${count.length}</b> ${count.length === 1 ? listWord : listWord + "s"}${waiting.length ? " so far" : ""} <span>· the rule in words</span></summary><div class="cl-words">${ruleHtml(d.rule)}</div>${waitNote}</details>
      <div class="row cl-rule-top"><div class="field"><label for="cl-list">It lists</label><select id="cl-list" data-d="list">${Object.entries(
        LISTS,
      )
        .filter(([k]) => what === "playlist" || (lib?.id === "shows" ? k !== "movies" : k === "movies"))
        .map(([k, [l]]) => `<option value="${k}"${k === d.rule.list ? " selected" : ""}>${l}</option>`)
        .join("")}</select></div></div>
      ${
        d.errors.server
          ? `<div class="notice problem" role="alert">${A.svg("alert")}<div><p><strong>Bosh couldn’t save the rule.</strong> No director named “Chris Nolan” is in ${esc(lib?.name || "your libraries")}: <a href="#c-${d.errors.server}-f" data-cl-goto="c-${d.errors.server}-f">Director, condition ${d.errors.server
              .split(".")
              .map((n) => Number(n) + 1)
              .join(
                ".",
              )}</a>.</p><button type="button" class="btn secondary" data-cl-fix>Use Christopher Nolan</button></div></div>`
          : ""
      }
      ${group(d.rule.where, [], 0)}
      <div class="row cl-rule-foot"><div class="field grow"><label for="cl-sort">In order of</label><select id="cl-sort" data-d="sort">${SORTS.filter(
        (s) => s[0] !== "custom",
      )
        .map(([k, l]) => `<option value="${k}"${k === d.rule.sort ? " selected" : ""}>${l}</option>`)
        .join("")}</select></div>
        <div class="cl-limit"><label class="switch"><input type="checkbox" data-d="limitOn"${d.rule.limit ? " checked" : ""}><span class="track"></span>Only the first</label>${d.rule.limit ? `<div class="field cl-limit-n"><label class="adm-sr" for="cl-limit">How many</label><input id="cl-limit" type="number" inputmode="numeric" min="1" max="1000" data-d="limit" value="${d.rule.limit}"><span>${listWord}s</span></div>` : ""}</div></div>
    </section>`
      : "";
    view.innerHTML = `<a class="back" href="${isNew ? (what === "collection" ? `#${lib.id}/collections` : "#playlists") : what === "collection" ? `#collection/${item.id}` : `#playlists/${item.id}`}">← ${isNew ? (what === "collection" ? `${poss(lib.name)} collections` : "Playlists") : esc(item.name)}</a>
  <form class="adm cl-editor${d.smart ? " has-preview" : ""}" novalidate data-what="${what}">
    <div class="cl-ed-main"><h1>${title}</h1>
    ${fields}${kindChoice}${builder}${pins}
    ${d.saveError ? `<div class="notice problem" role="alert">${A.svg("alert")}<p>${esc(d.saveError)}</p></div>` : ""}
    <div class="cl-ed-foot"><button type="submit" class="btn primary">${isNew ? `Make the ${label}` : "Save"}</button><a class="btn quiet" href="${isNew ? (what === "collection" ? `#${lib.id}/collections` : "#playlists") : what === "collection" ? `#collection/${item.id}` : `#playlists/${item.id}`}">Cancel</a>${d.smart ? `<span class="cl-ed-count" aria-hidden="true"><b>${count.length}</b> ${count.length === 1 ? listWord : listWord + "s"}</span>` : ""}</div></div>
    ${preview}
  </form>`;
  }
  // A group of conditions: all or any, each joined by its word, nestable.
  function group(g, path, depth) {
    const at = path.join(".");
    const word = g.match === "all" ? "and" : "or";
    const head =
      depth === 0
        ? `<div class="cl-match"><span>Titles that match</span>${matchSeg(g, at)}<span>of these</span></div>`
        : `<div class="cl-match"><span>Match</span>${matchSeg(g, at)}<span>of these</span><button type="button" class="icon-btn cl-x" data-g-remove="${at}" aria-label="Remove this group">${ic("close", "adm-icon")}</button></div>`;
    const body = g.items
      .map(
        (n, i) =>
          `<li class="cl-item${n.items ? " is-group" : ""}">${i ? `<span class="cl-join" aria-hidden="true">${word}</span>` : ""}${n.items ? group(n, [...path, i], depth + 1) : condRow(n, [...path, i])}</li>`,
      )
      .join("");
    return `<div class="cl-group depth-${Math.min(depth, 3)}" role="group" aria-label="${depth ? "A group: " : ""}${g.match === "all" ? "All" : "Any"} of these">${head}<ol class="cl-items">${body}</ol>
    <div class="cl-adds"><button type="button" class="btn quiet" data-g-add="${at}">${ic("plus", "adm-icon")}Add a condition</button>${depth < 3 ? `<button type="button" class="btn quiet" data-g-addgroup="${at}">${ic("plus", "adm-icon")}Add a group</button>` : ""}</div></div>`;
  }
  function matchSeg(g, at) {
    return `<span class="seg-track cl-seg" role="radiogroup" aria-label="Match">${["all", "any"].map((m) => `<label><input type="radio" name="m-${at || "top"}" value="${m}" data-g-match="${at}"${g.match === m ? " checked" : ""}><span>${m === "all" ? "All" : "Any"}</span></label>`).join("")}</span>`;
  }
  function condRow(c, path) {
    const at = path.join("."),
      f = fieldDef(c.field),
      [key, label, type, opts] = f;
    const id = `c-${at.replace(/\./g, "-")}`;
    const viewer = viewerFields.has(key);
    const err = draft.errors[at];
    const fieldSel = `<select id="${id}-f" data-c="field" data-at="${at}" aria-label="Field">${FIELDS.map(
      ([g, list]) =>
        `<optgroup label="${g}">${list
          .filter((x) => (x[4] !== "admin" || mock.admin) && (x[4] !== "shows" || draft.rule.list === "shows"))
          .map(([k, l]) => `<option value="${k}"${k === key ? " selected" : ""}>${l}</option>`)
          .join("")}</optgroup>`,
    ).join("")}</select>`;
    const opSel = `<select data-c="op" data-at="${at}" aria-label="How it compares">${OPS[type].map(([k, l]) => `<option value="${k}"${k === c.op ? " selected" : ""}>${l}</option>`).join("")}</select>`;
    let value = "";
    if (type === "tag" || type === "person") {
      const chosen = c.value || [];
      const list =
        opts ||
        (type === "person"
          ? ["Christopher Nolan", "Matt Damon", "Anne Hathaway", "Zendaya"]
          : [
              ...new Set(
                visible()
                  .filter((x) => x.id !== location.hash.split("/")[1])
                  .map((x) => `${x.name} (${libOf(x).name})`),
              ),
            ]);
      value = `<div class="cl-tags${err ? " bad" : ""}">${chosen.map((v) => `<span class="cl-tag">${esc(v)}<button type="button" data-tag-remove="${esc(v)}" data-at="${at}" aria-label="Remove ${esc(v)}">${ic("close", "cl-icon tiny")}</button></span>`).join("")}
      <input list="${id}-l" data-c="tag" data-at="${at}" placeholder="${chosen.length ? "or…" : type === "person" ? "A name" : "Choose"}" aria-label="${esc(label)}${chosen.length ? ", add another" : ""}"${err ? ` aria-invalid="true" aria-describedby="${id}-err"` : ""}><datalist id="${id}-l">${list
        .filter((x) => !chosen.includes(x))
        .map((x) => `<option value="${esc(x)}">`)
        .join("")}</datalist></div>`;
    } else if (type === "choice" || type === "watch") {
      value = `<select data-c="value" data-at="${at}" aria-label="${esc(label)}">${opts.map((o) => `<option${o === c.value ? " selected" : ""}>${o}</option>`).join("")}</select>`;
    } else if (type === "date" && ["last", "notLast"].includes(c.op)) {
      const [n, unit] = c.value || [30, "days"];
      value = `<span class="cl-pair"><input type="number" min="1" inputmode="numeric" data-c="n" data-at="${at}" value="${n}" aria-label="How many"><select data-c="unit" data-at="${at}" aria-label="Of what">${["days", "weeks", "months", "years"].map((u) => `<option${u === unit ? " selected" : ""}>${u}</option>`).join("")}</select></span>`;
    } else if (type === "date") {
      value = `<input type="date" data-c="value" data-at="${at}" value="${esc(c.value || "")}" aria-label="Date">`;
    } else if (type === "mylist") {
      value = "";
    } else if ((type === "number" || type === "minutes") && c.op === "between") {
      const [a, b] = c.value || ["", ""];
      value = `<span class="cl-pair"><input type="number" data-c="a" data-at="${at}" value="${a}" aria-label="From"><span>and</span><input type="number" data-c="b" data-at="${at}" value="${b}" aria-label="To"></span>`;
    } else {
      value = `<input ${type === "text" ? 'type="text"' : `type="number" inputmode="decimal"${type === "score" ? ' min="0" max="10" step="0.5"' : ""}`} data-c="value" data-at="${at}" value="${esc(c.value ?? "")}" aria-label="${esc(label)}"${err ? ` aria-invalid="true" aria-describedby="${id}-err"` : ""}>${type === "score" ? '<span class="cl-unit">of 10</span>' : type === "minutes" ? '<span class="cl-unit">min</span>' : ""}`;
    }
    return `<div class="cl-cond${viewer ? " viewer" : ""}">
    <div class="cl-cond-fields"><span class="cl-f">${fieldSel}</span><span class="cl-op">${opSel}</span>${value ? `<span class="cl-v">${value}</span>` : ""}</div>
    <button type="button" class="icon-btn cl-x" data-c-remove="${at}" aria-label="Remove: ${esc(condWords(c))}">${ic("close", "adm-icon")}</button>
    ${viewer ? `<p class="cl-cond-note">${ic("person", "cl-icon tiny")}For whoever is looking: each person sees their own.</p>` : ""}
    ${err ? `<p class="field-error" id="${id}-err">${A.svg("alert")}${esc(err)}</p>` : ""}</div>`;
  }
  // Errors are kept by a row's place, so a change to the rule's shape clears them (Save checks again).
  const clearRowErrors = () => {
    for (const k of Object.keys(draft.errors)) if (/^\d/.test(k)) delete draft.errors[k];
  };
  // The server's check, in the mockup: a director it can't find ("Chris Nolan"),
  // wherever that condition now is. Run on opening /check, on each draw while
  // its notice shows, and on Save.
  function serverCheck(d, libName) {
    let found = null;
    const walk = (g, path) =>
      g.items.forEach((n, i) => {
        if (found) return;
        const p = [...path, i];
        if (n.items) return walk(n, p);
        if (n.field === "director" && (n.value || []).includes("Chris Nolan")) found = p.join(".");
      });
    walk(d.rule.where, []);
    if (d.errors.server && d.errors.server !== found) delete d.errors[d.errors.server];
    d.errors.server = found || false;
    if (found) d.errors[found] = `No director named “Chris Nolan” is in ${libName}.`;
    return Boolean(found);
  }
  const nodeAt = (at) =>
    at === "" ? draft.rule.where : at.split(".").reduce((n, i) => n.items[Number(i)], draft.rule.where);
  const parentOf = (at) => {
    const p = at.split(".");
    const i = Number(p.pop());
    return [nodeAt(p.join(".")), i];
  };
  const redrawEditor = (focus) => {
    const [r, id] = location.hash.slice(1).split("/");
    const what = r === "collection" ? "collection" : "playlist";
    const item =
      what === "collection"
        ? id === "new"
          ? null
          : byId(id)
        : id === "new"
          ? null
          : playlists.find((p) => p.id === id);
    const libId =
      what === "collection" ? (id === "new" ? location.hash.split("/")[2] || "library" : item.library) : null;
    const y = scrollY;
    drawEditor({ what, item, lib: libId ? accessibleLibraries.find((l) => l.id === libId) : null, isNew: !item });
    scrollTo(0, y);
    if (focus) view.querySelector(focus)?.focus();
  };
  const defaultFor = (key) => {
    const [, , type, opts] = fieldDef(key);
    return type === "tag" || type === "person"
      ? []
      : type === "choice" || type === "watch"
        ? opts[0]
        : type === "date"
          ? [30, "days"]
          : type === "score"
            ? 7
            : "";
  };
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (!t.closest(".cl-editor")) return;
    const add = t.closest("[data-g-add]");
    if (add) {
      const g = nodeAt(add.dataset.gAdd);
      clearRowErrors();
      g.items.push(C("genre", "is", []));
      const at = [add.dataset.gAdd, g.items.length - 1].filter((x) => x !== "").join(".");
      redrawEditor(`#c-${at.replace(/\./g, "-")}-f`);
      say("Condition added.");
      return;
    }
    const addg = t.closest("[data-g-addgroup]");
    if (addg) {
      const g = nodeAt(addg.dataset.gAddgroup);
      clearRowErrors();
      g.items.push(R(g.match === "all" ? "any" : "all", [C("genre", "is", []), C("genre", "is", [])]));
      const at = [addg.dataset.gAddgroup, g.items.length - 1, 0].filter((x) => x !== "").join(".");
      redrawEditor(`#c-${at.replace(/\./g, "-")}-f`);
      say("Group added, with two conditions.");
      return;
    }
    const rmc = t.closest("[data-c-remove], [data-g-remove]");
    if (rmc) {
      const at = rmc.dataset.cRemove ?? rmc.dataset.gRemove;
      const [p, i] = parentOf(at);
      p.items.splice(i, 1);
      clearRowErrors();
      redrawEditor(".cl-rule h2");
      say("Removed.");
      return;
    }
    const tr = t.closest("[data-tag-remove]");
    if (tr) {
      const c = nodeAt(tr.dataset.at);
      c.value = c.value.filter((v) => v !== tr.dataset.tagRemove);
      redrawEditor(`[data-c="tag"][data-at="${tr.dataset.at}"]`);
      return;
    }
    const go = t.closest("[data-cl-goto]");
    if (go) {
      e.preventDefault();
      const el = document.getElementById(go.dataset.clGoto);
      el?.scrollIntoView({ block: "center" });
      el?.focus();
      return;
    }
    if (t.closest("[data-cl-fix]")) {
      const c = draft.errors.server && nodeAt(draft.errors.server);
      if (c?.field === "director") c.value = c.value.map((v) => (v === "Chris Nolan" ? "Christopher Nolan" : v));
      redrawEditor(".cl-rule h2");
      say(draft.errors.server ? "That didn’t change it." : "Christopher Nolan it is.");
    }
  });
  document.addEventListener("change", (e) => {
    const t = e.target;
    if (!t.closest?.(".cl-editor")) return;
    const d = draft;
    if (t.name === "cl-kind") {
      d.smart = t.value === "smart";
      redrawEditor(`[name=cl-kind][value=${t.value}]`);
      return;
    }
    if (t.dataset.gMatch !== undefined) {
      nodeAt(t.dataset.gMatch).match = t.value;
      redrawEditor(`[name="m-${t.dataset.gMatch || "top"}"][value=${t.value}]`);
      return;
    }
    if (t.dataset.d) {
      const k = t.dataset.d;
      if (k === "home" || k === "libHome") {
        d[k] = t.checked;
        return;
      }
      if (k === "list") d.rule.list = t.value;
      else if (k === "sort") d.rule.sort = t.value;
      else if (k === "limitOn") d.rule.limit = t.checked ? 20 : 0;
      else if (k === "limit") d.rule.limit = Math.max(1, Math.min(1000, Number(t.value) || 1));
      else if (k === "as") d.as = t.value;
      else d[k] = t.value;
      if (["name", "summary"].includes(k)) return;
      redrawEditor(`[data-d="${k}"]`);
      return;
    }
    const at = t.dataset.at;
    if (at === undefined) return;
    const c = nodeAt(at);
    if (t.dataset.c === "field") {
      c.field = t.value;
      c.op = OPS[fieldDef(t.value)[2]][0][0];
      c.value = defaultFor(t.value);
      delete d.errors[at];
    } else if (t.dataset.c === "op") {
      const was = c.op;
      c.op = t.value;
      const type = fieldDef(c.field)[2];
      if (type === "date" && ["last", "notLast"].includes(was) !== ["last", "notLast"].includes(c.op))
        c.value = ["last", "notLast"].includes(c.op) ? [30, "days"] : "";
      if ((was === "between") !== (c.op === "between")) c.value = c.op === "between" ? ["", ""] : "";
    } else if (t.dataset.c === "tag") {
      const v = t.value.trim();
      if (v && !c.value.includes(v)) c.value.push(v.slice(0, 100));
      delete d.errors[at];
    } else if (t.dataset.c === "n") c.value = [Math.max(1, Number(t.value) || 1), c.value?.[1] || "days"];
    else if (t.dataset.c === "unit") c.value = [c.value?.[0] || 30, t.value];
    else if (t.dataset.c === "a") c.value = [Number(t.value), c.value?.[1] ?? ""];
    else if (t.dataset.c === "b") c.value = [c.value?.[0] ?? "", Number(t.value)];
    else
      c.value =
        fieldDef(c.field)[2] === "number" || fieldDef(c.field)[2] === "score" || fieldDef(c.field)[2] === "minutes"
          ? Number(t.value)
          : t.value.slice(0, 200);
    delete d.errors[at];
    redrawEditor(
      t.dataset.c === "tag" ? `[data-c="tag"][data-at="${at}"]` : `[data-c="${t.dataset.c}"][data-at="${at}"]`,
    );
  });
  document.addEventListener("input", (e) => {
    const t = e.target;
    if (t.closest?.(".cl-editor") && ["name", "summary"].includes(t.dataset.d)) draft[t.dataset.d] = t.value;
  });
  document.addEventListener("submit", (e) => {
    const form = e.target.closest(".cl-editor");
    if (!form) return;
    e.preventDefault();
    const d = draft;
    d.errors = {};
    if (!d.name.trim()) d.errors.name = true;
    // Conditions with nothing chosen are named on their row.
    if (d.smart)
      incomplete(d.rule.where).forEach((x) => {
        d.errors[x.at] = x.msg;
      });
    if (d.smart)
      serverCheck(
        d,
        (
          accessibleLibraries.find(
            (l) =>
              l.id ===
              (location.hash.split("/")[1] === "new"
                ? location.hash.split("/")[2]
                : byId(location.hash.split("/")[1])?.library),
          ) || {}
        ).name || "your libraries",
      );
    if (!d.errors.server) delete d.errors.server;
    if (Object.keys(d.errors).length) {
      redrawEditor();
      const first = view.querySelector("[aria-invalid=true]");
      first?.focus();
      say(`${plural(Object.keys(d.errors).length, "thing")} to fix before saving.`);
      return;
    }
    const what = form.dataset.what,
      [r, id] = location.hash.slice(1).split("/");
    const name = d.name.trim().slice(0, 100);
    if (what === "collection") {
      let c = id === "new" ? null : byId(id);
      if (!c) {
        c = {
          id: "c-" + Date.now().toString(36),
          library: location.hash.split("/")[2] || "library",
          items: [],
          sort: "custom",
          kind: "manual",
          added: 0,
        };
        collections.push(c);
      }
      if (c.builtIn) c.renamed = name !== "Recently Added";
      Object.assign(c, {
        name,
        summary: d.summary.trim(),
        updated: 0,
        poster: d.poster || undefined,
        backdrop: d.backdrop || undefined,
      });
      // A smart one made by hand keeps what its rule found, in that order.
      // Not the administrator's own result: what it holds before any viewer's part.
      if (!d.smart && c.kind === "smart") {
        c.items = (c.pickAll ? c.pickAll().filter(seen) : allOf(c)).slice(0, c.rule.limit || undefined);
        c.sort = "custom";
        delete c.pick;
        delete c.pickAll;
      }
      c.kind = d.smart ? "smart" : "manual";
      if (d.smart) {
        c.rule = d.rule;
        const r2 = JSON.parse(JSON.stringify(d.rule));
        c.pick = () => evaluate(r2, me.id);
        const r3 = { ...r2, where: withoutViewer(r2.where), limit: 0 };
        c.pickAll = () => evaluate(r3, me.id);
      }
      for (const [k, on] of [
        ["home", d.home],
        [c.library, d.libHome],
      ]) {
        rows[k] ||= [];
        const has = rows[k].includes(c.id);
        if (on && !has) rows[k].push(c.id);
        if (!on && has) rows[k] = rows[k].filter((x) => x !== c.id);
      }
      draft = null;
      location.hash = `#collection/${c.id}`;
      setTimeout(() => say(id === "new" ? `Made ${name}.` : "Saved."), 100);
    } else {
      let p = id === "new" ? null : playlists.find((x) => x.id === id);
      if (!p) {
        p = { id: "p-" + Date.now().toString(36), items: [], kind: "manual" };
        playlists.push(p);
      }
      p.name = name;
      p.kind = d.smart ? "smart" : "manual";
      if (d.smart) {
        p.rule = d.rule;
        const r2 = JSON.parse(JSON.stringify(d.rule));
        p.pick = () => evaluate(r2, me.id);
      } else p.items ||= [];
      draft = null;
      location.hash = `#playlists/${p.id}`;
      setTimeout(() => say(id === "new" ? `Made ${name}.` : "Saved."), 100);
    }
  });

  /* ---------- Rows on Home and on a library's home ---------- */
  extraPages.rows = {
    title: (parts) =>
      parts[1] === "home"
        ? "Home’s rows"
        : `${poss(accessibleLibraries.find((l) => l.id === parts[1])?.name || "", false)} rows`,
    get active() {
      const id = location.hash.split("/")[1];
      return id === "home" ? "home" : id;
    },
    render(parts) {
      const where = parts[1];
      const lib = accessibleLibraries.find((l) => l.id === where);
      if (!mock.admin || (where !== "home" && !lib)) return nothingHere();
      view.className = "library cl-page";
      rows[where] ||= [];
      const fixed =
        where === "home"
          ? [
              ["Continue Watching", "Each person’s own"],
              ["My List", "Each person’s own"],
              ["Live TV now", "Each person’s favorite channels"],
            ]
          : [["Continue Watching", `Each person’s own, in ${lib.name}`]];
      const list = rows[where].map(byId).filter(Boolean);
      const merged = (c) =>
        where === "home" && c.builtIn && c.id.endsWith("recently-added")
          ? `Its own row, as “${rowName(c)}”`
          : `${esc(libOf(c).name)} · ${c.kind === "smart" ? "Smart" : "By hand"}`;
      const others = visible().filter((c) => !rows[where].includes(c.id) && (where === "home" || c.library === where));
      view.innerHTML = `<a class="back" href="${where === "home" ? "#home" : `#${where}/recommended`}">← ${where === "home" ? "Home" : esc(lib.name)}</a>
    <div class="adm rows-page"><h1>${where === "home" ? "Home’s rows" : `Rows on ${poss(lib.name)} home`}</h1>
    <p class="lede">The same for everyone, in this order, after each person’s own rows. A row shows its first 30 titles that the person looking may watch, and a row left empty for someone isn’t shown to them.</p>
    <ol class="rows-list">${fixed.map(([n, why]) => `<li class="rows-row fixed"><span class="rows-lock">${ic("lock", "adm-icon")}</span><span class="rows-text"><strong>${n}</strong><small>${why}</small></span></li>`).join("")}
    ${list
      .map(
        (
          c,
          i,
        ) => `<li class="rows-row" data-row="${c.id}">${coverArt(c, "rows-art")}<span class="rows-text"><strong>${esc(where === "home" ? rowName(c) : c.name)}</strong><small>${merged(c)}</small></span>
      <span class="rows-ctl"><button type="button" class="icon-btn" data-row-move="-1" aria-label="Move ${esc(c.name)} up"${i === 0 ? ' aria-disabled="true"' : ""}>${ic("up", "adm-icon")}</button><button type="button" class="icon-btn" data-row-move="1" aria-label="Move ${esc(c.name)} down"${i === list.length - 1 ? ' aria-disabled="true"' : ""}>${ic("down", "adm-icon")}</button><button type="button" class="btn quiet" data-row-remove aria-label="Take ${esc(c.name)} off ${where === "home" ? "Home" : "this home"}">Take off</button></span></li>`,
      )
      .join("")}</ol>
    ${list.length ? "" : `<p class="hint">No rows of collections yet: ${where === "home" ? "Home shows only each person’s own rows." : "Recommended shows only Continue Watching."}</p>`}
    ${others.length ? `<div class="row rows-add"><div class="field grow"><label for="rows-add">Add a row</label><select id="rows-add">${others.map((c) => `<option value="${c.id}">${esc(c.name)}${where === "home" ? ` (${esc(libOf(c).name)})` : ""}</option>`).join("")}</select></div><button type="button" class="btn secondary" data-row-add>Add it last</button></div>` : ""}
    <p class="saved-note" role="status" hidden>${A.svg("check")}Saved</p></div>`;
    },
  };
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (!t.closest(".rows-page")) return;
    const where = location.hash.split("/")[1];
    const saved = (msg) => {
      const n = view.querySelector(".saved-note");
      if (n) {
        n.hidden = false;
      }
      say(msg);
    };
    const mv = t.closest("[data-row-move]");
    if (mv) {
      if (mv.getAttribute("aria-disabled") === "true") return;
      const id = mv.closest("[data-row]").dataset.row,
        by = Number(mv.dataset.rowMove),
        l = rows[where],
        i = l.indexOf(id);
      [l[i], l[i + by]] = [l[i + by], l[i]];
      route();
      const again = view.querySelector(`[data-row="${id}"] [data-row-move="${by}"]`);
      (again?.getAttribute("aria-disabled") === "true"
        ? view.querySelector(`[data-row="${id}"] [data-row-move="${-by}"]`)
        : again
      )?.focus();
      saved(`Moved to row ${i + by + 1}. Saved.`);
      return;
    }
    const rm = t.closest("[data-row-remove]");
    if (rm) {
      const id = rm.closest("[data-row]").dataset.row;
      rows[where] = rows[where].filter((x) => x !== id);
      route();
      view.querySelector("#rows-add")?.focus();
      saved(`Taken off. Saved. The collection itself stays.`);
      return;
    }
    if (t.closest("[data-row-add]")) {
      const id = view.querySelector("#rows-add").value;
      rows[where].push(id);
      route();
      view.querySelector(`[data-row="${id}"] [data-row-move="-1"]`)?.focus();
      saved("Added as the last row. Saved.");
    }
  });

  /* ---------- Adding a title to a playlist (or, for administrators, a collection) ---------- */
  // From a work's More, a card's menu, and the player's queue. Each change
  // saves at once and says so; Done closes it.
  const manual = () => playlists.filter((p) => p.kind === "manual");
  window.playlistMenuItems = (spec, what) => {
    if (!spec) return "";
    const ins = manual().filter((p) => p.items.includes(spec));
    const cl =
      mock.admin && what === "film"
        ? collections.filter(
            (c) =>
              c.kind === "manual" &&
              libOf(c) &&
              c.library === (accessibleLibraries.find((l) => l.items?.some((f) => f[0] === spec))?.id || "library"),
          )
        : [];
    return `<button type="button" data-pl-pick="${esc(spec)}">${ic("playlist")}<span>Add to a playlist<small>${ins.length ? `In ${esc(ins[0].name)}${ins.length > 1 ? ` and ${ins.length - 1} more` : ""}` : "Yours alone, in the order you choose"}</small></span></button>${cl.length ? `<button type="button" data-pl-pick="${esc(spec)}" data-pick-what="collection">${ic("collection")}<span>Add to a collection<small>Everyone sees it</small></span></button>` : ""}`;
  };
  function pickMenu() {
    let m = document.getElementById("pl-pick");
    if (!m) {
      m = document.createElement("div");
      m.id = "pl-pick";
      m.className = "flyout more-menu pl-pick";
      m.popover = "auto";
      document.body.append(m);
      m.addEventListener("toggle", (ev) => {
        if (ev.newState === "closed") {
          const tr = pickTrigger;
          pickTrigger = null;
          if (tr?.isConnected && tr.checkVisibility?.() !== false) tr.focus();
          else view.querySelector(".sheet-more")?.focus();
        }
      });
    }
    return m;
  }
  let pickTrigger = null;
  function drawPick(spec, what) {
    const m = pickMenu(),
      info = entryInfo(spec);
    const onNight = Boolean(pickTrigger?.closest(".player, .q-panel, [data-q-host]"));
    m.classList.toggle("on-night", onNight);
    const list =
      what === "collection"
        ? collections.filter((c) => c.kind === "manual" && libOf(c) && c.library === "library")
        : manual();
    m.setAttribute("aria-label", `Add ${info?.title || ""} to a ${what}`);
    m.innerHTML = `<div class="menu-top"><h2 class="menu-head">Add to a ${what}</h2><button type="button" class="menu-done" data-pick-done>Done</button></div>
    <p class="pick-what">${esc(info?.kind === "episode" ? info.line : info?.title || "")}</p>
    <div class="pick-list" role="group" aria-label="${what === "collection" ? "Collections in Movies" : "Your playlists"}">${list
      .map((p) => {
        const on = p.items.includes(spec);
        return `<label class="pick-row"><input type="checkbox" data-pick-to="${p.id}" data-pick-spec="${esc(spec)}" data-pick-what="${what}"${on ? " checked" : ""}>${
          what === "collection"
            ? coverArt(p, "pick-art")
            : mosaic(
                p.items.filter((s) => entryInfo(s)),
                "pick-art",
                p.name,
                p.id,
              )
        }<span><strong>${esc(p.name)}</strong><small>${plural(p.items.filter((s) => entryInfo(s)).length, "title")}</small></span>${ic("check", "cl-icon pick-tick")}</label>`;
      })
      .join("")}</div>
    ${what === "playlist" ? `<form class="pick-new" data-pick-new="${esc(spec)}"><label for="pick-new-name">A new playlist</label><span class="pick-new-row"><input id="pick-new-name" maxlength="100" placeholder="Its name" autocomplete="off"><button type="submit" class="pick-new-go">Make it</button></span><p class="pick-err" id="pick-new-err" hidden></p></form>` : ""}
    <p class="pick-said" role="status"></p>`;
  }
  function openPick(trigger, spec, what = "playlist") {
    const r = trigger.getBoundingClientRect(); // before its menu closes
    pickTrigger = trigger;
    document.querySelectorAll(".more-menu:popover-open").forEach((x) => {
      if (x.id !== "pl-pick") x.hidePopover();
    });
    pickTrigger = trigger; // hiding the More menu doesn't move it
    drawPick(spec, what);
    const m = pickMenu();
    m.showPopover();
    if (!phone()) {
      const w = m.offsetWidth,
        h = m.offsetHeight;
      m.style.inset = "auto";
      m.style.left = Math.max(12, Math.min(r.left, innerWidth - w - 12)) + "px";
      m.style.top = (r.bottom + 8 + h < innerHeight ? r.bottom + 8 : Math.max(12, r.top - 8 - h)) + "px";
    } else m.style.cssText = "";
    setTimeout(() => m.querySelector(".pick-list input, #pick-new-name")?.focus(), 30);
  }
  document.addEventListener("click", (e) => {
    const t = e.target;
    const pick = t.closest("[data-pl-pick]");
    if (pick) {
      const menu = pick.closest(".more-menu");
      const trig =
        menu?.id === "card-menu"
          ? pickTrigger
          : menu?.id
            ? document.querySelector(`[popovertarget="${menu.id}"]`) || pick
            : pick;
      openPick(trig || pick, pick.dataset.plPick, pick.dataset.pickWhat || "playlist");
      return;
    }
    if (t.closest("[data-pick-done]")) {
      pickMenu().hidePopover();
    }
  });
  document.addEventListener("change", (e) => {
    const box = e.target.closest?.("[data-pick-to]");
    if (!box) return;
    const what = box.dataset.pickWhat,
      spec = box.dataset.pickSpec;
    const p =
      what === "collection"
        ? collections.find((c) => c.id === box.dataset.pickTo)
        : playlists.find((x) => x.id === box.dataset.pickTo);
    if (box.checked) {
      if (!p.items.includes(spec)) p.items.push(spec);
    } else p.items = p.items.filter((s) => s !== spec);
    const msg = box.checked
      ? `Added to ${p.name}${what === "playlist" ? `, as number ${p.items.length}` : ""}.`
      : `Taken out of ${p.name}.`;
    const said = pickMenu().querySelector(".pick-said");
    said.textContent = msg;
    box.closest(".pick-row").querySelector("small").textContent = plural(
      p.items.filter((s) => entryInfo(s)).length,
      "title",
    );
  });
  document.addEventListener("submit", (e) => {
    const f = e.target.closest?.("[data-pick-new]");
    if (!f) return;
    e.preventDefault();
    const input = f.querySelector("input"),
      name = input.value.trim(),
      err = f.querySelector(".pick-err");
    if (!name) {
      err.hidden = false;
      err.textContent = "Give it a name first.";
      input.setAttribute("aria-invalid", "true");
      input.setAttribute("aria-describedby", "pick-new-err");
      input.focus();
      return;
    }
    if (playlists.some((p) => p.name.toLowerCase() === name.toLowerCase())) {
      err.hidden = false;
      err.textContent = `You have a playlist called ${name} already: tick it above.`;
      input.setAttribute("aria-invalid", "true");
      input.setAttribute("aria-describedby", "pick-new-err");
      input.focus();
      return;
    }
    const spec = f.dataset.pickNew;
    playlists.push({ id: "p-" + Date.now().toString(36), name: name.slice(0, 100), kind: "manual", items: [spec] });
    drawPick(spec, "playlist");
    pickMenu().querySelector(".pick-said").textContent =
      `Made ${name.slice(0, 100)}, with ${entryInfo(spec)?.title || "it"} in it.`;
    pickMenu()
      .querySelector(`[data-pick-to="${playlists.at(-1).id}"]`)
      ?.focus();
  });

  /* ---------- A card's menu ---------- */
  // Every poster in a shelf or grid gets ⋯ on its caption line, beside the
  // title, off the art and its badge corners: on hover and focus, and always on
  // a touch screen. It opens what its page's More holds for it. It isn't a tab
  // stop of its own (a grid would have twice as many); the context-menu key or
  // Shift+F10 on the card opens it, as a long-press does. A limited profile's
  // menu has no Mark as watched. A TV has none: OK opens the page, where More is.
  const baseEntry = entry;
  entry = function (f) {
    const html = baseEntry(f);
    if (!f || isTV() || !films.some((x) => x[0] === f[0])) return html;
    return `<div class="card">${html}<button type="button" class="card-more" data-card-more="${f[0]}" aria-label="More for ${esc(bareTitle(f[1], f[2]))}" title="More" tabindex="-1">${ic("more")}</button></div>`;
  };
  function cardMenu() {
    let m = document.getElementById("card-menu");
    if (!m) {
      m = document.createElement("div");
      m.id = "card-menu";
      m.className = "flyout more-menu card-menu";
      m.popover = "auto";
      document.body.append(m);
    }
    return m;
  }
  document.addEventListener(
    "click",
    (e) => {
      const b = e.target.closest("[data-card-more]");
      if (!b) return;
      e.preventDefault();
      const id = b.dataset.cardMore,
        f = film(id),
        m = cardMenu();
      const watched = watchState(id) === "Watched";
      m.setAttribute("aria-label", `More for ${bareTitle(f[1], f[2])}`);
      m.innerHTML = `<div class="menu-top"><h2 class="menu-head">${esc(bareTitle(f[1], f[2]))}</h2><button type="button" class="menu-done" data-card-done>Done</button></div>
    ${window.queueMenuItems?.(id) || ""}
    <a href="#play/${id}/${watchState(id) === "In progress" ? "resume" : "start"}">${ic("play")}<span>${watchState(id) === "In progress" ? "Resume" : "Play"}</span></a>
    <button type="button" data-card-list="${id}" aria-pressed="${myList.has(id)}">${ic(myList.has(id) ? "check" : "plus")}<span>${myList.has(id) ? "In My List<small>Choose to take it off</small>" : "Add to My List"}</span></button>
    ${window.playlistMenuItems(id, "film")}
    ${limited ? "" : `<button type="button" data-card-watched="${id}">${ic(watched ? "close" : "check")}<span>${watched ? "Mark as unwatched" : "Mark as watched"}</span></button>`}`;
      pickTrigger = b;
      m.showPopover();
      if (!phone()) {
        const r = b.getBoundingClientRect(),
          w = m.offsetWidth,
          h = m.offsetHeight;
        m.style.inset = "auto";
        m.style.left = Math.max(12, Math.min(r.right - w, innerWidth - w - 12)) + "px";
        m.style.top = (r.bottom + 6 + h < innerHeight ? r.bottom + 6 : Math.max(12, r.top - 6 - h)) + "px";
      } else m.style.cssText = "";
      setTimeout(() => m.querySelector("a, [data-card-list]")?.focus(), 30);
    },
    true,
  );
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (t.closest("[data-card-done]")) {
      cardMenu().hidePopover();
      pickTrigger?.focus();
      return;
    }
    const l = t.closest("[data-card-list]");
    if (l) {
      const id = l.dataset.cardList;
      if (myList.has(id)) myList.delete(id);
      else myList.add(id);
      const f = film(id);
      cardMenu().hidePopover();
      say(myList.has(id) ? `Added ${bareTitle(f[1], f[2])} to My List.` : `Took ${bareTitle(f[1], f[2])} off My List.`);
      pickTrigger?.focus();
      return;
    }
    const w = t.closest("[data-card-watched]");
    if (w) {
      const id = w.dataset.cardWatched;
      formats[id][0] = formats[id][0] === "Watched" ? "Unwatched" : "Watched";
      cardMenu().hidePopover();
      say(formats[id][0] === "Watched" ? "Marked as watched." : "Marked as unwatched.");
      pickTrigger?.focus();
    }
  });
  // Long-press on a touch screen, or the context-menu key, opens the same menu.
  document.addEventListener("contextmenu", (e) => {
    const card = e.target.closest?.(".card");
    if (!card || isTV()) return;
    e.preventDefault();
    card.querySelector(".card-more")?.click();
  });

  /* ---------- The queue: save Up next as a playlist ---------- */
  document.addEventListener("click", (e) => {
    const s = e.target.closest("[data-q-save]");
    if (!s) return;
    const host = s.closest("[data-q-target]");
    const t = host?.dataset.qTarget === "here" ? "here" : Number(host?.dataset.qTarget);
    const specs = window.boshQueue
      ? window.boshQueue.list(t).map((x) => x.spec.replace(/\/(start|resume)(\/.*)?$/, ""))
      : [];
    A.askFirst({
      title: "Save Up next as a playlist",
      danger: false,
      confirm: "Save the playlist",
      body: `<div class="field"><label for="q-save-name">Name</label><input id="q-save-name" maxlength="100" value="Up next, ${new Intl.DateTimeFormat("en", { weekday: "long" }).format(new Date())}" autocomplete="off"></div><p class="hint">${plural(specs.length, "title")}, in this order. It’s yours, in Playlists; the queue stays as it is.</p>`,
      onConfirm: () => {
        const n = (document.getElementById("q-save-name")?.value || "").trim() || "Up next";
        playlists.push({ id: "p-" + Date.now().toString(36), name: n.slice(0, 100), kind: "manual", items: specs });
        say(`Saved as ${n}, in Playlists.`);
      },
    });
    setTimeout(() => document.getElementById("q-save-name")?.select(), 30);
  });

  /* ---------- A collection card's menu (administrators) ---------- */
  document.addEventListener("click", (e) => {
    const b = e.target.closest?.("[data-cl-card-more]");
    if (b) {
      e.preventDefault();
      const c = byId(b.dataset.clCardMore),
        m = cardMenu();
      if (!c) return;
      const onHome = rows.home.includes(c.id);
      m.setAttribute("aria-label", `More for ${c.name}`);
      m.innerHTML = `<div class="menu-top"><h2 class="menu-head">${esc(c.name)}</h2><button type="button" class="menu-done" data-card-done>Done</button></div>
    <a href="#collection/${c.id}/edit">${ic("edit")}<span>Edit${c.kind === "smart" ? " the rule" : ""}${c.from === "tool" ? `<small>${c.tool ? toolName(c) : "The tool"} puts it back at its next run</small>` : ""}</span></a>
    <button type="button" data-cl-card-art="${c.id}">${ic("art")}<span>Choose artwork<small>Its poster and backdrop</small></span></button>
    <button type="button" role="menuitemcheckbox" aria-checked="${onHome}" data-cl-card-home="${c.id}">${ic(onHome ? "check" : "home")}<span>Show as a row on Home<small>${onHome ? `Row ${rows.home.indexOf(c.id) + 1} of ${rows.home.length}, for everyone` : "For everyone, after My List"}</small></span></button>`;
      pickTrigger = b;
      m.showPopover();
      if (!phone()) {
        const r = b.getBoundingClientRect(),
          w = m.offsetWidth,
          h = m.offsetHeight;
        m.style.inset = "auto";
        m.style.left = Math.max(12, Math.min(r.right - w, innerWidth - w - 12)) + "px";
        m.style.top = (r.bottom + 6 + h < innerHeight ? r.bottom + 6 : Math.max(12, r.top - 6 - h)) + "px";
      } else m.style.cssText = "";
      setTimeout(() => m.querySelector("a")?.focus(), 30);
      return;
    }
    const a = e.target.closest?.("[data-cl-card-art]");
    if (a) {
      cardMenu().hidePopover();
      // Focus goes back to this card when the dialog closes.
      openArt(byId(a.dataset.clCardArt), { from: a.dataset.clCardArt });
      return;
    }
    const h = e.target.closest?.("[data-cl-card-home]");
    if (h) {
      const id = h.dataset.clCardHome;
      const on = rows.home.includes(id);
      rows.home = on ? rows.home.filter((x) => x !== id) : [...rows.home, id];
      cardMenu().hidePopover();
      pickTrigger?.focus();
      say(on ? `Taken off Home.` : `On Home, as row ${rows.home.length}, for everyone.`);
      return;
    }
    if (e.target.closest?.("[data-cl-art-ed]")) {
      const id = location.hash.slice(1).split("/")[1];
      openArt(id === "new" ? null : byId(id), { inEditor: true });
    }
  });
  renderHooks.push(() => setTimeout(artSampleState, 50));

  /* ---------- A sheet of covers, for deciding (#covers) ---------- */
  // The arrangements offered, one above another, across what a cover must hold; with
  // ?sheet=themes, the chosen one in every theme, light and dark.
  const sheetCases = [
    ["1 film", ["film-6788867495"]],
    ["2 films", ["film-6808370288", "film-6822549451"]],
    ["3 films", ["film-6791110621", "film-1338530881", "film-1886871755"]],
    ["4 or more", ["film-6830390267", "film-1538251548", "film-6801608783", "film-1715087295", "film-6817052242"]],
    ["First poster not here yet", ["film-6805950597", "film-1896844187", "film-6786409023", "film-6803706922"]],
    ["Empty", []],
  ];
  const sheetCard = (label, html, sub = "") =>
    `<div class="entry cc-sheet-card">${html}<strong>${esc(label)}</strong>${sub ? `<small>${sub}</small>` : ""}</div>`;
  function sheetRow(style) {
    const cases = [...sheetCases];
    if (style === "wings" || style === "frame" || style === "frame2") {
      cases.splice(1, 1, ["2 films, both wings", sheetCases[1][1]], ["2 films, one wing", sheetCases[1][1], "onewing"]);
    }
    return `<div class="cc-sheet-row${cases.length >= 7 ? " cc-eight" : ""}">${cases
      .map(([label, ids, extra], i) =>
        sheetCard(label, autoCover(ids, extra || "", style, `sheet-${i}`, [], "Shelved for Later")),
      )
      .join("")}${sheetCard("Chosen", chosenCover("city.jpg", "Oscar Nights", ""), "No name drawn over it")}</div>`;
  }
  const PALETTES = ["bosh", "tide", "plum", "cocoa", "slate"];
  function coverSheet() {
    if (new URLSearchParams(location.search).get("sheet") === "perf") {
      // Sixty covers, for checking that a grid of them scrolls smoothly.
      const pool = films.map((f) => f[0]);
      return `<h1 class="cc-sheet-title">Sixty covers (${coverStyle})</h1><div class="grid cl-tab">${Array.from(
        { length: 60 },
        (_, i) =>
          sheetCard(`Collection ${i + 1}`, autoCover(pool.slice(i % 30, (i % 30) + 5), "", coverStyle, `p${i}`)),
      ).join("")}</div>`;
    }
    if (new URLSearchParams(location.search).get("sheet") === "themes") {
      const panel = (palette, scheme) =>
        `<section class="cc-theme" data-palette="${palette}" style="color-scheme:${scheme}"><h2>${palette[0].toUpperCase() + palette.slice(1)} · ${scheme}</h2><div class="cc-sheet-row">${sheetCases
          .filter(([label]) => label !== "First poster not here yet")
          .map(([label, ids], i) => sheetCard(label, autoCover(ids, "", coverStyle, `sheet-${i}`)))
          .join("")}</div></section>`;
      return `<h1 class="cc-sheet-title">Automatic covers in every theme</h1><div class="cc-themes">${PALETTES.map((p) => panel(p, "light") + panel(p, "dark")).join("")}</div>`;
    }
    const opts = [
      [
        "fan2",
        "A2 · Tight fan",
        "",
        "The front poster at 84 % of the cover’s height; the next two lean out behind it and run off its edges. The top corners and the foot show a flat field of its color.",
      ],
      [
        "fan3",
        "A3 · Tight fan on its own blur",
        "",
        "A2, with the field made of the front poster itself, enlarged, blurred and darkened. No flat color shows.",
      ],
      [
        "wings",
        "E · Center and wings",
        "",
        "The front poster full height, 70 % of the width, in the middle; the next two as straight panels either side, their inner parts, dimmed. Its own sides are cropped a little. A lone film stands on its own blur.",
      ],
      [
        "frame",
        "F · Framed by the next two",
        "",
        "The front poster whole and upright at 76 %, over the next two, which fill the cover behind it, half each, dimmed. Nothing is cropped from the front poster, and no flat color shows. A lone film stands on its own blur.",
      ],
      [
        "frame2",
        "F2 · Balanced frame",
        "",
        "F with the front poster at 62 % and the two behind at 88 % brightness, so they read as films too, not as a frame.",
      ],
      [
        "quad",
        "Q · Four whole posters",
        "chosen",
        "Four posters, each 2:3 at half size, whole and equal, with hairline gaps. Three: two above and the third across the foot, cropped to its middle. Two: side by side, cropped. Apart from a playlist by its shape: a playlist is square.",
      ],
      [
        "wall",
        "Q2 · Poster wall",
        "",
        "Q with five: the left column two whole posters, the right one set half a poster lower, so a whole poster sits between two halves. Set aside: the halves crop titles at the edges, and beside Q’s fallback a grid shows two patterns.",
      ],
      [
        "row3",
        "G · Three in a row",
        "",
        "Three equal upright posters at 60 %, stepping up from bottom left to top right, each in front of the one before; every title shows at its foot. The open corners show a fourth poster, dimmed, else the front one blurred.",
      ],
      [
        "strips",
        "C · Strips",
        "",
        "Three slices edge to edge, the first half the width, with hairline gaps. No field at all.",
      ],
    ];
    const film1 = `<span class="cover"><img src="film-6791110621.jpg" alt=""></span>`;
    const boxSet = `<span class="bs-stack"><span class="cover bs-art"><img src="forest.jpg" alt=""><span class="bs-art-name" aria-hidden="true">Toy Story Collection</span></span></span>`;
    const playlist = `<span class="pl-cover four">${sheetCases[3][1]
      .slice(0, 4)
      .map((id) => `<img src="${id}.jpg" alt="">`)
      .join("")}</span>`;
    return `<h1 class="cc-sheet-title">A collection’s automatic cover</h1>
  ${opts
    .map(
      ([style, name, tag, line]) =>
        `<section class="cc-sheet"><h2>${name}${tag ? ` <span>(${tag})</span>` : ""}</h2><p>${line}</p>${sheetRow(style)}
    <p class="cc-beside-label">Beside a film, a box set (its own poster on two blank edges) and a playlist (square):</p>
    <div class="cc-sheet-row cc-beside">${sheetCard("A film", film1)}${sheetCard("A box set", boxSet)}${sheetCard("A collection", autoCover(sheetCases[3][1], "", style, "b1"))}${sheetCard("A collection", autoCover(sheetCases[2][1], "", style, "b2"))}${sheetCard("A playlist", playlist)}</div></section>`,
    )
    .join("")}${emptySheet()}${lightsVariants()}${quietPane()}${glassOrNot()}${boshPalette()}${sharedEmpties()}`;
  }
  // Ids that land on four different fields, for the sheet's empty covers.
  function sampleKeys() {
    const keys = [];
    for (let i = 4; keys.length < 4 && i < 64; i++) {
      const k = `0193a1c2-7e4f-7b3a-9c1d-${String(i).padStart(12, "0")}`;
      if (!keys.some((x) => toneOf(x) === toneOf(k))) keys.push(k);
    }
    return keys;
  }
  const SAMPLE_NAMES = ["Shelved for Later", "Rainy Sundays", "New This Winter", "Saturday Matinee"];
  // F: Bosh's own palette (tokens.css), one picture for everyone, so never
  // the profile's theme. Each pair is a field (a dark token tinted toward its
  // hue, 1.6:1 or more against black) and two lights; the id picks one, the
  // same hash as the lights' places, taken mod the list's length.
  const BOSH_PAIRS = [
    ["Forest · accent and gold", "#244236", "#8ccfa5", "#e8c07a"],
    ["Moss · spring and sky", "#2f4128", "#c3e2a4", "#d8e4ef"],
    ["Sky · sky and heather", "#22364a", "#d8e4ef", "#e5d6e6"],
    ["Sky · gold and spring", "#22364a", "#e8c07a", "#c3e2a4"],
    ["Sand · sand and spring", "#45372a", "#ecdcc4", "#c3e2a4"],
    ["Heather · heather and gold", "#3d2c42", "#e5d6e6", "#e8c07a"],
  ];
  // Hashed apart from the lights' places (the id then ":pair"), so a pair
  // says nothing of where its lights fall.
  const pairOf = (id) => hashOf(`${id}:pair`) % BOSH_PAIRS.length;
  function pairStyle(id) {
    const [, field, l1, l2] = BOSH_PAIRS[pairOf(id)];
    // Each light's bright core, as E′'s: spring-soft in a green, the light
    // plate in any other.
    const core = (l) => (["#c3e2a4", "#8ccfa5"].includes(l) ? "#eef5df" : "#fbfcf5");
    return `--v-field:${field};--v-L1:${l1};--v-C1:${core(l1)};--v-L2:${l2};--v-C2:${core(l2)}`;
  }
  // Two lights, made richer (A), behind fluted glass (B), behind one frosted
  // pane (C), C made quieter (C1–C3), or C with the Bosh mark etched in it
  // (D, D2), against the current version; each as the server would draw it
  // with the image crate (specs/catalog.md#a-collections-cover).
  function variantCover(how, key, square) {
    if (/^h[123]$/.test(how)) return sharedEmpty(how, square);
    const tone = `tone-${toneOf(key)}`;
    const shape = square ? " cc-sq" : "";
    if (how === "base") return emptyCover("quad", key, "", square ? "cc-sq" : "", "aurora");
    const pos = lightsOf(key);
    const lights = (extra = "") => `<span class="cc-v-lights" style="${pos}${extra}"></span>`;
    let inner = lights();
    if (how === "flute") {
      const ribs = 7;
      inner = Array.from(
        { length: ribs },
        (_, i) => `<span class="cc-v-rib" style="--i:${i};--n:${ribs}">${lights(`;--n:${ribs};--i:${i}`)}</span>`,
      ).join("");
    }
    // C and D: one pane of frosted glass the size of the cover; D etches the
    // Bosh mark (the ticket, brand/icon.svg, never the wordmark) into it.
    // C1–C3 are C at a quieter level (pane-q1…), E is C1 without the glass
    // (bare-q1), and E′ is E with its fields lifted (bare-q1-lift); each
    // part becomes a class of its own.
    const [, kind, level, lift, bosh] = /^(pane|bare)-(q[123])(-lift)?(-bosh)?$/.exec(how) || [];
    if (level) how = kind;
    if (how === "pane" || how === "etch" || how === "etch-corner") {
      const mark =
        how === "pane"
          ? ""
          : `<span class="cc-v-etch${how === "etch-corner" ? " cc-v-corner" : ""}"><span></span></span>`;
      inner = `${lights()}<span class="cc-v-pane"></span>${mark}`;
    }
    return `<span class="cover collection-cover cc-auto cc-empty cc-v cc-v-is-${how}${level ? ` cc-v-${level}` : ""}${lift ? " cc-v-lift" : ""}${bosh ? " cc-v-bosh" : ""}${shape} ${tone}"${bosh ? ` style="${pairStyle(key)}"` : ""}>${inner}<span class="cc-v-grain"></span></span>`;
  }
  function lightsVariants() {
    const keys = sampleKeys();
    const ways = [
      [
        "base",
        "Current two lights (baseline)",
        "",
        "Muted fields, the lights at 70–75 %, no grain. About 15 ms to draw and encode; about 23 KB.",
      ],
      [
        "rich",
        "A · Richer lights",
        "",
        "Deeper fields, saturated lights with a bright core, added to the field (screen), and a faint grain (±2 levels) so the fades don’t band. Each pixel: two ellipses, a screen blend and a hashed noise. About 18 ms; at quality 85 the grain makes the JPEG about three times larger (about 65 KB, not 23).",
      ],
      [
        "flute",
        "B · A behind fluted glass",
        "",
        "Seven vertical ribs. Each shows a wider slice of A squeezed into it (sampled at 1.8× around the rib’s center) and blurred, with a highlight on its left edge and a shade on its right. A blurred copy of A (scaled down 8× and back up) and one remapped sample per pixel. About 25 ms; about 95 KB.",
      ],
      [
        "pane",
        "C · A behind one pane of glass",
        "made quieter below",
        "The cover is one pane of frosted glass: A blurred behind it (the same blurred copy), a thin bright edge and an inner bevel around the border, a faint diagonal sheen, and a slight inner shadow. Per pixel: one sample of the blurred copy, the sheen’s band, and the edge’s distance for the bevel and shadow. About 25 ms; about 90 KB.",
      ],
      [
        "etch",
        "D · C with the Bosh mark etched, centered",
        "not recommended",
        "C with the ticket from the app icon (the symbol only, no wordmark), 22 % of the width, centered: a frosted, lighter area with a faint highlight on its top edge, not a solid fill. The server keeps the mark as a 512 px alpha mask made from brand/icon.svg and scales it with fast_image_resize, as there’s no path filling in the image crate. About 27 ms.",
      ],
      [
        "etch-corner",
        "D2 · C with the mark in the corner",
        "not recommended",
        "The same mark at 12 % of the width, in the bottom right. About 27 ms.",
      ],
    ];
    const small = (how) =>
      `<div class="cc-v-small"><span class="cc-v-at">At the phone grid’s width (170 px) and a playlist row’s (64 px):</span>${keys
        .map(
          (k) =>
            `<span class="cc-v-170">${variantCover(how, k, false)}</span><span class="cc-v-64">${variantCover(how, k, true)}</span>`,
        )
        .join("")}</div>`;
    return `<div class="cc-variants">${ways
      .map(
        ([how, name, tag, line]) =>
          `<section class="cc-sheet cc-variant"><h2>Lights · ${name}${tag ? ` <span>(${tag})</span>` : ""}</h2><p>${line}</p><div class="cc-sheet-row cc-eight">${keys
            .map((k, i) => sheetCard(SAMPLE_NAMES[i], variantCover(how, k, false), "Collection"))
            .join("")}${keys
            .map((k, i) => sheetCard(SAMPLE_NAMES[i], variantCover(how, k, true), "Playlist"))
            .join("")}</div>${small(how)}</section>`,
      )
      .join("")}</div>`;
  }
  // A library's grid of twelve for judging an empty cover in context: nine
  // real automatic covers and three empty ones, sorted in by name.
  const CONTEXT_EMPTIES = ["Shelved for Later", "Rainy Sundays", "New This Winter"];
  const MORE_EMPTIES = [...CONTEXT_EMPTIES, "Kept for Summer", "One More Watch", "Holiday Queue"];
  function contextGrid(how, keys, empties = CONTEXT_EMPTIES) {
    const real = visible()
      .filter((c) => c.library === "library" && !c.poster && allOf(c).length)
      .sort((a, b) => a.name.localeCompare(b.name))
      .slice(0, 12 - empties.length);
    const cards = [
      ...real.map((c) => [
        c.name,
        `<span class="entry">${coverArt(c, "", "quad")}<strong>${esc(c.name)}</strong><small>${plural(allOf(c).length, "film")}</small></span>`,
      ]),
      ...empties.map((n, i) => [
        n,
        `<span class="entry">${variantCover(how, keys[i], false)}<strong>${n}</strong><small>0 films</small></span>`,
      ]),
    ].sort((a, b) => a[0].localeCompare(b[0]));
    return [cards.length, `<div class="grid cl-tab">${cards.map(([, html]) => html).join("")}</div>`];
  }
  // E: C1's lights, strength, fields, grain and blur, without the glass:
  // drawn as any card is, against C1, in a grid and as Jellyfin's apps
  // show a picture, on black and on white.
  function glassOrNot() {
    const keys = sampleKeys();
    const pair = [
      ["pane-q1", "C1 · Quiet, on glass", "The pane: bright edge, bevel, sheen, inner shadow.", ""],
      [
        "bare-q1",
        "E · C1 without the glass",
        "The same lights, strength, fields, grain and blur, and no glass: its edge is a Q cover’s, the card’s radius and small shadow, nothing drawn on the picture. About 20 ms.",
        "",
      ],
      [
        "bare-q1-lift",
        "E′ · E with its fields lifted",
        "E with the four fields a step lighter (#2a4337, #3a2d42, #25364b, #413322), so its edge holds on a black page: 1.6–2:1 against black, from 1.3–1.5:1. Nothing drawn at the edge. About 20 ms.",
        "",
      ],
    ];
    const q =
      visible().find((c) => c.library === "library" && !c.poster && allOf(c).length >= 4) ||
      visible().find((c) => !c.poster && allOf(c).length);
    const cut = (bg, label) =>
      `<div class="cc-jf-page cc-jf-${bg}"><span class="cc-jf-label">${label}</span>${[
        ...(q ? [["Q cover", coverArt(q, "cc-jf", "quad")]] : []),
        ...pair.flatMap(([how, name]) =>
          keys
            .slice(0, 2)
            .map((k) => [
              name.split(" · ")[0],
              variantCover(how, k, false).replace('class="cover ', 'class="cover cc-jf '),
            ]),
        ),
      ]
        .map(([n, html]) => `<figure>${html}<figcaption>${n}</figcaption></figure>`)
        .join("")}</div>`;
    return `<div class="cc-glass"><div class="cc-glass-levels">${pair
      .map(
        ([how, name, line, tag]) =>
          `<section class="cc-sheet cc-variant"><h2>Glass or not · ${name}${tag ? ` <span>(${tag})</span>` : ""}</h2><p>${line}</p><div class="cc-sheet-row cc-eight">${keys
            .map((k, i) => sheetCard(SAMPLE_NAMES[i], variantCover(how, k, false), "Collection"))
            .join("")}${keys
            .map((k, i) => sheetCard(SAMPLE_NAMES[i], variantCover(how, k, true), "Playlist"))
            .join("")}</div></section>`,
      )
      .join("")}</div>${pair
      .map(([how, name]) => {
        const [n, html] = contextGrid(how, keys);
        return `<section class="cc-sheet cc-glass-grid"><h2>In a library’s grid · ${name}</h2><p>${n} collections, ${CONTEXT_EMPTIES.length} of them empty.</p>${html}</section>`;
      })
      .join(
        "",
      )}<section class="cc-sheet cc-glass-cutout"><h2>As Jellyfin’s apps show it</h2><p>The server’s picture alone, with the small rounding an app gives it and no shadow, beside a Q cover, on a black page and on a white one. E′ is the smallest fix for E’s edge on black.</p>${cut("black", "Black page")}${cut("white", "White page")}</section></div>`;
  }
  // F: E′ in Bosh's own palette, beside E′: every pair, then a library's
  // grid with three empty collections and with six, then as Jellyfin's apps
  // show it.
  function boshPalette() {
    const keys = sampleKeys();
    const idOf = (i) => `0193a1c2-7e4f-7b3a-9c1d-${String(i).padStart(12, "0")}`;
    // One id for each pair, for the sheet; three on different fields for
    // the first grid; six ids in a row, whatever pairs they land on, for the
    // second.
    const perPair = BOSH_PAIRS.map((_, p) => {
      let i = 4;
      while (pairOf(idOf(i)) !== p) i++;
      return idOf(i);
    });
    const fieldOf = (k) => BOSH_PAIRS[pairOf(k)][1];
    const three = [];
    for (let i = 4; three.length < 3 && i < 256; i++)
      if (!three.some((k) => fieldOf(k) === fieldOf(idOf(i)))) three.push(idOf(i));
    const six = [4, 5, 6, 7, 8, 9].map(idOf);
    const ways = [
      [
        "bare-q1-lift",
        "E′ · As last round",
        "The four fields and lights from before: violet, blue, orange and green.",
        "",
      ],
      [
        "bare-q1-lift-bosh",
        "F · E′ in Bosh’s palette",
        `E′ exactly (no glass, the same strength, softness, grain and edge), its colors from Bosh’s own palette only, never a profile’s theme, as the server draws one picture for everyone. ${BOSH_PAIRS.length} pairs, each a field (forest, moss, sky, sand or heather: dark tokens, or night tinted toward a light; 1.6–1.9:1 against black) and two lights (spring, accent, sky, sand, heather, and gold: caution’s dark value); the id picks one, from the hash that places the lights, taken over the id followed by “:pair”.`,
        "set aside for H",
      ],
    ];
    const sheet = ([how, name, line, tag]) => {
      const ks = how.endsWith("-bosh") ? perPair : keys;
      const names = how.endsWith("-bosh") ? BOSH_PAIRS.map(([n]) => n) : SAMPLE_NAMES;
      return `<section class="cc-sheet cc-variant"><h2>Bosh’s palette · ${name}${tag ? ` <span>(${tag})</span>` : ""}</h2><p>${line}</p><div class="cc-sheet-row">${ks
        .map((k, i) => sheetCard(names[i], variantCover(how, k, false), "Collection"))
        .join("")}</div><div class="cc-sheet-row">${ks
        .map((k, i) => sheetCard(names[i], variantCover(how, k, true), "Playlist"))
        .join("")}</div></section>`;
    };
    const grid = ([how, name], ks, empties, note) => {
      const [n, html] = contextGrid(how, ks, empties);
      return `<section class="cc-sheet cc-bosh-grid"><h2>In a library’s grid · ${name.split(" · ")[0]}, ${empties.length} empty</h2><p>${n} collections, ${empties.length} of them empty${note}.</p>${html}</section>`;
    };
    const q =
      visible().find((c) => c.library === "library" && !c.poster && allOf(c).length >= 4) ||
      visible().find((c) => !c.poster && allOf(c).length);
    const jf = (html) => html.replace('class="cover ', 'class="cover cc-jf ');
    const cut = (bg, label) =>
      `<div class="cc-jf-page cc-jf-${bg}"><span class="cc-jf-label">${label}</span>${[
        ...(q ? [["Q cover", coverArt(q, "cc-jf", "quad")]] : []),
        ...keys.slice(0, 2).map((k) => ["E′", jf(variantCover("bare-q1-lift", k, false))]),
        ...three.map((k) => ["F", jf(variantCover("bare-q1-lift-bosh", k, false))]),
      ]
        .map(([n, html]) => `<figure>${html}<figcaption>${n}</figcaption></figure>`)
        .join("")}</div>`;
    return `<div class="cc-bosh"><div class="cc-bosh-levels">${ways.map(sheet).join("")}</div>${ways
      .map((w) => grid(w, three, CONTEXT_EMPTIES, ""))
      .join("")}${ways
      .map((w) =>
        grid(w, six, MORE_EMPTIES, ", six ids in a row (a typical run: four of the six pairs, two of them twice)"),
      )
      .join(
        "",
      )}<section class="cc-sheet cc-bosh-cutout"><h2>As Jellyfin’s apps show it · E′ and F</h2><p>The picture alone, a small rounding and no shadow, beside a Q cover, on a black page and on a white one.</p>${cut("black", "Black page")}${cut("white", "White page")}</section></div>`;
  }
  // H: one empty cover for every empty collection, and one square for every
  // empty playlist; the name under the card tells them apart. No id, so the
  // server has no drawing to do for one.
  const BEST_H = "h1";
  function sharedEmpty(how, square) {
    return `<span class="cover collection-cover cc-auto cc-empty cc-v cc-v-is-bare cc-h cc-${how}${square ? " cc-sq" : ""}"><span class="cc-h-art"></span><span class="cc-v-grain"></span></span>`;
  }
  function sharedEmpties() {
    const sketches = [
      [
        "h1",
        "H1 · A low glow",
        "A deep forest night (#1e382d, 1.66:1 against black), the grain, and one low, soft glow of spring rising from below the card’s foot.",
      ],
      [
        "h2",
        "H2 · A band from the ticket",
        "The same night with a faint band along the ticket’s outline, far larger than the card and cropped to one notched side and a corner.",
      ],
      [
        "h3",
        "H3 · An empty frame",
        "The flat night with the grain and a faint hairline frame set in from the edge, like an empty frame or a screen before the film.",
      ],
    ];
    const keys = sampleKeys();
    const names = SAMPLE_NAMES;
    const sheet = ([how, name, line]) =>
      `<section class="cc-sheet cc-variant"><h2>One shared empty cover · ${name}${how === BEST_H ? " <span>(recommended)</span>" : ""}</h2><p>${line} No text, no glass, a Q card’s edge and shadow. The same picture on every empty collection, so four in a row look alike; only the names differ.</p><div class="cc-sheet-row cc-eight">${names
        .map((n) => sheetCard(n, sharedEmpty(how, false), "Collection"))
        .join("")}${names.map((n) => sheetCard(n, sharedEmpty(how, true), "Playlist")).join("")}</div></section>`;
    const grid = (empties) => {
      const [n, html] = contextGrid(BEST_H, keys, empties);
      return `<section class="cc-sheet cc-shared-grid"><h2>In a library’s grid · ${BEST_H.toUpperCase()}, ${empties.length} empty</h2><p>${n} collections, ${empties.length} of them empty, every one the same picture.</p>${html}</section>`;
    };
    const q =
      visible().find((c) => c.library === "library" && !c.poster && allOf(c).length >= 4) ||
      visible().find((c) => !c.poster && allOf(c).length);
    const jf = (html) => html.replace('class="cover ', 'class="cover cc-jf ');
    const cut = (bg, label) =>
      `<div class="cc-jf-page cc-jf-${bg}"><span class="cc-jf-label">${label}</span>${[
        ...(q ? [["Q cover", coverArt(q, "cc-jf", "quad")]] : []),
        ...sketches.map(([how]) => [how.toUpperCase(), jf(sharedEmpty(how, false))]),
        [`${BEST_H.toUpperCase()}, square`, jf(sharedEmpty(BEST_H, true))],
      ]
        .map(([n, html]) => `<figure>${html}<figcaption>${n}</figcaption></figure>`)
        .join("")}</div>`;
    return `<div class="cc-shared"><div class="cc-shared-levels">${sketches.map(sheet).join("")}</div>${grid(CONTEXT_EMPTIES)}${grid(MORE_EMPTIES)}<section class="cc-sheet cc-shared-cutout"><h2>As Jellyfin’s apps show it · H1, H2 and H3</h2><p>The picture alone, a small rounding and no shadow, beside a Q cover, on a black page and on a white one.</p>${cut("black", "Black page")}${cut("white", "White page")}</section></div>`;
  }
  // C made quieter, the pane unchanged: C1 quiet, C2 quieter, C3
  // near-still;
  // each beside the same four, then in a library's grid of twelve, three of
  // them empty, the rest real automatic covers.
  function quietPane() {
    const keys = sampleKeys();
    const levels = [
      [
        "pane-q1",
        "C1 · Quiet",
        "",
        "The lights at about half strength (mixed toward black in OKLab, so screened onto the field they fade evenly): clearly colored, softer and less saturated. Fields lighter than A’s near-black. The same pane and grain. About 25 ms.",
      ],
      ["pane-q2", "C2 · Quieter", "", "Mostly the field, the lights a low glow (about a third). About 25 ms."],
      [
        "pane-q3",
        "C3 · Near-still",
        "",
        "Barely tinted glass: a hint of where the lights fall (about a sixth). About 25 ms.",
      ],
    ];
    const empties = CONTEXT_EMPTIES;
    const grid = (how) => contextGrid(how, keys);
    return `<div class="cc-quiet"><div class="cc-quiet-levels">${levels
      .map(
        ([how, name, tag, line]) =>
          `<section class="cc-sheet cc-variant cc-quiet-level"><h2>Quiet pane · ${name}${tag ? ` <span>(${tag})</span>` : ""}</h2><p>${line}</p><div class="cc-sheet-row cc-eight">${keys
            .map((k, i) => sheetCard(SAMPLE_NAMES[i], variantCover(how, k, false), "Collection"))
            .join("")}${keys
            .map((k, i) => sheetCard(SAMPLE_NAMES[i], variantCover(how, k, true), "Playlist"))
            .join("")}</div></section>`,
      )
      .join("")}</div>${levels
      .map(
        ([how, name]) =>
          `<section class="cc-sheet cc-quiet-grid"><h2>In a library’s grid · ${name}</h2><p>${grid(how)[0]} collections, ${empties.length} of them empty.</p>${grid(how)[1]}</section>`,
      )
      .join("")}</div>`;
  }
  // The empty cover, each way, on each of the four fields.
  function emptySheet() {
    const keys = sampleKeys();
    const names = SAMPLE_NAMES;
    const ways = [
      [
        "aurora",
        "Two lights",
        "chosen",
        "Two soft lights in the field’s hues, placed by the collection’s id so no two match, and no text at all, so no language is treated worse than another. The server makes it, so Jellyfin’s apps show it too; the name is under the card.",
      ],
      [
        "spotlight",
        "Spotlight",
        "",
        "A beam from above onto an empty stage, the name in its pool of light: nothing showing yet.",
      ],
      ["title", "Title card", "", "The name at the foot in the display face, under a hairline."],
      ["dashed", "Dashed frames (first)", "", "The four cells dashed, as first drawn."],
    ];
    const square = `<section class="cc-sheet cc-empties"><h2>Empty · Two lights, a playlist</h2><p>An empty playlist’s: the same, square.</p><div class="cc-sheet-row">${keys
      .map((k, i) => sheetCard(names[i], emptyCover("quad", k, names[i], "cc-sq", "aurora"), "0 titles"))
      .join("")}</div></section>`;
    return ways
      .map(
        ([how, name, tag, line]) =>
          `<section class="cc-sheet cc-empties"><h2>Empty · ${name}${tag ? ` <span>(${tag})</span>` : ""}</h2><p>${line}</p><div class="cc-sheet-row">${keys
            .map((k, i) =>
              sheetCard(
                names[i],
                emptyCover("quad", k, names[i], "", how) ||
                  `<span class="cover collection-cover cc-auto cc-empty quad n4 tone-${toneOf(k)}">${[0, 1, 2, 3].map((j) => `<span class="cc-card cc-${j}"></span>`).join("")}</span>`,
                "0 films",
              ),
            )
            .join("")}</div></section>`,
      )
      .join("")
      .replace("</section>", `</section>${square}`);
  }
  extraPages.covers = {
    title: () => "Collection covers",
    active: "",
    render() {
      view.className = "library cc-sheet-page";
      view.innerHTML = coverSheet();
    },
  };

  /* ---------- The mockup's panel ---------- */
  const go = (q, h) => `${location.pathname}${q ? `?${q}` : ""}${h}`;
  addMock(
    "Collections and playlists",
    `
  <a href="${go("", "#library/collections")}">Movies → Collections</a>
  <a href="${go("", "#collection/late-night")}">Late Night: smart, different for each person</a>
  <a href="${go("", "#collection/holiday-favorites")}">Brought from Plex as a fixed list</a>
  <a href="${go("", "#collection/trending")}">Kept by a tool</a>
  <a href="${go("", "#collection/animation")}">By hand (More → Change the order)</a>
  <a href="${go("", "#collection/late-night/edit")}">The rule builder</a>
  <a href="${go("", "#collection/late-night/edit/check")}">The rule refused when saved</a>
  <a href="${go("", "#collection/new/library")}">New collection</a>
  <a href="${go("", "#library/recommended")}">Movies → Recommended</a>
  <a href="${go("", "#rows/home")}">Home’s rows</a>
  <a href="${go("", "#rows/library")}">Movies’ rows</a>
  <a href="${go("", "#playlists")}">Playlists</a>
  <a href="${go("", "#playlists/sunday")}">A playlist of films and episodes</a>
  <a href="${go("", "#playlists/unseen-thrillers")}">A smart playlist</a>
  <a href="${go("", "#playlists/new")}">New playlist</a>
  <a href="${go("", "#title/film-521035514")}">A film’s page: In collections, More → Add to a playlist</a>
  <a href="${go("cl=empty", "#playlists")}">No playlists yet</a>
  <a href="${go("cl=nocollections", "#library/collections")}">No collections yet</a>
  <a href="${go("cl=many", "#library/collections")}">Many collections, with a search</a>
  <a href="${go("cl=loading", "#collection/late-night")}">A collection loading</a>
  <a href="${go("cl=error", "#collection/late-night")}">A collection out of date</a>
  <a href="${go("", "#collection/top-unwatched")}">Top Unwatched</a>
  <a href="${go("", "#covers")}">Covers: the arrangements offered</a>
  <a href="${go("sheet=themes", "#covers")}">Covers in every theme</a>
  <a href="${go("cover=strips", "#library/collections")}">Movies → Collections, strips (C)</a>
  <a href="${go("cover=fan3", "#library/collections")}">Movies → Collections, tight fan on its own blur (A3)</a>
  <a href="${go("cover=wings", "#library/collections")}">Movies → Collections, center and wings (E)</a>
  <a href="${go("cover=fan2", "#library/collections")}">Movies → Collections, tight fan (A2)</a>
  <a href="${go("cover=frame2", "#library/collections")}">Movies → Collections, balanced frame (F2)</a>
  <a href="${go("cover=frame", "#library/collections")}">Movies → Collections, framed by the next two (F)</a>
  <a href="${go("cover=quad", "#library/collections")}">Movies → Collections, four whole posters (Q)</a>
  <a href="${go("empty=spotlight", "#library/collections")}">The empty cover as a spotlight</a>
  <a href="${go("empty=title", "#library/collections")}">The empty cover as a title card</a>
  <a href="${go("cover=row3", "#library/collections")}">Movies → Collections, three in a row (G)</a>
  <a href="${go("sheet=perf&cover=fan3", "#covers")}">60 covers, for scrolling (try each ?cover=)</a>
  <a href="${go("", "#collection/oscar-nights")}">A chosen poster and backdrop</a>
  <a href="${go("", "#collection/animation")}">No backdrop: the plain head</a>
  <a href="${go("", "#collection/shelved")}">An empty collection</a>
  <a href="${go("art=poster", "#collection/oscar-nights")}">Choose artwork: Poster</a>
  <a href="${go("art=chosen", "#collection/oscar-nights")}">Choose artwork: a film’s poster chosen</a>
  <a href="${go("art=backdrop", "#collection/oscar-nights")}">Choose artwork: Backdrop</a>
  <a href="${go("art=link", "#collection/oscar-nights")}">Choose artwork: from a link</a>
  <a href="${go("art=linkerror", "#collection/oscar-nights")}">Choose artwork: a link that isn’t a picture</a>
  <a href="${go("art=poster", "#collection/holiday-favorites")}">Choose artwork: its poster from Plex</a>
  <p class="mock-note">As Kids: Kids Movies’ collections only, no administrators’ controls, its own playlists.</p>
  <button type="button" data-as="kids">See it as Kids</button>
  <button type="button" data-as="alex">See it as Alex (a member)</button>
  <button type="button" data-as="simon">See it as Simon</button>`,
  ).addEventListener("click", (e) => {
    const as = e.target.closest("[data-as]");
    if (!as) return;
    try {
      sessionStorage.setItem("bosh-profile", as.dataset.as);
    } catch {}
    location.reload();
  });
  // Simon hasn't seen most of the thrillers yet, so Late Night has a row's worth.
  if (me.id === "simon")
    ["film-6817876384", "film-6817052242", "film-6830390267", "film-6824669312"].forEach((id) => {
      if (formats[id]) formats[id][0] = "Unwatched";
    });
  // Alex has watched every film Top Unwatched would show: "nothing for this profile".

  if (me.id === "alex")
    films.forEach((f) => {
      if (audience(f[0]) >= 7) formats[f[0]][0] = "Watched";
    });

  // A switch of profile (route() follows it): its own playlists, and nothing
  // left over from the last one's editing.
  function resync() {
    if (mock.profile === me) return;
    loaded[me.id] = [...playlists]; // what the last profile made or deleted stays theirs
    me = mock.profile;
    limited = ["kids", "theo"].includes(me.id);
    loadPlaylists();
    draft = null;
    editingOrder = null;
  }
  const baseRoute = route;
  route = function () {
    resync();
    return baseRoute();
  };
  // Leaving the editor (Cancel, Back, anywhere) drops what wasn't saved.
  renderHooks.push((parts) => {
    if (!["collection", "playlists"].includes(parts[0]) || !(parts.includes("edit") || parts[1] === "new"))
      draft = null;
    if (parts[0] !== "collection" || parts[1] !== editingOrder) editingOrder = null;
  });

  route();
})();
