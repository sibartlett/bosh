// Empty, partial and unhappy states: an empty server, the first scan filling, works without metadata, copies waiting for a match, unavailable works, the server out of reach, signed out elsewhere, a newer server, and loading skeletons.
// Loaded after index.html's script and sample.js; uses their globals.
// Everything is inside one function, so its names can't clash with the
// other feature scripts'. It changes index.html's pages by wrapping its
// helpers (entry, showEntry, filmDetails, showDetails) and by renderHooks.
(() => {
  const state = mock.state;

  // Signed out elsewhere: the next request is refused, and the page goes
  // back to sign-in, which says why.
  if (state === "signedout") {
    location.replace("signin.html#signin/elsewhere");
    return;
  }

  const reduceMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
  const number = (n) => Math.round(n).toLocaleString("en-US");
  const draw = (d, cls = "icon") =>
    `<svg class="${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${d}"/></svg>`;
  const paths = {
    // Unavailable is trouble that isn't the viewer's: the offline icon, as in the player.
    unavailable:
      "M2 8.5a15 15 0 0 1 4.2-2.6 M10 5.1A15 15 0 0 1 22 8.5 M5 12a10 10 0 0 1 3.2-2 M15.6 10.3A10 10 0 0 1 19 12 M8.5 15.5a5 5 0 0 1 6.2-.7 M12 19h.01 M3 3l18 18",
    match: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z M9.6 9.4a2.5 2.5 0 1 1 3.6 2.2c-.7.4-1.2 1-1.2 1.8v.4 M12 17h.01",
    scan: "M3 18V5h6l2 2h10v4 M3 18h8 M17 21a4 4 0 1 0 0-8 4 4 0 0 0 0 8z M20 20l2 2",
    offline:
      "M2 8.5a15 15 0 0 1 4.2-2.6 M10 5.1A15 15 0 0 1 22 8.5 M5 12a10 10 0 0 1 3.2-2 M15.6 10.3A10 10 0 0 1 19 12 M8.5 15.5a5 5 0 0 1 6.2-.7 M12 19h.01 M3 3l18 18",
    online: "M2 8.5a15 15 0 0 1 20 0 M5 12a10 10 0 0 1 14 0 M8.5 15.5a5 5 0 0 1 7 0 M12 19h.01",
    update: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z M12 16V8 M8.5 11.5 12 8l3.5 3.5",
    retry: "M20 11a8 8 0 1 0-2.3 5.7 M20 4v7h-7",
    plus: "M12 5v14M5 12h14",
    play: "M8 5.5v13l10-6.5z",
    file: "M6 3h8l4 4v14H6z M14 3v4h4",
    tv: "M3 7h18v13H3z M8 2l4 5 4-5",
    movie: "M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4",
    library: "M4 4h4v16H4z M10 4h4v16h-4z M16.5 4.5l3.5-1 3 15.5-3.5 1z",
  };
  const live = document.createElement("div");
  live.className = "states-sr";
  live.setAttribute("role", "status");
  const alertRegion = document.createElement("div");
  alertRegion.className = "states-sr";
  alertRegion.setAttribute("role", "alert");
  document.body.append(live, alertRegion);
  const say = (text, region = live) => {
    region.textContent = "";
    setTimeout(() => {
      region.textContent = text;
    }, 60);
  };

  // Each poster's dominant colour, sent with the work so the poster's place
  // shows it before the picture arrives (sample values, from the artwork).
  const coverColors = {
    "film-1338530881": "#898255",
    "film-1440401528": "#908444",
    "film-1538251548": "#777680",
    "film-1592867461": "#ca9995",
    "film-1715087295": "#643d40",
    "film-1817243265": "#796855",
    "film-1880810604": "#424f50",
    "film-1886871755": "#6e6282",
    "film-1895068395": "#876c56",
    "film-1896844187": "#bfc9c5",
    "film-286621192": "#b5b9a9",
    "film-344796733": "#7b6c4c",
    "film-521035514": "#5f373b",
    "film-581019360": "#9c4040",
    "film-6779829484": "#c46138",
    "film-6786409023": "#715e52",
    "film-6788867495": "#8c8266",
    "film-6791110621": "#c0c2a6",
    "film-6793590242": "#653130",
    "film-6800063149": "#7f6f50",
    "film-6801608783": "#795e62",
    "film-6803706922": "#4e2d1a",
    "film-6805025142": "#d5ada0",
    "film-6805267689": "#5a4926",
    "film-6805950597": "#9f9799",
    "film-6807575287": "#6b3a18",
    "film-6808034868": "#342b30",
    "film-6808370288": "#514932",
    "film-6817052242": "#34241c",
    "film-6817876384": "#2e637d",
    "film-6818253143": "#413f27",
    "film-6821732138": "#6e3f2a",
    "film-6822549451": "#786056",
    "film-6824669312": "#4a2921",
    "film-6825120884": "#5c4237",
    "film-6830390267": "#3e2f21",
    "shows/slow-horses/poster.jpg": "#969690",
    "shows/ted-lasso/poster.jpg": "#846d65",
    "shows/silo/poster.jpg": "#3e3c2a",
    "shows/shrinking/poster.jpg": "#9babab",
    "shows/dark-matter/poster.jpg": "#41301b",
    "shows/stick/poster.jpg": "#a4aea9",
    "shows/widows-bay/poster.jpg": "#35243a",
    "shows/last-seen/poster.jpg": "#7c7d63",
  };

  // ---- Works the scanner found but couldn't (or hasn't yet) described ----
  // Movies waiting for a match or for their details, browsable under the
  // title from their path; a show waiting for a match, with its episodes.
  const raws = new Map();
  for (const item of serverSample.noMetadata) raws.set(item.id, { ...item, kind: "fetching" });
  for (const item of serverSample.needsMatch)
    raws.set(item.id, {
      id: item.id,
      library: item.library,
      title: item.parsed.title,
      year: item.parsed.year,
      path: item.path,
      alike: item.alike,
      kind: "match",
    });
  const fileName = (path) => path.split("/").pop();
  const resolutionOf = (path) => (/2160p|4k/i.test(path) ? "4K" : /720p/i.test(path) ? "720p" : "1080p");
  if (state !== "empty") {
    for (const raw of raws.values()) {
      if (raw.library === "shows") {
        shows.push({
          id: raw.id,
          title: raw.title,
          raw: true,
          genres: [],
          rating: "",
          description: "",
          poster: "",
          backdrop: {},
          seasons: [
            {
              number: 1,
              episodes: Array.from({ length: (raw.alike || 0) + 1 }, (_, i) => [
                i + 1,
                `Episode ${i + 1}`,
                null,
                "",
                "",
                null,
              ]),
            },
          ],
        });
      } else {
        films.push([raw.id, raw.title, raw.year, undefined, ""]);
        formats[raw.id] = ["Unwatched", resolutionOf(raw.path), "SDR"];
      }
    }
    shows.sort((a, b) => a.title.localeCompare(b.title));
  }
  const unavailable = new Set(serverSample.unavailable);
  const offlineLocation = serverSample.libraries.flatMap((l) => l.locations).find((l) => !l.online);
  const clock = (iso) =>
    new Intl.DateTimeFormat("en-US", { timeStyle: "short", timeZone: "UTC" }).format(new Date(iso + "Z"));

  // ---- The poster placeholder: missing art, the kind's icon (index.html) ----
  // Bosh's ticket mark, drawn as a line, for works the scan has just let in.
  const ticketMark =
    "M3 6h18v3.75a2.25 2.25 0 0 0 0 4.5V18H3v-3.75a2.25 2.25 0 0 0 0-4.5z M12 7.5c-.375 2.625-1.5 3.75-4.125 4.5 2.625.375 3.75 1.875 4.125 4.5.75-2.625 1.875-4.125 4.125-4.5-2.25-.75-3.375-1.875-4.125-4.5z";
  // No title or year on it: they're under the card, or beside it on a page.
  function placeholderArt(symbol = movieIcon) {
    return `<span class="missing-glow"></span><span class="missing-grain"></span>${draw(symbol, symbol === ticketMark ? "missing-icon ticket" : "missing-icon")}`;
  }
  const badge = (kind) =>
    kind === "match"
      ? `<span class="state-badge match">${draw(paths.match)}Not matched</span>`
      : kind === "unavailable"
        ? `<span class="state-badge unavailable">${draw(paths.unavailable)}Unavailable</span>`
        : "";
  // Only administrators can match a work, so watchers see one waiting for a
  // match as a work whose details are on the way.
  const forViewer = (kind) => (kind === "match" && !mock.admin ? "fetching" : kind);
  function placeholderEntry({ id, title, year, kind, show }) {
    kind = forViewer(kind);
    const note = kind === "match" ? "Not matched yet" : kind === "arriving" ? "Just found" : "Details on the way";
    const href = show ? `#show/${id}` : `#title/${id}`;
    return `<a class="entry is-raw" href="${href}" data-work="${id}">
    <span class="cover placeholder missing-art" aria-hidden="true">${placeholderArt(kind === "arriving" ? ticketMark : show ? paths.tv : movieIcon)}${badge(kind)}</span>
    <strong>${escapeText(title)}</strong> <small>${year ? `<span class="media-meta">${year}</span>` : ""}${kind === "match" ? "" : (year ? " · " : "") + note}</small>${unseen(kind === "match" && note)}</a>`;
  }

  // ---- Home's status strip while moving in from Plex ----
  window.boshHomeStrip = ({ kind, icon, lead, parts, go }) =>
    `<section class="home-strip is-${kind}" aria-labelledby="home-strip-h" data-move="1">
      <span class="home-strip-icon">${draw(icon, "")}</span>
      <div class="home-strip-body"><h2 class="home-strip-lead" id="home-strip-h">${lead}</h2><span class="home-strip-rest">${parts.filter(Boolean).join("")}</span></div>
      ${go ? `<a class="home-strip-go${go.primary ? " is-primary" : ""}" href="${go.href}">${go.text}</a>` : ""}
    </section>`;
  window.boshStripPaths = paths;

  // ---- Loading: skeletons, then posters on their colour, then the pictures ----
  let loaded = state !== "loading",
    revealing = false;

  // ---- The first scan, while it fills the libraries ----
  const scan = state === "filling" ? startScan() : null;
  // A move from Plex puts the scan it waits on in its own strip (moving-in.js).
  window.boshScanStrip = scan ? scan.stripScan : null;
  window.boshFirstScanActive = scan?.active;

  // Posters: the colour first, a mark where the work can't play, and the
  // placeholder where there's no artwork yet.
  // The tight fan's field takes its front poster's colour (collections.js).
  window.boshCoverColor = (id) => coverColors[id];
  const baseEntry = entry;
  entry = function (film) {
    if (!film) return "";
    const [id, title, year] = film;
    const raw = raws.get(id);
    if (raw) return placeholderEntry({ id, title, year, kind: raw.kind });
    if (scan && !scan.fetched(id))
      return placeholderEntry({ id, title: scan.parsedTitle(film), year, kind: "arriving" });
    return decorate(baseEntry(film), id, coverColors[id], unavailable.has(id));
  };
  const baseShowEntry = showEntry;
  showEntry = function (show) {
    const raw = raws.get(show.id);
    if (raw) return placeholderEntry({ id: show.id, title: show.title, year: raw.year, kind: raw.kind, show: true });
    if (scan && !scan.fetched(show.id))
      return placeholderEntry({ id: show.id, title: show.title, year: show.year, kind: "arriving", show: true });
    return decorate(baseShowEntry(show), show.id, coverColors[show.poster], false);
  };
  function decorate(html, id, color, isUnavailable) {
    const cls = isUnavailable ? "cover is-unavailable" : "cover";
    html = html.replace(
      '<span class="cover">',
      `<span class="${cls}"${isUnavailable ? ' aria-hidden="true"' : ""}${color ? ` style="--cover:${color}"` : ""}>`,
    );
    if (revealing) html = html.replace('<img alt=""', '<img alt="" class="reveal"');
    html = html.replace(/ data-work="[^"]*"/, "").replace('<a class="entry"', `<a class="entry" data-work="${id}"`);
    if (isUnavailable) {
      const close = html.indexOf("</span>");
      html = html.slice(0, close) + badge("unavailable") + html.slice(close);
      // The badge is drawn; its word is read after the title.
      html = html.replace("</a>", `${unseen("Unavailable")}</a>`);
    }
    return html;
  }

  // A work's page: the placeholder page for works without details, and Play
  // that can't start for an unavailable one.
  const baseFilmDetails = filmDetails;
  filmDetails = function (film) {
    const raw = raws.get(film[0]);
    if (raw) return rawPage({ ...raw, kind: forViewer(raw.kind) });
    if (scan && !scan.fetched(film[0]))
      return rawPage({
        id: film[0],
        title: scan.parsedTitle(film),
        year: film[2],
        kind: "fetching",
        library: "library",
        path: `/volume1/media/Movies/${film[1]}/${film[1].replace(/[^\w]+/g, ".")}.mkv`,
      });
    return baseFilmDetails(film);
  };
  const baseShowDetails = showDetails;
  showDetails = function (show, season) {
    const raw = raws.get(show.id);
    if (raw) return rawPage({ ...raw, kind: forViewer(raw.kind) }, show);
    if (scan && !scan.fetched(show.id))
      return rawPage(
        {
          id: show.id,
          title: show.title,
          year: show.year,
          kind: "fetching",
          library: "shows",
          path: `/volume1/media/TV/${show.title}/Season 1/${show.title}.S01E01.mkv`,
        },
        show,
      );
    return baseShowDetails(show, season);
  };
  // A work shown as a placeholder: waiting for a match, its details on the
  // way, or just found by the first scan. Its card's ⋯ holds what its page has.
  window.boshPlaceholderKind = (id) => raws.get(id)?.kind || (scan && !scan.fetched(id) ? "arriving" : null);
  // The name its card shows: from the path, as Bosh has nothing else yet.
  window.boshPlaceholderTitle = (id) => {
    if (raws.get(id)) return raws.get(id).title;
    const film = scan && !scan.fetched(id) && films.find((f) => f[0] === id);
    return film ? scan.parsedTitle(film) : null;
  };
  function rawPage(raw, show) {
    const isShow = raw.library === "shows";
    const library = accessibleLibraries.find((l) => l.id === raw.library) || { id: "library", name: "Movies" };
    const what = isShow ? "show" : raw.path.includes("Home videos") ? "video" : "movie";
    const notice =
      raw.kind === "match"
        ? `<strong>Not matched yet.</strong> Bosh couldn't tell which ${what} this is, so it shows the name from ${isShow ? "its folder" : "its file"}. It plays like any other.${mock.admin ? ` Choose the match from More, or with the others in <a href="#settings/libraries/match">Needs a match</a>.` : ""}`
        : `<strong>Details on the way.</strong> Bosh is fetching this ${possessive(what)} poster and summary. It plays already.`;
    const episodes = show
      ? `<section class="episodes raw-episodes" aria-labelledby="raw-episodes-title"><div class="episodes-head"><h2 id="raw-episodes-title">Season ${show.seasons[0].number}</h2></div>
    <ol>${show.seasons[0].episodes.map((ep) => `<li><button class="raw-episode" data-play="${raw.id}/1/${ep[0]}/start" aria-label="Play episode ${ep[0]}">${draw(paths.play, "icon play-glyph")}<span class="episode-number">${ep[0]}</span><span>Episode ${ep[0]}</span>${mock.admin ? `<small>${escapeText(fileName(raw.path).replace("E01", "E" + String(ep[0]).padStart(2, "0")))}</small>` : ""}</button></li>`).join("")}</ol></section>`
      : "";
    const facts = [
      raw.year ? `<span class="media-meta">${raw.year}</span>` : "",
      `<span>Named from its ${isShow ? "folder" : "file"}</span>`,
    ]
      .filter(Boolean)
      .join('<span aria-hidden="true">·</span>');
    return `<div class="film-banner poster-only"><a href="#${library.id}" class="back">← ${escapeText(library.name)}</a></div>
  <section class="film-sheet raw-sheet">
  <aside class="sheet-side"><span class="sheet-poster cover placeholder missing-art" aria-hidden="true">${placeholderArt(scan ? ticketMark : isShow ? paths.tv : movieIcon)}</span>
   <dl>${mock.admin ? `<dt>${isShow ? "Folder" : "File"}</dt><dd class="raw-path">${escapeText(isShow ? raw.path.split("/").slice(0, -2).join("/") : fileName(raw.path)).replace(/\//g, "/<wbr>")}</dd>` : ""}<dt>${isShow ? "Episodes" : "Copy"}</dt><dd>${isShow ? (show ? show.seasons[0].episodes.length : "Some") : resolutionOf(raw.path)}</dd></dl></aside>
  <div class="sheet-main"><div class="sheet-info"><h1>${escapeText(raw.title)}</h1><div class="sheet-facts">${facts}</div></div>
  <div class="sheet-actions"><button class="action" data-play="${raw.id}"><i></i>${isShow ? "Play episode 1" : "Play"}</button>
  <button class="sheet-secondary" data-save-film="${raw.id}" aria-pressed="${myList.has(raw.id)}">${listLabel(myList.has(raw.id))}</button></div>
  <div class="state-notice${raw.kind === "match" ? " is-match" : ""}">${draw(raw.kind === "match" ? paths.match : paths.scan)}<p>${notice}</p></div>
  </div></section>${episodes}`;
  }

  // Unavailable: Play can't start, and the page says why, in the server's words:
  // its folder is offline, or (?missing) its files are missing from a folder
  // that's there, held as so many went at once. An administrator can forget them.
  const missingFiles = new URLSearchParams(location.search).has("missing");
  const heldLocation = serverSample.libraries.flatMap((l) => l.locations).find((l) => l.missing);
  function unavailableNotice() {
    const owner = escapeText(
      (Object.values(sampleProfiles).find((p) => p.role === "Owner") || { name: "Whoever runs this server" }).name,
    );
    const where = missingFiles
      ? mock.admin && heldLocation
        ? `Its files are missing from <span class="raw-path">${escapeText(heldLocation.path)}</span>.`
        : `Its files are missing. ${owner}, who runs this server, can bring it back.`
      : mock.admin && offlineLocation
        ? `Its files are in <span class="raw-path">${escapeText(offlineLocation.path)}</span>, which the server hasn't been able to reach since ${clock(offlineLocation.offlineSince)}.`
        : `Its files are in a folder the server can't reach right now. ${owner}, who runs this server, can bring it back.`;
    const removed = missingFiles
      ? "Nothing has been removed: it plays again if they're put back."
      : "Nothing has been removed: it plays again when the folder is back.";
    return `<div class="state-notice is-unavailable" id="unavailable-note">${draw(paths.unavailable)}<div><p><strong>Can't play right now.</strong> ${where} ${removed}</p>
  <p class="notice-actions"><button type="button" class="notice-button" data-retry-play>${draw(paths.retry)}Try again</button>${mock.admin ? '<button type="button" class="btn quiet danger" data-forget-title>Forget files…</button><a href="#settings/libraries">See the location in Settings</a>' : ""}</p></div></div>`;
  }
  function markUnavailable(id) {
    if (!unavailable.has(id)) return;
    const actions = view.querySelector(".sheet-actions");
    if (!actions || view.querySelector("#unavailable-note")) return;
    for (const button of actions.querySelectorAll("[data-play],.play-where")) {
      button.removeAttribute("data-play");
      button.removeAttribute("popovertarget");
      button.setAttribute("aria-disabled", "true");
      button.setAttribute("aria-describedby", "unavailable-note");
    }
    actions.insertAdjacentHTML("afterend", unavailableNotice());
    view.querySelector(".film-sheet")?.classList.add("has-notice");
  }
  // Buttons marked aria-disabled stay focusable, so they can be found and
  // their reason read, but do nothing.
  view.addEventListener(
    "click",
    (e) => {
      if (e.target.closest('.sheet-actions [aria-disabled="true"]')) {
        e.preventDefault();
        e.stopImmediatePropagation();
        return;
      }
      if (e.target.closest("[data-forget-title]")) {
        const title = view.querySelector("h1")?.textContent || "this title";
        window.boshAdmin?.askFirst({
          title: `Forget the ${missingFiles ? "missing" : "unreachable"} file?`,
          body: `<p>Nothing on disk is touched: Bosh only reads.</p>${missingFiles ? "" : "<p>1 file is in a folder the server can't reach: forget it only if it's gone for good.</p>"}<p>${escapeText(title)} leaves its library. If its files come back, they're scanned as new.</p>`,
          confirm: "Forget 1 file",
          onConfirm: () => say("Forgot 1 file.", alertRegion),
        });
        return;
      }
      const retry = e.target.closest("[data-retry-play]");
      if (retry) {
        retry.setAttribute("aria-busy", "true");
        retry.disabled = true;
        retry.lastChild.textContent = "Trying…";
        setTimeout(() => {
          retry.removeAttribute("aria-busy");
          retry.disabled = false;
          retry.lastChild.textContent = "Try again";
          say("Still can't play: the folder is still out of reach.", alertRegion);
        }, 1200);
      }
    },
    true,
  );

  // ---- An empty server ----
  function emptyNav() {
    paintDestinations(
      mock.admin
        ? `<a href="#settings/libraries/new" class="nav-add">${draw(paths.plus)}<span class="rail-name">Add a library</span></a>`
        : '<p class="nav-none"><span class="rail-name">None yet</span></p>',
    );
  }
  if (state === "empty") {
    for (const list of [films, shows, accessibleLibraries, playlists, collections]) list.length = 0;
    // Settings reads the server's own lists: a new server has none of them either.
    for (const list of [
      serverSample.libraries,
      serverSample.needsMatch,
      serverSample.noMetadata,
      serverSample.unavailable,
      serverSample.problems || [],
    ])
      list.length = 0;
    emptyNav();
  }
  function emptyHome() {
    return mock.admin
      ? `<section class="empty-state welcome">${draw(paths.library, "")}<h1>Nothing to watch yet</h1><p>Add a library to start: a kind, such as Movies or Shows, and the folders it's in. Bosh scans them, fetches posters and details, and what it finds shows up here.</p><a href="#settings/libraries/new">Add a library</a></section>`
      : `<section class="empty-state welcome">${draw(paths.library, "")}<h1>Nothing to watch yet</h1><p>This server has no libraries yet. When its owner adds one, what's in it shows up here.</p></section>`;
  }

  // Everything on Home watched, and its other rows taken off, though the libraries have titles: ?home=watched.
  const watchedHome = () => new URLSearchParams(location.search).get("home") === "watched";
  function allWatchedHome() {
    return `<section class="empty-state welcome">${draw(paths.movie, "")}<h1>You've watched everything here</h1>${mock.admin ? '<a href="#settings/libraries/new">Add a library</a>' : ""}</section>`;
  }

  // ---- The first scan ----
  function startScan() {
    // Each library's files in its online locations, and the seconds from the
    // start until they're all fetched.
    const longest = 555;
    const scans = Object.fromEntries(
      serverSample.libraries.map(({ id, locations }) => [
        id,
        {
          files: locations.filter((l) => l.online).reduce((n, l) => n + l.files, 0),
          seconds: id === "shows" ? longest : 300,
        },
      ]),
    );
    const visible = (id) => accessibleLibraries.find((l) => l.id === id);
    // Home leads with the visible library that has the most left, and names
    // Movies beside TV Shows. Kids Movies leads for a profile that sees nothing else.
    const lead = () => visible("shows") ?? visible("library") ?? visible("kids-movies");
    const other = () => (visible("shows") ? visible("library") : undefined);
    const end = scans[lead()?.id]?.seconds ?? longest;
    // The scan's stages, each trailing the last, over the longest scan.
    const curve = {
      grouped: (s) => (s - 5) / 410,
      identified: (s) => (s - 20) / 460,
      fetched: (s) => (s - 35) / 520,
    };
    const phase = new URLSearchParams(location.search).get("scan");
    let dismissed = false;
    let seconds = Math.min(
        end,
        new Map([
          ["start", 0],
          ["partial", 360],
          ["done", end],
        ]).get(phase) ?? 210,
      ),
      announced = 0,
      timer = null,
      knownTime = false;
    const duration = (id) => scans[id]?.seconds ?? end;
    const fraction = (key, id) => Math.max(0, Math.min(1, curve[key]((seconds * longest) / duration(id))));
    const files = (id) => scans[id]?.files ?? 0;
    const finishedLine = (library) => `${library.name} · ${number(files(library.id))} files ready`;
    // The sample works, in the order the scanner reaches them.
    const positions = new Map();
    function order(list, key, library) {
      const ordered = list
        .map((item, i) => [item, (i * 37 + 11) % list.length])
        .sort((a, b) => a[1] - b[1])
        .map(([item]) => item);
      ordered.forEach((item, i) => positions.set(key(item), { library, threshold: (i + 1) / (ordered.length + 1) }));
      return ordered;
    }
    const allFilms = films.slice(),
      allShows = shows.slice();
    const filmOrder = order(allFilms, (film) => film[0], "library");
    const showOrder = order(allShows, (show) => show.id, "shows");
    function reached(stage, id, scale = 1) {
      const position = positions.get(id);
      return fraction(stage, position?.library) >= (position?.threshold ?? 0) * scale;
    }
    const arrived = (id) => reached("grouped", id);
    const fetched = (id) => !raws.has(id) && reached("fetched", id, 0.98);
    const parsedTitle = (film) => film[1].replace(/:.*/, "").replace(/ \(\d{4}\)$/, "");
    const sync = () => {
      films.splice(0, films.length, ...filmOrder.filter((film) => arrived(film[0])));
      shows.splice(0, shows.length, ...showOrder.filter((show) => arrived(show.id)));
    };
    collections.length = 0;
    sync();
    const timeLeft = (id) => {
      if (seconds < 30) return "Working out how long it will take";
      const left = Math.max(0, duration(id) - seconds);
      if (!left) return "Finished";
      return left < 60
        ? "Less than a minute left"
        : `About ${Math.round(left / 60)} minute${Math.round(left / 60) === 1 ? "" : "s"} left`;
    };
    function panel(libraryId) {
      const all = files(libraryId);
      const done = seconds >= duration(libraryId);
      const ready = fraction("identified", libraryId);
      return `<section class="scan-status${done ? " is-done" : ""}" aria-labelledby="scan-title" data-scan="${libraryId}">
      <div class="scan-head"><span class="scan-chip">${draw(done ? "M5 12.5l4.5 4.5L19 7.5" : paths.scan)}</span>
        <div class="scan-text"><h2 id="scan-title">${done ? "First scan finished" : `First scan of ${escapeText(visible(libraryId).name)}`}</h2>
        <p class="scan-meta"><span data-scan-left>${done ? `${number(all)} files ready` : timeLeft(libraryId)}</span>${done ? "" : '<span class="scan-sep" aria-hidden="true">·</span><span>What\'s found so far can be played.</span>'}</p></div>
        ${done ? '<button type="button" class="scan-dismiss" data-scan-dismiss>Dismiss</button>' : mock.admin ? '<a class="scan-link" href="#settings/libraries">Details</a>' : ""}</div>
      ${done ? "" : `<p class="scan-overall"><span class="stage-bar" aria-hidden="true"><span style="inline-size:${ready * 100}%"></span></span><span class="stage-count"><span data-count>${number(ready * all)}</span> of ${number(all)} files ready</span></p>`}
    </section>`;
    }
    // Home keeps the same lead scan until it finishes.
    const shortLeft = (compact) => {
      if (seconds < 30) return "";
      const left = Math.max(0, end - seconds);
      const estimate = left < 60 ? "<1 min" : `~${Math.round(left / 60)} min`;
      return compact ? estimate : estimate + " left";
    };
    const otherRunning = () => other() && seconds < duration(other().id);
    function stripScan(forMove) {
      const library = lead();
      const all = files(library.id);
      const ready = fraction("identified", library.id);
      const left = shortLeft(forMove);
      const more = forMove && otherRunning() ? 1 : 0;
      return `<span class="home-strip-scan" data-strip-scan title="What's found so far can be played.">${forMove ? `<span class="home-strip-lib">${escapeText(library.name)}</span>` : ""}<span class="home-strip-count"><span data-count>${number(ready * all)}</span> / ${number(all)}</span><span class="home-strip-bar${ready > 0 ? " is-started" : ""}" role="progressbar" aria-label="${possessive(escapeText(library.name))} first scan, files ready" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${Math.round(ready * 100)}"><span style="inline-size:${ready * 100}%"></span></span><span class="home-strip-left" data-strip-left${left ? "" : " hidden"}>${left}</span><span class="sr-only" data-strip-said>${timeLeft(library.id)}. What's found so far can be played.</span></span>${more ? `<span class="home-strip-more">+${more} more</span>` : ""}`;
    }
    function otherScan() {
      if (!other()) return "";
      return otherRunning() ? `Also scanning ${other().name}` : finishedLine(other());
    }
    function strip(waiting = false) {
      const library = lead();
      if (!library || dismissed) return "";
      const done = seconds >= end;
      const beside = otherScan();
      const heading = done
        ? "First scan finished"
        : waiting
          ? "Getting ready"
          : `<span class="scan-verb">Scanning </span>${escapeText(library.name)}`;
      return `<section class="home-strip getting-ready${done ? " is-done" : waiting ? " is-waiting" : ""}" aria-labelledby="home-strip-h">
        <h2 id="home-strip-h">${heading}</h2>
        ${done ? '<button class="home-strip-go" data-scan-dismiss>Dismiss</button>' : mock.admin ? '<a class="home-strip-go" href="#settings/libraries">See the scan</a>' : ""}
        <div class="ready-progress">${waiting || done ? `<strong>${escapeText(library.name)}</strong>` : ""}
        ${done ? ` · ${number(files(library.id))} files ready` : stripScan(false)}</div>
        ${beside ? `<span class="ready-other">${escapeText(beside)}</span>` : ""}
      </section>`;
    }
    function tick(step = 1) {
      if (seconds >= end) return;
      const before = new Set([...films.map((f) => f[0]), ...shows.map((s) => s.id)]);
      const fetchedBefore = new Set([...allFilms.map((f) => f[0]), ...allShows.map((s) => s.id)].filter(fetched));
      const previous = seconds;
      seconds = Math.min(end, seconds + step);
      sync();
      const finished = accessibleLibraries.filter(
        ({ id }) => scans[id] && previous < duration(id) && seconds >= duration(id),
      );
      announce(finished);
      if (finished.includes(other())) {
        const line = view.querySelector(".ready-other");
        if (line) line.textContent = otherScan();
        view.querySelector(".home-strip-more")?.remove();
      }
      // Home's strip: in place, then finished (or, in a move's strip, gone).
      for (const bar of view.querySelectorAll(".home-strip [data-strip-scan]")) {
        const section = bar.closest(".home-strip");
        if (seconds >= end) {
          if (section.dataset.move) {
            bar.remove();
          } else {
            const focused = section.contains(document.activeElement);
            section.outerHTML = strip();
            if (focused) view.querySelector("[data-scan-dismiss]")?.focus({ preventScroll: true });
          }
          continue;
        }
        const { id } = lead(),
          ready = fraction("identified", id),
          track = bar.querySelector(".home-strip-bar");
        bar.querySelector("[data-count]").textContent = number(ready * files(id));
        track.firstElementChild.style.inlineSize = ready * 100 + "%";
        track.classList.toggle("is-started", ready > 0);
        track.setAttribute("aria-valuenow", Math.round(ready * 100));
        const left = bar.querySelector("[data-strip-left]");
        left.textContent = shortLeft(section.dataset.move);
        left.hidden = !left.textContent;
        bar.querySelector("[data-strip-said]").textContent = `${timeLeft(id)}. What's found so far can be played.`;
      }
      // Counts and bars, in place.
      for (const section of view.querySelectorAll(".scan-status:not(.is-done)")) {
        const id = section.dataset.scan;
        if (seconds >= duration(id)) {
          const focused = section.contains(document.activeElement);
          section.insertAdjacentHTML("afterend", panel(id));
          if (focused) section.nextElementSibling.querySelector("[data-scan-dismiss]")?.focus({ preventScroll: true });
          section.remove();
          continue;
        }
        const ready = fraction("identified", id);
        section.querySelector("[data-scan-left]").textContent = timeLeft(id);
        section.querySelector("[data-count]").textContent = number(ready * files(id));
        section.querySelector(".stage-bar span").style.inlineSize = ready * 100 + "%";
      }
      if (seconds >= end) clearInterval(timer);
      if (view.querySelector(".waiting-for-titles") && recentFeatures().length) {
        const focused = view.querySelector(".home-strip")?.contains(document.activeElement);
        route();
        if (focused) view.querySelector(".home-strip-go")?.focus({ preventScroll: true });
        return;
      }
      // Works arriving, and posters replacing placeholders as they're fetched.
      const newFilms = films.filter((f) => !before.has(f[0])),
        newShows = shows.filter((s) => !before.has(s.id));
      const arrive = (html) => html.replace('<a class="entry', '<a class="entry arriving');
      const movieLibrary = accessibleLibraries.find((library) => library.items === films);
      const page = location.hash.slice(1).split("/")[0];
      // A movie library opened empty has no grid or tabs yet: draw it whole.
      if (newFilms.length && newFilms.length === films.length && page === movieLibrary?.id) {
        const focused = document.activeElement.closest(".scan-status :is(a, button)")?.className;
        route();
        if (focused) view.querySelector(`.scan-status .${focused}`)?.focus({ preventScroll: true });
        return;
      }
      if (movieLibrary) {
        const row = view.querySelector(`[data-arrivals="${movieLibrary.id}"]`);
        for (const film of newFilms) row?.insertAdjacentHTML("afterbegin", arrive(entry(film)));
      }
      for (const show of newShows)
        view.querySelector('[data-arrivals="shows"]')?.insertAdjacentHTML("afterbegin", arrive(showEntry(show)));
      // The library's page adds them in place, and its count when it finishes.
      const listed = page === "shows" ? newShows : page === movieLibrary?.id ? newFilms : [];
      if (listed.length || finished.some((library) => library.id === page))
        view.querySelector(".grid")?.dispatchEvent(new Event("arrivals"));
      for (const film of allFilms.filter((f) => fetched(f[0]) && !fetchedBefore.has(f[0])))
        swap(film[0], () => entry(film));
      for (const show of allShows.filter((s) => fetched(s.id) && !fetchedBefore.has(s.id)))
        swap(show.id, () => showEntry(show));
    }
    // Said aloud only at milestones, never every tick, on any page.
    function announce(finished) {
      const said = finished.map((library) => `${finishedLine(library)}.`);
      const left = timeLeft(lead()?.id);
      const quarter = Math.min(3, Math.floor(fraction("identified", lead()?.id) * 4));
      if (seconds >= end) {
        const ready = [
          allFilms.length && `${allFilms.length} movies`,
          allShows.length && `${allShows.length} shows`,
        ].filter(Boolean);
        return say(`First scan finished. ${ready.join(" and ")} are ready.`);
      }
      if (quarter > announced)
        said.push(
          `First scan: ${["", "a quarter", "half", "three quarters"][quarter]} of your files identified. ${left}.`,
        );
      else if (!knownTime && seconds >= 30) said.push(`First scan: ${left.toLowerCase()}.`);
      announced = Math.max(announced, quarter);
      knownTime ||= seconds >= 30;
      if (said.length) say(said.join(" "));
    }
    function swap(id, html) {
      for (const old of view.querySelectorAll(`.entry[data-work="${id}"]`)) {
        const focused = old === document.activeElement;
        const drawn = document.createElement("template");
        drawn.innerHTML = html().replace('<a class="entry', '<a class="entry fetched');
        const next = drawn.content.querySelector(".entry");
        // A card keeps its own ⋯ (collections.js), which may have focus or an open menu.
        const more = old.closest(".card")?.querySelector(".card-more");
        const label = drawn.content.querySelector(".card-more")?.getAttribute("aria-label");
        if (more && label) more.setAttribute("aria-label", label);
        old.replaceWith(more ? next : drawn.content);
        if (focused) next.focus({ preventScroll: true });
      }
    }
    announced = Math.floor(fraction("identified", lead()?.id) * 4);
    if (seconds < end) timer = setInterval(() => tick(1), 1000);
    return {
      panel,
      active: (id) => id in scans && seconds < duration(id),
      dismiss: () => {
        dismissed = true;
      },
      strip,
      stripScan,
      fetched,
      parsedTitle,
      finish: () => tick(end),
      skip: () => tick(60),
    };
  }
  function arrivalsShelf(library, title, list, render, link) {
    return shelf(title, list.slice().reverse().map(render).join(""), link).replace(
      '<div class="poster-row">',
      `<div class="poster-row" data-arrivals="${library}">`,
    );
  }
  function fillingHome(features) {
    const movieLibrary = accessibleLibraries.find((library) => library.items === films);
    const showsLibrary = accessibleLibraries.find((library) => library.id === "shows");
    const rows = [
      movieLibrary &&
        arrivalsShelf(
          movieLibrary.id,
          `Recently Added in ${movieLibrary.name}`,
          films,
          entry,
          `<a href="#${movieLibrary.id}">All movies${unseen(`in ${escapeText(movieLibrary.name)}`)}</a>`,
        ),
      showsLibrary &&
        arrivalsShelf(
          showsLibrary.id,
          `Recently Added in ${showsLibrary.name}`,
          shows,
          showEntry,
          `<a href="#shows">All shows${unseen(`in ${escapeText(showsLibrary.name)}`)}</a>`,
        ),
    ];
    return (
      '<h1 class="sr-only" tabindex="-1">Home</h1>' +
      featureCarousel(features) +
      scan.strip(!features.length) +
      (!features.length
        ? '<p class="waiting-for-titles">You can start watching as soon as the first titles appear.</p>'
        : rows.filter(Boolean).join(""))
    );
  }

  // ---- Skeletons ----
  const bone = (cls = "", style = "") => `<span class="bone ${cls}"${style ? ` style="${style}"` : ""}></span>`;
  const posterBones = (n) =>
    Array.from(
      { length: n },
      () =>
        `<span class="bone-entry">${bone("bone-cover")}${bone("bone-line", "inline-size:80%")}${bone("bone-line short")}</span>`,
    ).join("");
  // The fixture already knows which shelves will arrive. Keep their actual
  // measurements, including the tallest slide and the caption line boxes.
  function shelfSkeletons() {
    for (const section of view.querySelectorAll(".home-feature, .movie-shelf")) {
      section.setAttribute("inert", "");
      section.classList.add("loading-shelf");
      for (const shape of section.querySelectorAll(".feature-hero, .cover, .resume-card > :is(img, .missing-art)")) {
        if (shape.matches(".resume-card > *")) shape.outerHTML = bone("bone-still");
        else shape.classList.add("bone");
      }
      for (const text of section.querySelectorAll(
        "h2:not(.hero-title), .entry > :is(strong, small), .resume-card > :is(strong, small, .resume-episode)",
      )) {
        text.classList.add("bone-caption");
        text.insertAdjacentHTML("beforeend", bone());
      }
    }
  }
  function skeleton(parts) {
    const [route] = parts;
    const lib = accessibleLibraries.find((l) => l.id === route);
    if (route === "title" || route === "show") {
      return `<div class="bone-page"><div class="bone-sheet">${bone("bone-poster")}<div class="bone-main">${bone("bone-title")}${bone("bone-line", "inline-size:40%")}<div class="bone-buttons">${bone("bone-button")}${bone("bone-button small")}${bone("bone-button small")}</div>${bone("bone-line")}${bone("bone-line")}${bone("bone-line", "inline-size:70%")}</div></div>
      <div class="bone-heading">${bone("bone-line", "inline-size:160px;block-size:28px")}</div><div class="bone-row">${posterBones(6)}</div></div>`;
    }
    if (lib) {
      return `<div class="bone-page"><div class="bone-head">${bone("bone-title", "inline-size:min(260px,60%)")}${bone("bone-tabs")}</div><div class="bone-chips">${bone("bone-chip")}${bone("bone-chip")}${bone("bone-chip")}</div><div class="bone-grid">${posterBones(12)}</div></div>`;
    }
    return `<div class="bone-page">${bone("bone-hero")}<div class="bone-heading">${bone("bone-line", "inline-size:180px;block-size:32px")}</div><div class="bone-row">${posterBones(6)}</div><div class="bone-heading">${bone("bone-line", "inline-size:220px;block-size:32px")}</div><div class="bone-row">${posterBones(6)}</div></div>`;
  }
  function reveal() {
    // Pictures arrive at their own pace; until each does, its colour holds its place.
    for (const img of view.querySelectorAll("img.reveal:not(.shown)")) {
      const show = () => setTimeout(() => img.classList.add("shown"), 250 + Math.random() * 1400);
      if (img.complete) show();
      else img.addEventListener("load", show, { once: true });
    }
  }

  // ---- The server out of reach, and a newer server ----
  const workspace = document.querySelector(".workspace");
  const toolbar = document.querySelector(".toolbar");
  let bar = null;
  function serverBar(kind) {
    bar?.remove();
    bar = document.createElement("section");
    bar.className = `server-bar is-${kind}`;
    bar.setAttribute("aria-label", kind === "newer" ? "Update" : "Connection");
    toolbar.after(bar);
    // What it takes from a TV's list of areas under it (tv.css); nothing, once it's gone.
    new ResizeObserver(([{ target }]) =>
      document.documentElement.style.setProperty("--server-bar", `${target.offsetHeight}px`),
    ).observe(bar);
    return bar;
  }
  function offline() {
    const waits = [5, 10, 20, 30];
    let tries = 0,
      left = waits[0],
      timer = null,
      back = false;
    const el = serverBar("offline");
    const draw2 = () => {
      if (back) return;
      el.innerHTML = `${draw(paths.offline)}<p><strong>Can't reach ${escapeText(serverSample.name)}.</strong> <span>${left === null ? "Trying now…" : `Trying again in ${left} second${left === 1 ? "" : "s"}.`}</span> <span class="bar-quiet">What's on screen stays as it is.</span></p>
      <button type="button" class="bar-button" data-retry ${left === null ? 'aria-disabled="true"' : ""}>${draw(paths.retry)}Try now</button>`;
    };
    const attempt = () => {
      left = null;
      draw2();
      setTimeout(() => {
        if (back) return;
        tries++;
        left = waits[Math.min(tries, waits.length - 1)];
        draw2();
      }, 1200);
    };
    timer = setInterval(() => {
      if (left === null || back) return;
      left--;
      if (left <= 0) attempt();
      else el.querySelector("p span").textContent = `Trying again in ${left} second${left === 1 ? "" : "s"}.`;
    }, 1000);
    el.addEventListener("click", (e) => {
      const b = e.target.closest("[data-retry]");
      if (b && b.getAttribute("aria-disabled") !== "true") attempt();
    });
    draw2();
    say(`Can't reach ${serverSample.name}. Bosh keeps trying, and what's on screen stays.`, alertRegion);
    return {
      reconnect() {
        back = true;
        clearInterval(timer);
        el.className = "server-bar is-back";
        el.innerHTML = `${draw(paths.online)}<p><strong>Connected again.</strong> <span>Everything is up to date.</span></p>`;
        say(`Connected to ${serverSample.name} again.`);
        setTimeout(() => {
          el.classList.add("leaving");
          setTimeout(() => el.remove(), reduceMotion() ? 0 : 300);
        }, 4000);
      },
    };
  }
  function newer() {
    const el = serverBar("newer");
    el.innerHTML = `${draw(paths.update)}<p><strong>Bosh has been updated on the server.</strong> <span>Reload to use the new version, 0.1.1. Anything playing picks up where it was.</span></p>
    <span class="bar-actions"><button type="button" class="bar-button primary" data-reload>Reload</button><button type="button" class="bar-button quiet" data-later>Later</button></span>`;
    el.addEventListener("click", (e) => {
      if (e.target.closest("[data-reload]")) setMockState("normal");
      if (e.target.closest("[data-later]")) {
        el.remove();
        say("You can reload later from your browser.");
      }
    });
    say("Bosh has been updated on the server. Reload to use the new version.");
  }

  // ---- Every render ----
  renderHooks.push((parts) => {
    const [route, id, sub] = parts;
    const page = view.className;
    view.removeAttribute("aria-busy");
    if (!loaded) {
      if (page === "home" || (page === "library" && id === "recommended")) {
        // Movie libraries add their shelves after this hook.
        queueMicrotask(() => {
          if (!loaded && !view.querySelector(".loading-shelf")) shelfSkeletons();
        });
      } else view.innerHTML = skeleton(parts);
      view.setAttribute("aria-busy", "true");
      say("Loading.");
      return;
    }
    if (state === "empty" && (route === "home" || route === "" || !route)) {
      view.className = "home is-empty";
      view.innerHTML = emptyHome();
    }
    if (watchedHome() && (!route || route === "home")) {
      view.className = "home is-empty";
      view.innerHTML = allWatchedHome();
    }
    if (scan) {
      const libraryId = accessibleLibraries.find((l) => l.id === route)?.id;
      if (!route || route === "home") {
        const features = recentFeatures();
        view.innerHTML = fillingHome(features);
        mountFeatureCarousel(features);
        view.querySelectorAll(".poster-row").forEach((row) => shelfObserver.observe(row));
      } else if (libraryId && libraryId !== "playlists") {
        view.querySelector(".library-head")?.insertAdjacentHTML("afterend", scan.panel(libraryId));
        if (id === "recommended") {
          // A library's home during the first scan: what has arrived, newest first.
          view.querySelectorAll(".movie-shelf").forEach((s) => s.remove());
          const list = libraryId === "shows" ? shows : films,
            render = libraryId === "shows" ? showEntry : entry;
          const head = view.querySelector(".scan-status");
          head.insertAdjacentHTML("afterend", arrivalsShelf(libraryId, "Recently Added", list, render));
          view.querySelectorAll(".poster-row").forEach((row) => shelfObserver.observe(row));
        }
      }
    }
    if (route === "title") markUnavailable(id);
    if (revealing) reveal();
  });
  if (scan) {
    // Dismiss: the finished scan's strip goes.
    view.addEventListener("click", (e) => {
      const dismiss = e.target.closest("[data-scan-dismiss]");
      if (!dismiss) return;
      if (dismiss.closest(".getting-ready")) scan.dismiss();
      (dismiss.closest(".home-strip") || dismiss.closest(".scan-status"))?.remove();
      const details = view.querySelector(".home-feature .hero-copy:not([inert]) .detail-link");
      if (details) return details.focus();
      const heading = view.querySelector("h1");
      heading?.setAttribute("tabindex", "-1");
      heading?.focus();
    });
  }

  // ---- The mockup's controls for these states ----
  // Keeps the mockup's other query settings, adding one.
  const withQuery = (name, value, hash) => () => {
    const q = new URLSearchParams(location.search);
    q.set(name, value);
    return `?${q}${hash}`;
  };
  const hrefOf = (href) => (typeof href === "string" ? href : href());
  const links = [
    ["#library", "Movies, with marked posters"],
    ["#title/raw-sinners", "A movie without details yet"],
    ["#title/nm-beast", "A movie waiting for a match"],
    ["#show/nm-severance", "A show waiting for a match"],
    [withQuery("tmdb", "off", "#settings/libraries/match"), "Needs a match, a movie waiting for a metadata provider"],
    [withQuery("still", "none", "#home"), "Continue Watching, a show without a still"],
    [withQuery("refused", "1", "#home"), "Continue Watching, a title that couldn't be taken off"],
    [withQuery("home", "watched", "#home"), "Home, with everything watched"],
    ["#title/film-6830390267", "An unavailable movie"],
    [withQuery("missing", "1", "#title/film-6830390267"), "An unavailable movie, its files missing"],
  ];
  const group = addMock(
    "States",
    `${state === "empty" || state === "filling" || state === "loading" ? "" : links.map(([href, label], i) => `<a href="${hrefOf(href)}" data-state-link="${i}">${label}</a>`).join("")}
  <label><input type="checkbox" data-fresh${new URLSearchParams(location.search).has("fresh") ? " checked" : ""}> Home without Continue Watching</label>
  <label><input type="checkbox" data-mock-admin${mock.admin ? " checked" : ""}> Signed in as an administrator</label>
  <label><input type="checkbox" data-mock-away> Away from home</label>
  ${scan ? '<button type="button" class="mock-button" data-skip>Skip ahead a minute</button><button type="button" class="mock-button" data-finish>Finish the scan</button>' : ""}
  ${state === "loading" ? '<button type="button" class="mock-button" data-loaded>Finish loading</button>' : ""}
  ${state === "offline" ? '<button type="button" class="mock-button" data-back>The server answers again</button>' : ""}
  <a href="signin.html#signin/elsewhere">Signed out elsewhere</a>`,
  );
  let connection = null;
  // Whether the server is out of reach, or the device away from home: Play
  // then plays a download kept here (index.html's paintWhere).
  let lost = state === "offline";
  let away = false;
  window.boshServerLost = () => lost;
  window.boshAway = () => away;
  group.addEventListener("click", (e) => {
    // Built when it's followed, as other pages rewrite the query meanwhile.
    const link = e.target.closest("[data-state-link]");
    if (link) link.href = hrefOf(links[link.dataset.stateLink][0]);
    if (e.target.closest("[data-skip]")) scan.skip();
    if (e.target.closest("[data-finish]")) scan.finish();
    if (e.target.closest("[data-loaded]")) {
      loaded = true;
      revealing = true;
      e.target.remove();
      route();
    }
    if (e.target.closest("[data-back]")) {
      connection?.reconnect();
      e.target.remove();
      // Play goes back to streaming a download kept here.
      lost = false;
      route();
    }
  });
  group.querySelector("[data-fresh]").onchange = (e) => {
    const url = new URL(location.href);
    if (e.target.checked) url.searchParams.set("fresh", "1");
    else url.searchParams.delete("fresh");
    url.hash = "home";
    location.href = url.href;
  };
  group.querySelector("[data-mock-away]").onchange = (e) => {
    away = e.target.checked;
    route();
  };
  group.querySelector("[data-mock-admin]").onchange = (e) => {
    mock.admin = e.target.checked;
    if (state === "empty") emptyNav();
    route();
  };
  addEventListener("DOMContentLoaded", () => {
    if (state === "offline") connection = offline();
    if (state === "newer") newer();
  });
})();
