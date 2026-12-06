// Box sets (catalog.md → Box sets; DESIGN.md → Box sets): a film series as
// TMDB lists it, apart from collections. A movie library's Box sets tab, a
// box set's page with the films the server doesn't have as empty frames, the
// "Part of" strip on a film's page, and the administrators' editor (the
// poster, and hiding it). Loaded after collections.js; everything is inside
// one function so its names can't clash with the other scripts'. The real
// client gets all of this from the server, which has already applied the
// profile's limits.
(() => {
  const esc = escapeText;
  const isTV = () => document.documentElement.classList.contains("tv");
  // Kids and Theo have limits (kids.js); the rest see the whole server.
  const limited = () => ["kids", "theo"].includes(mock.profile.id);
  const P = {
    box: "M3 7.5 12 3l9 4.5v9L12 21l-9-4.5z M3 7.5 12 12l9-4.5 M12 12v9",
    play: "M8 5.5v13l10-6.5z",
    edit: "M4 20h4L19 9l-4-4L4 16z M14 6l4 4",
    hidden:
      "M3 3l18 18 M10.6 6.1A9.8 9.8 0 0 1 12 6c5 0 9 6 9 6a17 17 0 0 1-2.6 3.2 M6.4 7.6C4.2 9.2 3 12 3 12s4 6 9 6c1.4 0 2.7-.4 3.9-1 M10 10a3 3 0 0 0 4 4",
    check: "M5 12.5l4.5 4.5L19 7.5",
    plus: "M12 5v14M5 12h14",
    more: "M5 12h.01M12 12h.01M19 12h.01",
  };
  const ic = (name, cls = "cl-icon") =>
    `<svg class="${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${P[name]}"/></svg>`;
  const plural = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;
  const poss = (name) => (/s$/i.test(name) ? `${esc(name)}’` : `${esc(name)}’s`);
  const film = (id) => films.find((f) => f[0] === id);
  const runtime = (mins) => {
    const h = Math.floor(mins / 60),
      m = mins % 60;
    return h ? `${h} h${m ? ` ${m} min` : ""}` : `${m} min`;
  };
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

  /* ---------- The sample box sets, as TMDB lists them ---------- */
  // Each part: [the work's id here, or null where the server doesn't have it,
  // TMDB's title, the year]. In release order, as TMDB keeps them. `art` and
  // `backdrop` stand in for the set's own poster and backdrop from TMDB (the
  // mockup's stock pictures, lettered as a set's poster is); Toy Story has
  // neither, so its cover is the automatic one, from the films here, and its
  // backdrop its first film's.
  const bsState = new URLSearchParams(location.search).get("bs") || "";
  const sets =
    bsState === "none"
      ? []
      : [
          {
            id: "hunger-games",
            name: "The Hunger Games Collection",
            art: "forest.jpg",
            backdrop: "north.jpg",
            summary:
              "The Hunger Games, from Suzanne Collins’ novels: Panem’s yearly games, and the tributes who won them.",
            parts: [
              ["film-521035514", "The Hunger Games", 2012],
              [null, "The Hunger Games: Catching Fire", 2013],
              [null, "The Hunger Games: Mockingjay – Part 1", 2014],
              [null, "The Hunger Games: Mockingjay – Part 2", 2015],
              ["film-1715087295", "The Hunger Games: The Ballad of Songbirds & Snakes", 2023],
              [null, "The Hunger Games: Sunrise on the Reaping", 2026],
            ],
          },
          {
            id: "home-alone",
            name: "Home Alone Collection",
            art: "city.jpg",
            backdrop: "night.jpg",
            hidden: bsState === "hidden",
            summary: "Kevin McCallister, left behind for the holidays twice, and the burglars who wish he hadn’t been.",
            parts: [
              ["film-344796733", "Home Alone", 1990],
              ["film-581019360", "Home Alone 2: Lost in New York", 1992],
              [null, "Home Alone 3", 1997],
              [null, "Home Alone 4", 2002],
              [null, "Home Sweet Home Alone", 2021],
            ],
          },
          // One film here: only on Toy Story 5's page, never in the tab.
          {
            id: "toy-story",
            name: "Toy Story Collection",
            summary: "Woody, Buzz and the toys who come alive when nobody’s looking.",
            parts: [
              [null, "Toy Story", 1995],
              [null, "Toy Story 2", 1999],
              [null, "Toy Story 3", 2010],
              [null, "Toy Story 4", 2019],
              ["film-6791110621", "Toy Story 5", 2026],
            ],
          },
        ];
  // The poster and backdrop an administrator chose, by box set: a picture,
  // "auto" for the automatic cover over TMDB's poster, or "none" for no
  // backdrop.
  const chosenPoster = {};
  const chosenBackdrop = {};

  // What a profile sees of a box set: the films it may see, and, only for a
  // profile that sees the whole server, the ones the server doesn't have. A
  // limited profile never reads a film it couldn't play, and can't tell a
  // film its limits hide from one that isn't here (catalog.md → Who sees a box set).
  const had = (b, lib) => b.parts.filter(([id]) => id && film(id) && (!lib || lib.items?.some((f) => f[0] === id)));
  const shownParts = (b) => b.parts.filter(([id]) => (id && film(id)) || (!id && !limited()));
  const countLine = (b) =>
    limited() ? plural(had(b).length, "film") : `${had(b).length} of ${plural(b.parts.length, "film")}`;
  // Listed in a library's tab with two of its films there; hidden ones only for administrators.
  const listedIn = (lib) => sets.filter((b) => had(b, lib).length >= 2 && (!b.hidden || mock.admin));
  // Its page answers for a profile that sees one of its films.
  const byId = (id) => sets.find((b) => b.id === id && had(b).length && (!b.hidden || mock.admin));
  const libFor = (b) =>
    accessibleLibraries.find((l) => l.id === "library" && had(b, l).length) ||
    accessibleLibraries.find((l) => l.items && had(b, l).length);
  const sortName = (n) => n.replace(/^(the|a|an) /i, "");
  // Its cover, as a collection's (catalog.md → A box set's cover): the poster
  // an administrator chose; else its own poster from TMDB (lettered with its
  // name, as a set's poster is), where a collection has the one brought from
  // Plex; else the automatic cover, built from the films here that this
  // profile may see: four whole posters, or one on its own blur.
  const tmdbPoster = (b, cls = "") =>
    `<span class="cover bs-art ${cls}"><img src="${b.art}" alt=""><span class="bs-art-name" aria-hidden="true">${esc(b.name)}</span></span>`;
  const autoArt = (b, cls = "") =>
    window.boshAutoCover(
      had(b).map(([id]) => id),
      cls,
    );
  function cover(b, cls = "") {
    const on = chosenPoster[b.id];
    if (on && on !== "auto") return `<span class="cover ${cls}"><img src="${on}" alt=""></span>`;
    return b.art && on !== "auto" ? tmdbPoster(b, cls) : autoArt(b, cls);
  }
  // Its backdrop: the one chosen, else TMDB's, else its first film's here; none when chosen so.
  const backdropOf = (b) => {
    const on = chosenBackdrop[b.id];
    if (on === "none") return "";
    const first = had(b)
      .map(([id]) => window.boshFilmBackdrop(id))
      .find(Boolean);
    if (on === "auto") return first || "";
    return on || b.backdrop || first || "";
  };
  // Its card has ⋯ (not on a TV), as a film's: what its page has.
  window.boxSetPoster = (b) => {
    const card = boxSetEntry(b);
    if (isTV()) return card;
    return `<div class="card">${card}<button type="button" class="card-more" data-bs-card-more="${b.id}" aria-label="More for ${esc(b.name)}" title="More" tabindex="-1">${ic("more")}</button></div>`;
  };
  const boxSetEntry = (b) =>
    `<a class="entry${b.hidden ? " bs-is-hidden" : ""}" href="#box-set/${b.id}" aria-label="${esc(b.name)}, ${countLine(b)}${b.hidden ? ", hidden" : ""}">${cover(b)}<strong>${esc(b.name)}</strong><small>${countLine(b)}</small></a>`;
  // Search finds the ones listed somewhere for the profile.
  window.boshBoxSets = () =>
    sets.filter((b) => !b.hidden && accessibleLibraries.some((l) => l.items && had(b, l).length >= 2));

  /* ---------- A movie library's Box sets tab ---------- */
  function boxSetsTab(lib) {
    if (bsState === "loading")
      return `<div class="cl-skel-grid bs-skel" aria-hidden="true">${'<span class="cl-skel poster"></span>'.repeat(6)}</div><p class="sr-only" role="status">Loading box sets…</p>`;
    const mine = listedIn(lib).sort((a, b) => sortName(a.name).localeCompare(sortName(b.name)));
    const shown = mine.filter((b) => !b.hidden),
      hidden = mine.filter((b) => b.hidden);
    if (!mine.length)
      return emptyState(
        "collection",
        `No box sets in ${lib.name} yet`,
        `When ${lib.name} has two films of a series, they’re gathered here.`,
        `<a href="#${lib.id}">Browse ${esc(lib.name)}</a>`,
      );
    return (
      `<h2 class="sr-only">Box sets</h2><div class="grid bs-tab">${shown.map(window.boxSetPoster).join("")}</div>` +
      (hidden.length
        ? `<section class="bs-hidden-shelf adm"><h2>Hidden</h2><div class="grid bs-tab">${hidden.map(window.boxSetPoster).join("")}</div></section>`
        : "")
    );
  }
  renderHooks.push((parts) => {
    const lib = accessibleLibraries.find((l) => l.id === parts[0] && l.items);
    if (!lib || parts[1] !== "box-sets" || lib.items.length === 0) return;
    view.querySelectorAll(".library-head ~ *").forEach((n) => n.remove());
    view.insertAdjacentHTML("beforeend", boxSetsTab(lib));
  });

  /* ---------- A box set's page ---------- */
  const nextUp = (b) => had(b).find(([id]) => formats[id]?.[0] !== "Watched") || had(b)[0];
  // A film by its own title, without the series' name it begins with: "Catching Fire".
  const ownTitle = (b, title) => {
    const series = b.name.replace(/ Collection$/, "");
    return title.startsWith(series) && title.includes(": ") ? title.slice(title.indexOf(": ") + 2) : title;
  };
  function part([id, title, year], current) {
    if (!id) {
      // Bosh fetches no pictures for films it doesn't have: an empty frame.
      return `<li class="entry bs-missing" aria-label="${esc(title)}, ${year}, not on this server"><span class="cover bs-absent" aria-hidden="true"><svg viewBox="0 0 24 24" focusable="false"><path d="${movieIcon}"/></svg></span><strong aria-hidden="true">${esc(title)}</strong><small aria-hidden="true"><span class="media-meta">${year}</span> · Not here</small></li>`;
    }
    if (current === id)
      return `<li class="entry bs-current" aria-current="page"><span class="cover"><img src="${id}.jpg" alt=""></span><strong>${esc(bareTitle(film(id)[1], year))}</strong><small><span class="media-meta">${year}</span> · This film</small></li>`;
    // Its year, and whether this profile has watched it: the order reads down the years.
    const watched = formats[id]?.[0] === "Watched";
    return `<li><a class="entry" href="#title/${id}" aria-label="${esc(bareTitle(film(id)[1], year))}, ${year}${watched ? ", watched" : ""}"><span class="cover"><img src="${id}.jpg" alt=""></span><strong>${esc(bareTitle(film(id)[1], year))}</strong><small><span class="media-meta">${year}</span>${watched ? " · Watched" : ""}</small></a></li>`;
  }
  // Play as its page has it: from the first film here not watched, named
  // once the person has watched one before it.
  function playOf(b) {
    const mine = had(b),
      next = nextUp(b),
      started = mine.slice(0, mine.indexOf(next)).some(([id]) => formats[id]?.[0] === "Watched");
    return { next, label: started ? `Play ${ownTitle(b, bareTitle(film(next[0])[1], next[2]))}` : "Play" };
  }
  // A box set card's menu: Play, then Edit for administrators. Its page has
  // no Shuffle, no queue items and no Choose artwork (that's in Edit), so
  // neither has this.
  document.addEventListener("click", (e) => {
    const t = e.target.closest?.("[data-bs-card-more]");
    if (!t) return;
    e.preventDefault();
    const b = sets.find((x) => x.id === t.dataset.bsCardMore);
    if (!b || !had(b).length) return; // listed only with two or more here
    const { next, label } = playOf(b);
    window.boshOpenCardMenu(
      t,
      b.name,
      `<a href="#play/${next[0]}/start">${ic("play")}<span>${esc(label)}</span></a>${mock.admin ? `<hr><p class="menu-head">For administrators</p><a href="#box-set/${b.id}/edit">${ic("edit")}<span>Edit<small>Its poster, backdrop and who sees it</small></span></a>` : ""}`,
    );
  });
  function boxSetView(b) {
    const lib = libFor(b),
      mine = had(b),
      shown = shownParts(b);
    const years = shown.map((p) => p[2]),
      span = Math.min(...years) === Math.max(...years) ? `${years[0]}` : `${Math.min(...years)}–${Math.max(...years)}`;
    const mins = mine.reduce((t, [id]) => t + (filmCredits[id]?.minutes || 0), 0);
    // Named only once the person has watched a film before it: then Play goes on with the series.
    const { next, label } = playOf(b);
    const hiddenLine =
      b.hidden && mock.admin
        ? `<div class="cl-source">${ic("hidden")}<p><span class="cl-source-name">Hidden</span> Nobody else sees it. <a href="#box-set/${b.id}/edit">Show it again</a></p></div>`
        : "";
    // Its backdrop behind the head, as a title page's; with none, the plain back link.
    const back = `<a class="back" href="#${lib.id}/box-sets">← ${poss(lib.name)} box sets</a>`;
    const backdrop = backdropOf(b);
    return `<div class="film-banner bs-banner${backdrop ? "" : " poster-only"}">${backdrop ? `<img src="${backdrop}" alt="">` : ""}${back}</div>
  <div class="cl-head">${cover(b, "cl-head-art")}<div class="cl-head-text">
    <h1>${esc(b.name)}</h1>
    <p class="cl-facts">${countLine(b)} <span aria-hidden="true">·</span> <span class="media-meta">${span}</span>${mins ? ` <span aria-hidden="true">·</span> <span class="media-meta">${runtime(mins)}</span>` : ""}</p>
    ${b.summary ? `<p class="cl-summary">${esc(b.summary)}</p>` : ""}${hiddenLine}
    <div class="cl-actions"><a class="action cl-play" href="#play/${next[0]}/start">${ic("play")}${esc(label)}</a>${mock.admin && !isTV() ? `<a class="sheet-secondary" href="#box-set/${b.id}/edit">${ic("edit")}Edit</a>` : ""}</div>
  </div></div>
  <ol class="grid bs-grid" aria-label="${esc(b.name)}, in release order">${shown.map((p) => part(p)).join("")}</ol>`;
  }

  /* ---------- The administrators' editor: its poster and backdrop, and hiding it ---------- */
  // The same choices as a collection's poster and backdrop: TMDB's picture
  // stands where a collection's from Plex does.
  function editorView(b) {
    const own = had(b).map(([id, , year]) => [
      `${id}.jpg`,
      `<img src="${id}.jpg" alt="">`,
      bareTitle(film(id)[1], year),
      "Its film’s poster",
    ]);
    const options = [
      ...(b.art ? [["", tmdbPoster(b), "From TMDB", "Its own poster"]] : []),
      [b.art ? "auto" : "", autoArt(b), "Automatic", "Its films’ posters, kept up to date"],
      ...own,
    ];
    const on = chosenPoster[b.id] || "";
    const firstBackdrop = had(b)
      .map(([id]) => window.boshFilmBackdrop(id))
      .find(Boolean);
    const backdrops = [
      ...(b.backdrop ? [["", `<img src="${b.backdrop}" alt="">`, "From TMDB", "Its own backdrop"]] : []),
      ...(firstBackdrop
        ? [
            [
              b.backdrop ? "auto" : "",
              `<img src="${firstBackdrop}" alt="">`,
              "Automatic",
              "Its first film’s, kept up to date",
            ],
          ]
        : []),
      ["none", `<span class="add-tile cc-no-backdrop">No backdrop</span>`, "None", "The plain head"],
    ];
    const onBackdrop = chosenBackdrop[b.id] || "";
    return `<a class="back" href="#box-set/${b.id}">← ${esc(b.name)}</a>
  <div class="adm bs-editor"><h1>Edit ${esc(b.name)}</h1>
    <p class="bs-ed-lede">Its films and their order follow TMDB.</p>
    <section class="bs-ed-part" aria-labelledby="bs-poster-h"><div class="bs-ed-head"><h2 id="bs-poster-h">Poster</h2><span class="saved-note" id="bs-saved-poster" hidden>${ic("check", "adm-icon")}Saved</span></div>
      <fieldset class="art-grid"><legend class="adm-sr">Poster</legend>${options.map(([src, art, from, what]) => `<label class="art-opt"><input type="radio" name="bs-poster" value="${src}"${src === on ? " checked" : ""}>${art}<span><strong>${esc(from)}</strong><small>${what}</small></span></label>`).join("")}
      <label class="art-opt add"><input type="file" accept="image/*" class="adm-sr"><span class="add-tile">${ic("plus")}Add a picture</span><span><strong>From this computer</strong><small>JPEG, PNG or WebP</small></span></label></fieldset>
    </section>
    <section class="bs-ed-part" aria-labelledby="bs-backdrop-h"><div class="bs-ed-head"><h2 id="bs-backdrop-h">Backdrop</h2><span class="saved-note" id="bs-saved-backdrop" hidden>${ic("check", "adm-icon")}Saved</span></div>
      <fieldset class="art-grid art-backdrop"><legend class="adm-sr">Backdrop</legend>${backdrops.map(([src, art, from, what]) => `<label class="art-opt"><input type="radio" name="bs-backdrop" value="${src}"${src === onBackdrop ? " checked" : ""}>${art}<span><strong>${esc(from)}</strong><small>${what}</small></span></label>`).join("")}
      <label class="art-opt add"><input type="file" accept="image/*" class="adm-sr"><span class="add-tile">${ic("plus")}Add a picture</span><span><strong>From this computer</strong><small>JPEG, PNG or WebP</small></span></label></fieldset>
    </section>
    <section class="bs-ed-part" aria-labelledby="bs-show-h"><div class="bs-ed-head"><h2 id="bs-show-h">Who sees it</h2><span class="saved-note" id="bs-saved-show" hidden>${ic("check", "adm-icon")}Saved</span></div>
      <div class="switch-row"><label class="switch"><input type="checkbox" data-bs-show${b.hidden ? "" : " checked"} aria-describedby="bs-show-hint"><span class="track"></span>Show this box set</label>
      <p class="hint" id="bs-show-hint">When it’s off, nobody sees it. Its films stay.</p></div>
    </section>
  </div>`;
  }
  document.addEventListener("change", (e) => {
    const t = e.target,
      b = sets.find((x) => location.hash.startsWith(`#box-set/${x.id}/edit`));
    if (!b) return;
    if (t.name === "bs-poster") {
      chosenPoster[b.id] = t.value || undefined;
      view.querySelector("#bs-saved-poster").hidden = false;
      say("Poster saved.");
    }
    if (t.name === "bs-backdrop") {
      chosenBackdrop[b.id] = t.value || undefined;
      view.querySelector("#bs-saved-backdrop").hidden = false;
      say("Backdrop saved.");
    }
    if (t.matches("[data-bs-show]")) {
      b.hidden = !t.checked;
      view.querySelector("#bs-saved-show").hidden = false;
      say(b.hidden ? "Hidden. Saved." : "Shown. Saved.");
    }
  });

  const nothingHere = () => {
    document.title = "Bosh · Nothing here";
    view.className = "library";
    view.innerHTML = emptyState(
      "search",
      "Nothing here",
      "This address doesn’t lead to anything in your libraries. Search for what you were after, or go back Home.",
      '<a class="empty-action" href="#home">Go to Home</a>',
      "h1",
    );
  };
  extraPages["box-set"] = {
    title: (parts) => `${byId(parts[1])?.name || "Nothing here"}${parts[2] === "edit" ? " · Edit" : ""}`,
    get active() {
      const b = byId(location.hash.split("/")[1]);
      return b ? libFor(b).id : "";
    },
    render(parts) {
      const b = byId(parts[1]);
      view.className = "library cl-page bs-page";
      if (!b || (parts[2] === "edit" && (!mock.admin || isTV()))) return nothingHere();
      if (bsState === "loading") {
        view.innerHTML = `<div class="cl-head" aria-hidden="true"><span class="cl-skel poster cl-head-art"></span><div class="cl-head-text"><span class="cl-skel line w60 tall"></span><span class="cl-skel line w30"></span><span class="cl-skel line w80"></span></div></div><div class="cl-skel-grid" aria-hidden="true">${'<span class="cl-skel poster"></span>'.repeat(6)}</div><p class="sr-only" role="status">Loading…</p>`;
        return;
      }
      view.innerHTML = parts[2] === "edit" ? editorView(b) : boxSetView(b);
    },
  };

  /* ---------- A film's page: Part of the box set ---------- */
  // Below its details: the box set's films this server has, in release order,
  // this one marked. With no other film here, one line that opens the box set.
  renderHooks.push((parts) => {
    if (parts[0] !== "title" || !film(parts[1])) return;
    const b = sets.find((x) => !x.hidden && x.parts.some(([id]) => id === parts[1]));
    if (!b) return;
    const mine = had(b);
    if (mine.length < 2 && limited()) return; // nothing else of it for this profile
    const sheet = view.querySelector(".film-sheet");
    if (!sheet) return;
    const row =
      mine.length >= 2 ? `<ol class="poster-row bs-row">${mine.map((p) => part(p, parts[1])).join("")}</ol>` : "";
    sheet.insertAdjacentHTML(
      "afterend",
      `<section class="movie-shelf bs-strip${row ? "" : " alone"}" aria-labelledby="bs-strip-h"><div class="heading"><h2 id="bs-strip-h">Part of <a href="#box-set/${b.id}">${esc(b.name)}</a></h2><p class="bs-strip-count">${countLine(b)}</p></div>${row}</section>`,
    );
    view.querySelectorAll(".bs-row").forEach((r) => shelfObserver.observe(r));
  });

  /* ---------- The mockup's panel ---------- */
  const go = (q, h) => `${location.pathname}${q ? `?${q}` : ""}${h}`;
  addMock(
    "Box sets",
    `
  <a href="${go("", "#library/box-sets")}">Movies → Box sets</a>
  <a href="${go("", "#box-set/hunger-games")}">A box set: 2 of 6 films here</a>
  <a href="${go("", "#box-set/toy-story")}">No TMDB poster or backdrop: the automatic cover, its film’s backdrop</a>
  <a href="${go("", "#title/film-521035514")}">A film’s page: Part of The Hunger Games</a>
  <a href="${go("", "#title/film-6791110621")}">A film’s page: the only film of its set here</a>
  <a href="${go("", "#box-set/hunger-games/edit")}">The editor: poster, backdrop and Show</a>
  <a href="${go("bs=hidden", "#library/box-sets")}">A hidden box set, as an administrator</a>
  <a href="${go("bs=hidden", "#box-set/home-alone")}">A hidden box set’s page</a>
  <a href="${go("bs=none", "#library/box-sets")}">No box sets yet</a>
  <a href="${go("bs=loading", "#box-set/hunger-games")}">A box set loading</a>
  <a href="${go("", "#search/home")}">Search: box sets apart from collections</a>
  <p class="mock-note">As Kids: Kids Movies’ Box sets, only what Kids may watch, no films that aren’t here.</p>
  <button type="button" data-as="kids">See it as Kids</button>
  <button type="button" data-as="simon">See it as Simon</button>`,
  ).addEventListener("click", (e) => {
    const as = e.target.closest("[data-as]");
    if (!as) return;
    try {
      sessionStorage.setItem("bosh-profile", as.dataset.as);
    } catch {}
    location.reload();
  });

  route();
})();
