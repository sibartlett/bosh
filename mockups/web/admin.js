// Administration: confirming for administration, Settings (Libraries and Playback, with the other areas' entries), Needs a match, files with problems, offline locations, the bell, and a work's page's administrator actions and copies picker.
// Loaded after index.html's script and sample.js; uses their globals.
// Everything here is inside one function, so its names never meet the other
// feature scripts'. What other scripts may use is on window.boshAdmin.
(() => {
  const P = {
    external: "M14 5h5v5M19 5l-8 8M17 14v5H5V7h5",
    alert: "M12 3.8 2.8 19.5h18.4L12 3.8z M12 9.8v4.4 M12 16.9v.1",
    lock: "M6.5 10.5h11v9h-11z M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5",
    grip: "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01",
    up: "M6 14.5l6-6 6 6",
    down: "M6 9.5l6 6 6-6",
    left: "M14.5 6l-6 6 6 6",
    right: "M9.5 6l6 6-6 6",
    folder:
      "M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2.5h8.5A1.5 1.5 0 0 1 21 9v9.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z",
    offline: "M3 3l18 18 M8.6 5.3A6.5 6.5 0 0 1 18 10.2a4.5 4.5 0 0 1 2.6 7.3 M16.6 19H7a5 5 0 0 1-2.2-9.5",
    scan: "M19.5 12a7.5 7.5 0 1 1-2.2-5.3 M19.5 4.5v4.6h-4.6",
    pencil: "M4 20h4L19 9l-4-4L4 16z M13.5 6.5l4 4",
    image: "M3.5 5h17v14h-17z M3.5 16l5-5 4 4 3-3 5 5 M15.5 9.5h.01",
    file: "M6 3h8l4 4v14H6z M14 3v4h4",
    search: "M15.5 15.5 21 21 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0",
    close: "M6 6l12 12M18 6 6 18",
    check: "M5 12.5l4.5 4.5L19 7.5",
    undo: "M9 14.5 4.5 10 9 5.5 M4.5 10h10a5 5 0 0 1 0 10H11",
    minus: "M6 12h12",
    match: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
    chip: "M7 7h10v10H7z M10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4",
    clock: "M12 7.5V12l3 2 M20.5 12a8.5 8.5 0 1 1-17 0 8.5 8.5 0 0 1 17 0",
    pause: "M9 6.5v11 M15 6.5v11",
    busy: "M12 3.5a8.5 8.5 0 1 0 8.5 8.5",
    manage: "M4 6.5h9 M17 6.5h3 M4 12h3 M11 12h9 M4 17.5h11 M19 17.5h1 M15 4.5v4 M9 10v4 M17 15.5v4",
    home: "M4 11l8-7 8 7v9H4z M10 20v-5h4v5",
    film: "M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4",
    tv: "M3 7h18v13H3z M8 2l4 5 4-5",
    plus: "M12 5v14M5 12h14",
    request: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18 M12 8v8 M8 12h8",
    restart: "M4.5 12a7.5 7.5 0 1 0 2.2-5.3 M4.5 4.5v4.6h4.6",
    disk: "M4 5h16v14H4z M4 14h16 M8 16.5h.01",
    list: "M9 6.5h11 M9 12h11 M9 17.5h11 M4.5 6.5h.01 M4.5 12h.01 M4.5 17.5h.01",
  };
  const svg = (name, cls = "") =>
    `<svg class="adm-icon ${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${P[name]}"/></svg>`;
  const esc = escapeText;
  // Long names in a sentence, already escaped: each past 40 characters is cut, never the
  // sentence, and a screen reader hears it whole. One written right to left keeps its place.
  const segments = new Intl.Segmenter(undefined, { granularity: "grapheme" });
  const shortName = (name) => {
    const all = Array.from(segments.segment(name), (s) => s.segment);
    return all.length > 40 ? `${all.slice(0, 39).join("").trimEnd()}…` : name;
  };
  function namesIn(html, names) {
    for (const name of [...new Set(names)].sort((a, b) => b.length - a.length)) {
      const short = shortName(name);
      if (short !== name)
        html = html.replaceAll(
          esc(name),
          () => `<bdi><span aria-hidden="true">${esc(short)}</span><span class="adm-sr">${esc(name)}</span></bdi>`,
        );
      else if (/[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc]/.test(name))
        html = html.replaceAll(esc(name), () => `<bdi>${esc(name)}</bdi>`);
    }
    return html;
  }
  const num = (n) => n.toLocaleString("en-US");
  const timeFmt = new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "2-digit" });
  const dayFmt = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" });
  function when(iso) {
    if (!iso) return "not yet";
    const d = new Date(iso),
      day = iso.slice(0, 10);
    if (day === "2026-11-24") return "today at " + timeFmt.format(d);
    if (day === "2026-11-23") return "yesterday at " + timeFmt.format(d);
    return dayFmt.format(d);
  }
  const cap = (s) => s[0].toUpperCase() + s.slice(1);
  const reduceMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
  const later = (fn, ms = 700) => setTimeout(fn, ms);

  // A polite live region for what changes on its own: saves, scans, choices.
  const status = document.createElement("div");
  status.className = "adm-sr";
  status.setAttribute("role", "status");
  document.body.append(status);
  const say = (text) => {
    status.textContent = "";
    setTimeout(() => {
      status.textContent = text;
    }, 60);
  };

  // A field's error, drawn under it and announced. A form clears its own first.
  function clearFieldError(input) {
    input.removeAttribute("aria-invalid");
    input.closest(".field").querySelector(".field-error")?.remove();
  }
  function fieldError(input, text) {
    clearFieldError(input);
    input.setAttribute("aria-invalid", "true");
    input
      .closest(".field")
      .insertAdjacentHTML("beforeend", `<p class="field-error" role="alert">${svg("alert")}${text}</p>`);
    input.focus();
  }
  function clearErrors(form) {
    form.querySelectorAll(".field-error").forEach((e) => e.remove());
    form.querySelectorAll("[aria-invalid]").forEach((e) => e.removeAttribute("aria-invalid"));
  }

  const libs = serverSample.libraries;
  const locations = () => libs.flatMap((lib) => lib.locations.map((loc) => ({ ...loc, lib })));
  const locById = (id) => locations().find((l) => l.id === id);

  // The administration's own sample state.
  const S = {
    confirmOutcome: "right",
    confirmTries: 0,
    flash: "",
    scans: {
      // TV Shows is scanning when the page opens, so the progress shows.
      shows: {
        found: 4810,
        read: 4388,
        grouped: 4388,
        identified: 4102,
        fetched: 3870,
        total: 4810,
        paceKnown: true,
        left: 4,
        fixed: true,
      },
    },
    matched: {},
    problemsChecked: {},
    goneConfirmed: {},
    // Locations whose held missing files were forgotten.
    missingForgotten: {},
    copyChoice: {},
    meta: {},
    art: {},
    // Settings → Server: what setup's Your server step asks, and can skip.
    server: { language: "English", country: "United States", history: "1 year", refetch: [], saved: {}, zone: "host" },
    // Settings → Connections: TMDB's key is built into this copy, the owner's own, or missing.
    tmdb: {
      key: new URLSearchParams(location.search).get("tmdb") === "off" ? "none" : "built-in",
      last: "",
      checked: "2026-11-24T06:00",
      saved: false,
    },
    // Background work: the first build (seek previews alone), quiet hours (Settings →
    // Server), kinds off per library, what was removed, and Tenet's 1080p copy's
    // previews. How the work is going is Activity → Tasks's (activity.js).
    bg: {
      first: false,
      hours: "learned",
      from: "1:00 AM",
      to: "6:00 AM",
      off: { previews: [], markers: [], chapters: [], subtitles: [] },
      removed: {},
      // Tenet's 1080p copy's seek previews (the mock's switch; ?copy=strm and the like open it so).
      copy: new URLSearchParams(location.search).get("copy") || "making",
      copyAt: 38,
      copyWorks: true,
    },
    pb: {
      conversion: true,
      conversions: 4,
      streams: 8,
      pictureSubs: "burn",
      extract: true,
      scratch: "/volume1/docker/bosh/transcode",
      scratchSaved: "/volume1/docker/bosh/transcode",
      restart: "",
      checked: "2026-11-24T06:00",
      checking: false,
      // The space for converted downloads (conversions_budget_gb), in GB; 50 unless set.
      budget: 50,
      budgetUnit: "GB",
      // What counts as low disk space: the smaller of a size in GB and a share of the disk in %.
      lowGb: 5,
      lowPercent: 5,
      saved: {},
    },
  };

  /* ---------- Candidates: the one list Needs a match and Fix the match share ---------- */

  // What the providers answer, as far as this mockup goes.
  const providerIndex = [
    {
      id: "tmdb-1094473",
      provider: "TMDB",
      title: "The Beast",
      year: 2026,
      kind: "Movie",
      poster: "film-6830390267.jpg",
      minutes: 118,
    },
    {
      id: "tmdb-1180221",
      provider: "TMDB",
      title: "Heart of the Beast",
      year: 2026,
      kind: "Movie",
      poster: "film-6808370288.jpg",
      minutes: 131,
    },
    { id: "tmdb-829402", provider: "TMDB", title: "Beast", year: 2022, kind: "Movie", minutes: 93 },
    { id: "tmdb-95396", provider: "TMDB", title: "Severance", year: 2022, kind: "Show" },
    { id: "tmdb-80752", provider: "TMDB", title: "See", year: 2019, kind: "Show" },
    {
      id: "tmdb-577922",
      provider: "TMDB",
      title: "Tenet",
      year: 2020,
      kind: "Movie",
      poster: "film-1538251548.jpg",
      minutes: 150,
    },
    { id: "tmdb-401123", provider: "TMDB", title: "The Tenant", year: 2020, kind: "Movie", minutes: 101 },
    {
      id: "tmdb-1203988",
      provider: "TMDB",
      title: "Tenet: Behind the Inversion",
      year: 2021,
      kind: "Movie",
      minutes: 24,
    },
  ];
  const byId = (id) => providerIndex.find((c) => c.id === id);
  // Why each scored as it did, by the copy it's for.
  const scoring = {
    "nm-beast": {
      waiting: "Three candidates scored close together, so Bosh asks rather than guess.",
      list: [
        [
          "tmdb-1094473",
          74,
          [
            [1, "The year matches: 2026"],
            [1, "The runtime is within a minute of the file's"],
            [0, "The title adds “The”"],
          ],
        ],
        [
          "tmdb-829402",
          61,
          [
            [1, "The title matches exactly"],
            [0, "The year is 4 years off"],
            [0, "The runtime is 25 minutes shorter"],
          ],
        ],
        [
          "tmdb-1180221",
          52,
          [
            [1, "The year matches: 2026"],
            [0, "Only part of the title matches"],
            [0, "The runtime is 13 minutes longer"],
          ],
        ],
      ],
    },
    "nm-lake": { waiting: "No provider has anything like it.", list: [] },
    "nm-severance": {
      waiting: "The best candidate's title is spelled differently from the folder's, so Bosh asks.",
      list: [
        [
          "tmdb-95396",
          86,
          [
            [0, "The title differs by one letter"],
            [1, "Season 1 has an episode 1"],
            [1, "The folder has 10 episodes, and so does season 1"],
          ],
        ],
        [
          "tmdb-80752",
          31,
          [
            [0, "Only the first letters of the title match"],
            [1, "Season 1 has an episode 1"],
          ],
        ],
      ],
    },
    "fix-tenet": {
      list: [
        [
          "tmdb-577922",
          97,
          [
            [1, "The title matches exactly"],
            [1, "The year matches: 2020"],
            [1, "The runtime is within a minute of the file's"],
          ],
        ],
        [
          "tmdb-1203988",
          46,
          [
            [0, "The title is longer"],
            [0, "The year is 1 year off"],
            [0, "It runs 24 minutes, the file 2 hours 30"],
          ],
        ],
        [
          "tmdb-401123",
          38,
          [
            [0, "The title differs by two letters"],
            [1, "The year matches: 2020"],
            [0, "The runtime is 49 minutes shorter"],
          ],
        ],
      ],
    },
  };

  function blankPoster(title, kind) {
    return `<span class="cand-blank" aria-hidden="true">${svg(kind === "Show" ? "tv" : "film")}<span>${esc(title)}</span></span>`;
  }
  // The candidate list. ctx names what it's for; current is the id it's matched to now.
  function candidateList(ctx, entries, { current, chosen } = {}) {
    if (!entries.length)
      return `<p class="cand-none">No candidates. Search with another title or year, enter an id, or mark it as your own.</p>`;
    return `<ol class="cand-list" aria-label="Candidates, best first">${entries
      .map(([id, score, reasons], i) => {
        const c = byId(id),
          label = `${c.title} (${c.year})`;
        const isCurrent = id === current,
          isChosen = id === chosen;
        return `<li class="cand${isCurrent || isChosen ? " is-current" : ""}">
        <span class="cand-poster">${c.poster ? `<img src="${c.poster}" alt="" loading="lazy">` : blankPoster(c.title, c.kind)}</span>
        <div class="cand-body">
          <h3 class="cand-title">${esc(c.title)} <span class="media-meta">${c.year}</span></h3>
          <p class="cand-meta">${c.kind} · ${c.provider} ${id.split("-")[1]}${c.minutes ? ` · ${Math.floor(c.minutes / 60) ? Math.floor(c.minutes / 60) + "h " : ""}${c.minutes % 60}m` : ""}</p>
          <p class="cand-score"><span class="score-bar" aria-hidden="true"><span style="width:${score}%"></span></span><span>Score ${score}<span class="adm-sr"> out of 100</span></span>${i === 0 && !isCurrent ? '<span class="pill">Best match</span>' : ""}${isCurrent ? '<span class="pill ok">Current match</span>' : ""}</p>
          <ul class="why" aria-label="Why it scored ${score}">${reasons.map(([good, text]) => `<li class="${good ? "for" : "against"}">${svg(good ? "check" : "minus")}<span class="adm-sr">${good ? "For: " : "Against: "}</span>${esc(text)}</li>`).join("")}</ul>
        </div>
        <div class="cand-act">${isCurrent ? "" : `<button type="button" class="btn secondary" data-choose="${id}" data-ctx="${ctx}" aria-label="Choose ${esc(label)}">Choose</button>`}</div>
      </li>`;
      })
      .join("")}</ol>`;
  }
  // Searching again and entering an id, below the candidates.
  function otherWays(ctx, { title, year, kind = "Movie", own = true }) {
    const p = "mw-" + ctx;
    return `<div class="other-ways">
      <form class="other-way" data-search="${ctx}" novalidate>
        <h4>Search again</h4>
        <div class="row"><div class="field grow"><label for="${p}-title">Title</label><input id="${p}-title" value="${esc(title)}" autocomplete="off"></div>
        <div class="field year"><label for="${p}-year">Year <span class="optional">(optional)</span></label><input id="${p}-year" inputmode="numeric" value="${year || ""}" autocomplete="off"></div>
        <button class="btn secondary">${svg("search")}Search</button></div>
      </form>
      <form class="other-way" data-lookup="${ctx}" novalidate>
        <h4>Enter an id</h4>
        <div class="row"><div class="field"><label for="${p}-provider">Provider</label><select id="${p}-provider"><option>TMDB</option><option>IMDb</option>${kind === "Show" ? "<option>TVDB</option>" : ""}</select></div>
        <div class="field grow"><label for="${p}-id">Id</label><input id="${p}-id" autocomplete="off" aria-describedby="${p}-id-hint" spellcheck="false"></div>
        <button class="btn secondary">Look up</button></div>
        <p class="hint" id="${p}-id-hint">From the work's address on the provider's site, like 577922 on TMDB or tt6723592 on IMDb.</p>
      </form>
      ${own ? `<div class="other-way own"><h4>Not on any provider?</h4><p>Home videos, concerts and anything else no provider has can be your own. It takes its name from the path, and you fill in the rest on its page.</p><button type="button" class="btn secondary" data-own="${ctx}">${svg("home")}Mark as your own</button></div>` : ""}
      <div class="way-results" id="${p}-results" aria-live="polite"></div>
    </div>`;
  }
  function searchResults(ctx, title, year) {
    const q = title.trim().toLowerCase();
    const found = providerIndex
      .filter((c) => q && (c.title.toLowerCase().includes(q) || q.includes(c.title.toLowerCase())))
      .map((c) => {
        const exact = c.title.toLowerCase() === q,
          yearOk = !year || Number(year) === c.year;
        const score = Math.max(20, Math.min(98, (exact ? 70 : 45) + (yearOk ? 25 : -10)));
        return [
          c.id,
          score,
          [
            [exact ? 1 : 0, exact ? "The title matches exactly" : "Part of the title matches"],
            [
              yearOk ? 1 : 0,
              year
                ? yearOk
                  ? `The year matches: ${c.year}`
                  : `The year is ${Math.abs(c.year - year)} years off`
                : "No year given",
            ],
          ],
        ];
      })
      .sort((a, b) => b[1] - a[1]);
    return found;
  }
  window.boshAdmin = {
    // Whether the server has a TMDB key (Connections): Requests' rows and titles that aren't here need one.
    hasTmdbKey: () => S.tmdb.key !== "none",
    // Quiet hours as Settings → Server has them, for Activity → Tasks.
    quietHours: () => ({ from: qFrom(), to: qTo(), learned: S.bg.hours === "learned" }),
    candidateList,
    otherWays,
    svg,
    namesIn,
    P,
    areaHead,
    when,
    say,
    later,
    fieldError,
    clearFieldError,
    clearErrors,
    cap,
    num,
    confirmPanel: (...a) => confirmPanel(...a),
    historyKept: () => S.server.history,
    // The space for converted downloads, for Activity → Downloads' strip.
    downloadsSpace: () => ({ used: budgetUsed(), budget: budgetText(S.pb.budget) }),
    askFirst: (...a) => askFirst(...a),
    openDialog: (...a) => openDialog(...a),
    attention,
    // Draws a dialog's contents anew while it stays open, keeping where focus goes back to.
    redrawDialog: (html) => {
      dialog.innerHTML = html;
    },
    // For a dialog another file draws: { dirty, what, closed }, or null.
    setOtherDraft: (d) => {
      otherDraft = d;
    },
    // The dialog just opened edits, with its foot's Save.
    editing: (...a) => editing(...a),
    closeDialog: () => dialog.close(),
    dialogEl: () => dialog,
    closeX: () => closeX,
    sw,
    addArea: (...a) => addArea(...a),
  };

  /* ---------- Settings ---------- */

  const areas = [
    ["server", "Server", "Its name, language and country, time zone, how long history is kept, and quiet hours."],
    ["libraries", "Libraries", "Your libraries, the folders each one reads, their scans, and what needs a match."],
    ["moving-in", "Moving in", "Bring a Plex server over: its libraries, people and what they watched."],
    ["connections", "Connections", "TMDB, outgoing mail and other services."],
    ["live-tv", "Live TV", "Providers, channels, guides and recordings."],
    ["playback", "Playback", "How media plays on each device, and what’s converted for it."],
    ["network", "Network", "Bosh’s address, the proxies in front of it, casting, and places for addresses."],
    ["users", "Users", "Accounts and profiles, invitations, and who lives here."],
    ["other-apps", "Other apps", "Jellyfin apps' Quick Connect, and answering apps looking for servers."],
    ["backups", "Backups", "When backups run, where they go, and restoring one."],
    ["logs", "Logs", "What the server and the transcoder write, with secrets already removed."],
  ];
  const areaOf = (id) => areas.find((a) => a[0] === id);
  // An area another script draws joins the list, and its group, when it's built
  // while `listed` says it has something to show, asked each time the list is drawn
  // (requests.js: Automation, once Radarr or Sonarr is added).
  const listed = {};
  function addArea(area, group, shown) {
    areas.push(area);
    groups.find((g) => g[0] === group)[1].push(area[0]);
    listed[area[0]] = shown;
  }
  // The areas in four groups: what's watched,
  // who watches, the server itself, and keeping it going. An area joins
  // when it's built (Sharing, Servers, Automation, Notifications), never early.
  const groups = [
    ["Media", ["libraries", "moving-in", "playback", "live-tv"]],
    ["People", ["users"]],
    ["This server", ["server", "network", "connections", "other-apps"]],
    ["Upkeep", ["backups", "logs"]],
  ];
  const isPhone = () => matchMedia("(max-width: 680px)").matches;

  // What needs an administrator, for the bell and the Libraries page.
  function attention() {
    const items = [];
    // A new server has nothing to report; during the first scan, only what it has found so far.
    if (mock.state === "empty") return items;
    if (mock.state !== "filling")
      locations()
        .filter((l) => !l.online && !S.goneConfirmed[l.id])
        .forEach((l) =>
          items.push({
            kind: "problem",
            icon: "offline",
            text: `${esc(l.lib.name)}: a folder is offline`,
            sub: `${esc(l.path)} · its copies show as unavailable`,
            href: "#settings/libraries",
          }),
        );
    const waiting = serverSample.needsMatch.filter((n) => !S.matched[n.id]).length;
    if (waiting)
      items.push({
        kind: "trouble",
        icon: "match",
        text: `${waiting} ${waiting === 1 ? "copy needs" : "copies need"} a match`,
        sub: "They play, under the title from their path",
        href: "#settings/libraries/match",
      });
    const problems = serverSample.problems.length;
    if (problems && mock.state !== "filling")
      items.push({
        kind: "trouble",
        icon: "file",
        text: `${problems} ${problems === 1 ? "file has" : "files have"} problems`,
        sub: "Tried again on the next scan",
        href: "#settings/libraries/problems",
      });
    // A move from Plex while it runs (moving-in.js).
    items.push(...(window.boshMovingIn?.attention() || []));
    // Forwarded requests from a proxy not on the list, for the owner (proxies.js).
    items.push(...(window.boshProxies?.attention() || []));
    // A Radarr or Sonarr connection that can't be reached, and other people's
    // requests that couldn't be got (requests.js).
    items.push(...(window.boshRequests?.attention() || []));
    return items;
  }

  const guides = {
    libraries: "managing-your-server/libraries/",
    folders: "managing-your-server/media-folders/",
    match: "managing-your-server/libraries/#correct-a-match",
    problems: "troubleshooting/missing-media/#check-a-single-file",
    "moving-in": "getting-started/move-from-plex/",
    playback: "managing-your-server/hardware-acceleration/",
    "live-tv": "managing-your-server/live-tv/",
    automation: "managing-your-server/connect-radarr-and-sonarr/",
    users: "managing-your-household/accounts-and-profiles/",
    sees: "managing-your-household/viewing-limits/",
    "can-do": "managing-your-household/download-permissions/",
    "sign-in": "managing-your-server/single-sign-on/",
    server: "reference/configuration/",
    network: "managing-your-server/away-from-home/#trust-the-proxy",
    address: "managing-your-server/away-from-home/",
    connections: "managing-your-server/libraries/#connect-to-tmdb",
    smtp: "reference/configuration/#mail-server",
    "other-apps": "reference/devices/#jellyfin-apps",
    backups: "managing-your-server/backups/",
    logs: "troubleshooting/logs/",
  };

  function areaHead(id, { guide = id, title, back = ["#settings", "Settings"], extra = "" } = {}) {
    const [, name, line] = areaOf(id) || [id, title, ""];
    return `<header class="area-head">
      <a class="area-back${back[0] === "#settings" ? " phone-only" : ""}" href="${back[0]}">${svg("left")}${back[1]}</a>
      <div class="area-title"><div class="area-heading">
      <h1 tabindex="-1">${esc(title || name)}</h1>
      ${guides[guide] ? `<a class="area-guide" href="https://bosh.media/docs/${guides[guide]}" target="_blank" rel="noopener noreferrer" aria-label="Guide (opens in a new tab)">Guide${svg("external")}</a>` : ""}
      </div>${extra}</div>
      ${line && !title ? `<p class="area-line">${line}</p>` : ""}
    </header>${S.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${S.flash}</span></p>` : ""}`;
  }

  function settingsNav(current) {
    return `<nav class="settings-nav" aria-label="Settings">
      ${groups
        .map(
          ([group, ids], g) => `<p class="nav-group" id="nav-group-${g}">${group}</p>
      <ul aria-labelledby="nav-group-${g}">${ids
        .filter((id) => listed[id]?.() ?? true)
        .map(areaOf)
        .map(
          ([id, name, line]) =>
            `<li><a href="#settings/${id}"${id === current ? ' aria-current="page"' : ""}><span class="nav-name">${name}</span><span class="nav-line">${line}</span>${svg("right", "nav-go")}</a></li>`,
        )
        .join("")}</ul>`,
        )
        .join("")}
    </nav>`;
  }

  // Confirming for administration: the password again, unless given in the last 4 hours.
  function confirmPanel(state = {}) {
    const err = state.error;
    // The single sign-on provider as another way to confirm, or the only way for an account with
    // no password (sign-on.js).
    const SO = window.boshSignOn,
      X = window.boshSafety;
    // With password sign-in off (sign-in-safety.js), the provider or a passkey confirms instead.
    if (SO?.C.way === "sso" || (X && !X.passwordConfirms())) return SO.confirmPanel();
    const sso = SO?.confirmExtra();
    // A passkey confirms by itself, beside the password (sign-in-safety.js).
    const passkey = X?.confirmPasskey() || "";
    return `<div class="confirm-wrap"><form class="confirm-panel" id="adm-confirm-form" novalidate aria-labelledby="confirm-title">
      <span class="confirm-chip">${svg("lock")}</span>
      <h1 id="confirm-title" tabindex="-1">Confirm it's you</h1>
      <p class="lede">This changes the whole server, so Bosh asks ${sso || passkey ? "you to confirm it's you" : "for your password"} again. It asks again only after 4 hours without changing the server.</p>
      <p class="as">Signed in as <strong>simon</strong></p>
      <div class="notice problem" id="confirm-notice" role="alert">${state.locked ? `${svg("alert")}<span>Too many tries. Try again in 14 minutes.</span>` : ""}</div>
      <div class="field"><label for="confirm-password">Password</label>
        <div class="control"><input id="confirm-password" type="password" autocomplete="current-password" class="has-toggle"${err === "password" || err === "empty" ? ' aria-invalid="true" aria-describedby="confirm-password-error"' : ""}${state.locked ? " readonly" : ""}>
        <button type="button" class="reveal" aria-pressed="false" aria-controls="confirm-password">Show</button></div>
        ${err === "password" ? `<p class="field-error" id="confirm-password-error" role="alert">${svg("alert")}That password doesn't match. Try again.</p>` : ""}
        ${err === "empty" ? `<p class="field-error" id="confirm-password-error" role="alert">${svg("alert")}Enter your password.</p>` : ""}
      </div>
      ${X ? X.confirmCode(err) : ""}
      <div class="actions"><button class="btn primary" id="confirm-button"${state.locked ? ' aria-disabled="true"' : ""}>Confirm</button><a class="btn quiet" href="#home">Cancel</a></div>
      ${sso || passkey ? `<div class="confirm-or"><span>or</span>${sso?.err ? `<p class="notice problem" role="alert">${svg("alert")}<span>${sso.err}</span></p>` : ""}${passkey}${sso ? sso.button : ""}</div>` : ""}
    </form></div>`;
  }

  function renderSettings(parts) {
    view.classList.add("adm");
    const [, area = "", sub = ""] = parts;
    if (!mock.admin) {
      view.innerHTML = `<div class="settings-body"><header class="area-head"><h1 tabindex="-1">Settings</h1><p class="area-line">Settings are for the server's administrators. Ask the owner if something needs changing. Your own profile's settings are under Account.</p></header><a class="btn secondary" href="#account">Go to Account</a></div>`;
      return;
    }
    if (!mock.confirmed) {
      view.innerHTML = confirmPanel();
      // The provider signs the person in again (max_age=0) and sends them back; the mockup skips the trip.
      // #confirm-sso is handled by sign-on.js's click listener, for every page that asks.
      if (!firstPaint) view.querySelector("#confirm-password")?.focus();
      return;
    }
    if (!area && !isPhone()) {
      history.replaceState(null, "", "#settings/libraries");
      return renderSettings(["settings", "libraries"]);
    }
    let body;
    if (!area)
      body = `<header class="area-head"><h1 tabindex="-1">Settings</h1><p class="area-line">For administrators: the whole server's settings.</p></header>`;
    else if (area === "libraries")
      body =
        sub === "match"
          ? matchPage()
          : sub === "problems"
            ? problemsPage()
            : sub === "new"
              ? editLibraryPage(null)
              : sub
                ? editLibraryPage(sub)
                : librariesPage();
    else if (area === "playback") body = playbackPage();
    else if (area === "server") body = serverPage();
    else if (area === "connections")
      body =
        sub === "smtp"
          ? window.boshMail.page(
              parts[3] === "notifications" ? ["#settings/notifications/email", "Notifications"] : undefined,
            )
          : connectionsPage() + (window.boshNotifications?.connections() ?? "") + window.boshMail.section();
    // Areas other scripts draw (users.js, backups.js): boshAreas[id] = { page(parts), mount(parts) }.
    else if (window.boshAreas?.[area]) body = window.boshAreas[area].page(parts);
    else body = areaHead(area);
    view.innerHTML = `<div class="settings-page${area ? "" : " at-index"}">${settingsNav(area)}<div class="settings-body">${body}</div></div>`;
    S.flash = "";
    if (area === "libraries" && sub && sub !== "match" && sub !== "problems")
      mountLibraryForm(sub === "new" ? null : sub);
    if (area === "libraries" && !sub) S.scansMounted = true;
    window.boshAreas?.[area]?.mount?.(parts);
  }
  let firstPaint = true;
  addEventListener("load", () => {
    firstPaint = false;
  });

  /* Libraries */

  function libTabs(current) {
    const waiting = serverSample.needsMatch.filter((n) => !S.matched[n.id]).length;
    const tabs = [
      ["", "Libraries"],
      ["match", "Needs a match", waiting],
      ["problems", "Files with problems", serverSample.problems.length],
    ];
    return `<nav class="section-links lib-tabs" aria-label="Libraries sections">${tabs.map(([id, label, n]) => `<a href="#settings/libraries${id ? "/" + id : ""}"${id === current ? ' aria-current="page"' : ""}>${label}${n ? `<span class="tab-count">${n}</span>` : ""}</a>`).join("")}</nav>`;
  }

  function scanBlock(lib) {
    const s = S.scans[lib.id];
    if (!s) {
      const last = lib.locations
        .map((l) => l.lastScan)
        .filter(Boolean)
        .sort()
        .at(-1);
      return `<p class="lib-last">${svg("clock")}Last scanned ${when(last)}</p>`;
    }
    const stages = [
      ["found", "Found"],
      ["read", "Read"],
      ["grouped", "Grouped"],
      ["identified", "Identified"],
      ["fetched", "Fetched"],
    ];
    const doneAt = stages.findIndex(([k]) => s[k] < s.total);
    return `<div class="scan" role="group" aria-labelledby="scan-h-${lib.id}">
      <p class="scan-top"><strong id="scan-h-${lib.id}">${svg("busy", "spin")}Scanning</strong><span class="scan-left">${s.paceKnown ? `About ${s.left} ${s.left === 1 ? "minute" : "minutes"} left` : "Working out the time left…"}</span></p>
      <progress class="scan-bar" max="${s.total}" value="${s.fetched}" aria-label="${esc(lib.name)} scan, files fetched">${s.fetched}</progress>
      <ol class="adm-stages">${stages.map(([k, label], i) => `<li class="${i < doneAt || doneAt === -1 ? "done" : i === doneAt ? "now" : ""}"><span>${label}</span><b>${num(s[k])}</b></li>`).join("")}</ol>
    </div>`;
  }

  // Why a folder's missing files are kept: their drive can't be found, so many went at once, or some of each.
  function whyHeld({ missing, driveAway: away = 0, holdingMany }) {
    if (!away) return "So many went at once that Bosh is keeping them, in case they come back.";
    const one = away === 1;
    const until = `Bosh is keeping ${one ? "it" : away < missing ? "those" : "them"} until the drive is back.`;
    if (away >= missing) return `${one ? "It's" : "They're"} on a drive Bosh can't find. ${until}`;
    const some = `${num(away)} of them ${one ? "is" : "are"} on a drive Bosh can't find. ${until}`;
    return holdingMany
      ? `${some} So many of the others went at once that Bosh is keeping them too, in case they come back.`
      : some;
  }

  function locationRow(loc, lib) {
    const gone = S.goneConfirmed[loc.id];
    const finds =
      loc.finds === "watching" ? "Watching for changes" : `Checks for changes ${loc.every || "on a schedule"}`;
    const off = !loc.online && !gone;
    return `<li class="loc${off ? " is-offline" : ""}">
      <div class="loc-main">${svg(loc.path.startsWith("//") ? "disk" : "folder")}
        <div class="loc-text"><p class="path">${esc(loc.path)}</p>
        <p class="loc-meta">${gone ? "Forgotten: the files on disk are untouched" : `${finds} · Last scanned ${when(loc.lastScan)} · ${num(loc.files)} files`}</p></div>
        ${gone ? "" : `<span class="pill ${off ? "away" : "ok"}">${off ? "Offline" : "Online"}</span>`}
      </div>
      ${
        off
          ? `<div class="notice trouble loc-notice">${svg("offline")}<div><p><strong>Offline since ${when(loc.offlineSince)}.</strong> Bosh can't read this folder. Its ${num(loc.files)} files show as unavailable, and nothing has been removed: when the folder comes back, they return as they were.</p>
        <p class="loc-why">Check that the NAS is on and the share is mounted. If the files are gone for good, forget them and Bosh tidies up.</p>
        <div class="row-actions"><button type="button" class="btn secondary" data-check-loc="${loc.id}">${svg("scan")}Check again</button><button type="button" class="btn quiet danger" data-gone="${loc.id}">Forget files…</button></div></div></div>`
          : loc.online && loc.missing && !S.missingForgotten[loc.id]
            ? `<div class="notice trouble loc-notice">${svg("offline")}<div><p><strong>${num(loc.missing)} files missing.</strong> ${whyHeld(loc)}</p>
        <div class="row-actions"><button type="button" class="btn quiet danger" data-gone-missing="${loc.id}">Forget files…</button></div></div></div>`
            : ""
      }
    </li>`;
  }

  function libraryCard(lib, i) {
    const scanning = Boolean(S.scans[lib.id]);
    return `<li class="lib-card" data-lib="${lib.id}">
      <div class="lib-head">
        <span class="grip" aria-hidden="true" title="Drag to reorder">${svg("grip")}</span>
        <span class="lib-kind">${svg(lib.kind === "shows" ? "tv" : "film")}</span>
        <div class="lib-title"><h2>${esc(lib.name)}</h2><p>${lib.kind === "shows" ? "Shows" : "Movies"} · ${lib.locations.length} ${lib.locations.length === 1 ? "folder" : "folders"}</p></div>
        <div class="lib-order" role="group" aria-label="Order">
          <button type="button" class="icon-btn" data-move="-1" aria-label="Move ${esc(lib.name)} up"${i === 0 ? ' aria-disabled="true"' : ""}>${svg("up")}</button>
          <button type="button" class="icon-btn" data-move="1" aria-label="Move ${esc(lib.name)} down"${i === libs.length - 1 ? ' aria-disabled="true"' : ""}>${svg("down")}</button>
        </div>
        <div class="lib-actions">
          <button type="button" class="btn secondary" data-scan="${lib.id}"${scanning ? ' aria-disabled="true"' : ""}>${svg("scan")}${scanning ? "Scanning…" : "Scan now"}</button>
          <a class="btn quiet" href="#settings/libraries/${lib.id}" aria-label="Edit ${esc(lib.name)}">${svg("pencil")}Edit</a>
        </div>
      </div>
      <div class="lib-scan" id="scan-${lib.id}">${scanBlock(lib)}</div>
      <ul class="locs" aria-label="${esc(lib.name)} folders">${lib.locations.map((loc) => locationRow(loc, lib)).join("")}</ul>
    </li>`;
  }

  /* ---------- Background work (scanning.md → Background work) ---------- */

  // The four kinds, in the order they're built: seek previews first.
  const BG_KINDS = [
    {
      id: "previews",
      name: "Seek previews",
      what: "Pictures over the seek bar, one every few seconds of a video",
      made: "them",
      unit: "videos",
    },
    {
      id: "markers",
      name: "Intro and credits markers",
      what: "Skip intro and Next episode, where chapters don't give them",
      made: "them",
      unit: "episodes",
      shows: true,
    },
    {
      id: "chapters",
      name: "Chapter pictures",
      what: "A picture for each chapter, cut from the seek previews",
      made: "them",
      unit: "videos with chapters",
    },
    {
      id: "subtitles",
      name: "Subtitle extraction",
      what: "Text subtitles inside files, made ready before they're first chosen",
      made: "them",
      unit: "videos with text subtitles",
    },
  ];
  // Quiet hours as they stand: learned, or the administrator's own.
  // A time keeps its AM or PM on its line.
  const qFrom = () => (S.bg.hours === "learned" ? "3:00 AM" : S.bg.from).replace(" ", "\u00a0");
  const qTo = () => (S.bg.hours === "learned" ? "7:00 AM" : S.bg.to).replace(" ", "\u00a0");

  // Quiet hours, in Settings → Server: one setting for the whole server, as
  // every kind of heavy work that can wait uses them. Each choice saves on its own.
  function quietHoursSection() {
    const B = S.bg;
    const times = Array.from({ length: 24 }, (_, h) => `${h % 12 || 12}:00 ${h < 12 ? "AM" : "PM"}`);
    const sel = (id, v) =>
      `<select id="${id}">${times.map((t) => `<option${t === v ? " selected" : ""}>${t}</option>`).join("")}</select>`;
    return `<section class="pb-section" aria-labelledby="sv-quiet-h">
        <div class="pb-head"><h2 id="sv-quiet-h">Quiet hours</h2>${serverSaved("quiet")}</div>
        <p class="area-sub">When heavy work that can wait is done, like seek previews. <a href="#activity/tasks">See how it's going</a></p>
        <fieldset class="choice sv-quiet"><legend class="adm-sr">Quiet hours</legend>
          <label><input type="radio" name="bg-hours" value="learned"${B.hours === "learned" ? " checked" : ""}><span>Learn them from when things play<small>The four quietest hours, at least: now 3:00 AM to 7:00 AM.</small></span></label>
          <label><input type="radio" name="bg-hours" value="set"${B.hours === "set" ? " checked" : ""}><span>These hours<small>On the server's clock, Eastern Time.</small></span></label>
          ${B.hours === "set" ? `<div class="bg-times"><label for="bg-from">From</label>${sel("bg-from", B.from)}<label for="bg-to">to</label>${sel("bg-to", B.to)}</div>` : ""}
        </fieldset>
      </section>`;
  }

  // One line at the top of the Libraries tab: how the work on its files is
  // going lives in Activity → Tasks (activity.js), which gives the words.
  function bgSummary() {
    const line = window.boshTasks?.summary();
    if (!line) return '<p class="bg-summary" hidden></p>';
    return `<p class="bg-summary">${svg(line.done ? "check" : "clock")}<span>${line.text}</span> <a href="#activity/tasks">See Tasks</a></p>`;
  }

  // A library's own kinds, on its Edit page. Each saves on its own.
  // A library's language and country: the server's, as it changes, until
  // one is chosen (DESIGN.md#a-librarys-language-and-country: the line sets it apart).
  const placeFields = (place, prefix) =>
    `<div class="row sv-place">${chooseApart(`${prefix}-language`, "Language for titles and summaries", `The server’s (${S.server.language})`, languages, place.language)}${chooseApart(`${prefix}-country`, "Country", `The server’s (${S.server.country})`, countries, place.country)}</div>`;
  function libraryPlace(lib) {
    return `<section class="lib-place" aria-labelledby="lib-place-h">
      <div class="pb-head"><h2 id="lib-place-h">Language and country</h2>${savedMark(`libplace-${lib.id}`)}</div>
      <p class="area-sub">What its titles and summaries are fetched in, and the country for age ratings. Left on the server's, each follows the server's when that changes.</p>
      ${placeFields(lib, "lib")}
    </section>`;
  }
  function bgLibrary(lib) {
    const B = S.bg;
    const kinds = (B.first ? BG_KINDS.slice(0, 1) : BG_KINDS).filter((k) => !k.shows || lib.kind === "shows");
    const sizes = {
      previews: lib.kind === "shows" ? "11.2 GB" : "7.2 GB",
      markers: "210 MB",
      chapters: "64 MB",
      subtitles: "28 MB",
    };
    return `<section class="bg-lib" aria-labelledby="bg-lib-h">
      <div class="pb-head"><h2 id="bg-lib-h">Background work</h2>${savedMark("bglib")}</div>
      <p class="area-sub">What Bosh makes from the files in ${esc(lib.name)} when it bothers no one. <a href="#activity/tasks">See how it's going</a></p>
      ${kinds
        .map((k) => {
          const on = !B.off[k.id].includes(lib.id),
            gone = B.removed[`${lib.id}-${k.id}`];
          const hint = on
            ? `On. ${k.id === "previews" ? "The seek bar shows a picture of where it would go." : k.what + "."}`
            : gone
              ? `Off. What was made for ${esc(lib.name)} is removed.`
              : `Off. The ${sizes[k.id]} already made is kept, so it's back at once if you turn it on.`;
          return `<div class="bg-lib-row">${sw(`bg-${k.id}`, k.name, on, hint)}${!on && !gone ? `<button type="button" class="btn quiet danger" data-bg-remove="${k.id}" data-lib-id="${lib.id}">Remove ${sizes[k.id]} of ${k.name.toLowerCase()}…</button>` : ""}</div>`;
        })
        .join("")}
    </section>`;
  }

  // A copy's seek previews, in Copies and files. The mock's switch sets Tenet's
  // 1080p copy's; the others are made.
  const PREVIEWS_FAIL = "FFmpeg couldn't read the video stream at 1:12:40.";
  const NO_PICTURE = "The seek bar shows the time and chapter, without a picture.";
  function copyPreviews(c) {
    if (!online(c)) return c.id === "tenet-4k" ? "Made · 9 sheets, 3.4 MB" : "Waiting for its folder to come back";
    const st = c.id === "tenet-1080" ? S.bg.copy : "made";
    const lib = locById(c.location)?.lib;
    // Copies Bosh can't make them for: said plainly, with what players do instead, and no action.
    if (st === "strm") return `${svg("minus")}<span>None: .strm copies don't get them. ${NO_PICTURE}</span>`;
    if (st === "several")
      return `${svg("minus")}<span>None: copies in several files don't get them. ${NO_PICTURE}</span>`;
    if (st === "remote")
      return `${svg("minus")}<span>None: only copies in folders on this server get them. ${NO_PICTURE}</span>`;
    if (st === "off" || S.bg.off.previews.includes(lib?.id))
      return `Off for ${esc(lib.name)} · <a href="#settings/libraries/${lib.id}">Change</a>`;
    if (st === "making")
      return `${svg("busy", "spin")}<span>Being made now, since this page opened · ${pctOf(62)}</span>`;
    // After Try again: in line (it goes ahead of the backlog), then how far, then what came of it.
    if (st === "retrying")
      return S.bg.copyAt === "line"
        ? `${svg("busy", "spin")}<span>Trying again: next in line</span>`
        : `${svg("busy", "spin")}<span>Being made again, as you asked · ${pctOf(S.bg.copyAt)}</span>`;
    if (st === "failed")
      return `<span>Couldn't be made: ${PREVIEWS_FAIL}</span><button type="button" class="btn quiet" data-copy-retry>Try again</button>`;
    if (st === "again")
      return `<span>Failed again just now, the same way: ${PREVIEWS_FAIL}</span><button type="button" class="btn quiet" data-copy-retry>Try again</button>`;
    if (st === "waiting") return `${svg("clock")}<span>In line behind another title someone opened</span>`;
    if (st === "madenow") return `${svg("check")}<span>Made just now, when tried again · 9 sheets, 3.2 MB</span>`;
    return "Made · 9 sheets, 3.2 MB";
  }
  const pctOf = (n) => `<span class="num">${n}\u00a0%</span>`;
  // The file Copies and files shows: the mock's .strm and bucket copies of Tenet's 1080p.
  function copyFile(c) {
    if (c.id !== "tenet-1080") return c.file;
    if (S.bg.copy === "strm")
      return { ...c.file, path: "/volume1/media/Movies/Tenet (2020)/Tenet (2020) - 1080p.strm" };
    if (S.bg.copy === "several")
      return { ...c.file, path: "/volume1/media/Movies/Tenet (2020)/Tenet (2020) - 1080p - cd1.mkv" };
    if (S.bg.copy === "remote")
      return { ...c.file, path: "s3://media-archive/Movies/Tenet (2020)/Tenet.2020.1080p.WEB-DL.DDP5.1.H.264.mkv" };
    return c.file;
  }

  // Redraws what shows Background work, keeping the page (and a library's form) as it was.
  function bgRefresh() {
    const quiet = view.querySelector('[aria-labelledby="sv-quiet-h"]');
    if (quiet) quiet.outerHTML = quietHoursSection();
    const top = view.querySelector(".bg-summary");
    if (top) top.outerHTML = bgSummary();
    const own = view.querySelector(".bg-lib");
    const lib = own && libs.find((l) => l.id === location.hash.split("/")[2]);
    if (own && lib) own.outerHTML = bgLibrary(lib);
  }

  function librariesPage() {
    return `${areaHead("libraries", { extra: `<a class="btn primary" href="#settings/libraries/new">${svg("plus")}Add a library</a>` })}
      ${libTabs("")}
      ${bgSummary()}
      <p class="order-line" id="order-help">People see libraries in this order. Drag one by its handle, or use its arrows. <span class="saved-note" id="order-saved" hidden>${svg("check")}Order saved</span></p>
      <ol class="lib-list" id="lib-list">${libs.map(libraryCard).join("")}</ol>`;
  }

  function editLibraryPage(id) {
    const lib = id && libs.find((l) => l.id === id);
    if (id && !lib)
      return `${areaHead("libraries", { title: "No such library", back: ["#settings/libraries", "Libraries"] })}<p>That library isn't on this server any more.</p>`;
    return `${areaHead("libraries", { guide: "folders", title: lib ? lib.name : "Add a library", back: ["#settings/libraries", "Libraries"] })}
      <p class="area-line">${lib ? "Its name, kind and folders. A folder added is scanned at once; one taken away takes its copies with it." : "Choose what kind it is and the folders it reads. Bosh scans them as soon as you add it."}</p>
      <div class="form-host" id="lib-form-host"></div>
      ${lib ? libraryPlace(lib) : ""}
      ${lib ? bgLibrary(lib) : ""}
      ${lib ? `<section class="danger-zone"><h2>Remove this library</h2><p>Removes ${esc(lib.name)} and its works from Bosh. The files on disk stay as they are. Watch history and ratings for works in no other library go too.</p><button type="button" class="btn quiet danger" data-remove-lib="${lib.id}">Remove ${esc(lib.name)}…</button></section>` : ""}`;
  }
  let formHandle;
  function mountLibraryForm(id) {
    const host = document.getElementById("lib-form-host");
    if (!host) return;
    if (!window.libraryForm) {
      host.innerHTML = '<p class="hint">The library form is loading…</p>';
      return;
    }
    const lib = id && libs.find((l) => l.id === id);
    if (!lib) S.newPlace = { language: null, country: null };
    formHandle?.destroy?.();
    formHandle = libraryForm.render(host, {
      library: lib
        ? { name: lib.name, kind: lib.kind, locations: lib.locations.map((l) => ({ path: l.path })) }
        : undefined,
      serverName: serverSample.name,
      // A new library's place is chosen in the form; an existing one's has its own section.
      place: lib ? undefined : () => placeFields(S.newPlace, "new-lib"),
      submitLabel: lib ? "Save" : "Add library",
      idPrefix: "adm-lf",
      onCancel: () => {
        location.hash = "#settings/libraries";
      },
      onSave: (saved) => {
        if (lib) {
          lib.name = saved.name;
          lib.kind = saved.kind;
          const kept = lib.locations.filter((l) => saved.locations.some((s) => s.path === l.path));
          const added = saved.locations
            .filter((s) => !lib.locations.some((l) => l.path === s.path))
            .map((s, i) => ({
              id: `loc-${lib.id}-${Date.now()}-${i}`,
              path: s.path,
              finds: "watching",
              online: true,
              lastScan: null,
              files: 0,
            }));
          lib.locations = [...kept, ...added];
          syncSidebar();
          S.flash = `Saved ${esc(lib.name)}.${added.length ? " Scanning the new folder now." : ""}`;
          if (added.length) startScan(lib.id, 640);
        } else {
          const nid = "lib-" + Date.now();
          libs.push({
            id: nid,
            name: saved.name,
            kind: saved.kind,
            language: S.newPlace.language,
            country: S.newPlace.country,
            locations: saved.locations.map((s, i) => ({
              id: `loc-${nid}-${i}`,
              path: s.path,
              finds: "watching",
              online: true,
              lastScan: null,
              files: 0,
            })),
          });
          syncSidebar();
          S.flash = `Added ${esc(saved.name)}. Its first scan has started; works appear as they're found.`;
          startScan(nid, 860);
        }
        location.hash = "#settings/libraries";
      },
    });
  }
  // The sidebar follows the libraries' shared order and names.
  function syncSidebar() {
    const playlistsLib = accessibleLibraries.find((l) => l.id === "playlists");
    const next = libs.map((lib) => {
      const known = accessibleLibraries.find((a) => a.id === lib.id);
      return known
        ? Object.assign(known, { name: lib.name })
        : { id: lib.id, name: lib.name, kind: lib.kind, items: [], icon: lib.kind === "shows" ? P.tv : P.film };
    });
    accessibleLibraries.splice(0, accessibleLibraries.length, ...next, ...(playlistsLib ? [playlistsLib] : []));
    paintDestinations();
  }

  // Scans: a library's progress through found, read, grouped, identified, fetched.
  const timers = {};
  function startScan(id, total) {
    const lib = libs.find((l) => l.id === id);
    if (!lib || timers[id]) return;
    const s = (S.scans[id] = {
      found: 0,
      read: 0,
      grouped: 0,
      identified: 0,
      fetched: 0,
      total: total || Math.max(120, lib.locations.reduce((n, l) => n + (l.online ? l.files : 0), 0) || 300),
      paceKnown: false,
      left: 0,
    });
    say(`Scanning ${lib.name}.`);
    let tick = 0;
    timers[id] = setInterval(() => {
      tick++;
      const step = s.total / 14;
      s.found = Math.min(s.total, s.found + step * 2.2);
      s.read = Math.min(s.found, s.read + step * 1.6);
      s.grouped = Math.min(s.read, s.grouped + step * 1.6);
      s.identified = Math.min(s.grouped, s.identified + step * 1.3);
      s.fetched = Math.min(s.identified, s.fetched + step * 1.1);
      ["found", "read", "grouped", "identified", "fetched"].forEach((k) => {
        s[k] = Math.round(s[k]);
      });
      if (tick >= 4) {
        s.paceKnown = true;
        s.left = Math.max(1, Math.ceil((s.total - s.fetched) / step / 3));
      }
      if (s.fetched >= s.total) {
        clearInterval(timers[id]);
        delete timers[id];
        delete S.scans[id];
        lib.locations.forEach((l) => {
          if (l.online) l.lastScan = "2026-11-24T09:31";
        });
        say(`${lib.name} scan finished. ${num(s.total)} files, all identified.`);
      }
      paintScan(id);
    }, 900);
    paintScan(id);
  }
  function paintScan(id) {
    const box = document.getElementById("scan-" + id),
      lib = libs.find((l) => l.id === id);
    if (!box || !lib) return;
    box.innerHTML = scanBlock(lib);
    const btn = view.querySelector(`[data-scan="${id}"]`);
    if (btn) {
      const on = Boolean(S.scans[id]);
      btn.toggleAttribute("aria-disabled", on);
      if (on) btn.setAttribute("aria-disabled", "true");
      btn.lastChild.textContent = on ? "Scanning…" : "Scan now";
    }
  }

  function moveLibrary(id, by) {
    const i = libs.findIndex((l) => l.id === id),
      j = i + by;
    if (i < 0 || j < 0 || j >= libs.length) return;
    const [lib] = libs.splice(i, 1);
    libs.splice(j, 0, lib);
    orderSaved(lib, j);
  }
  function orderSaved(lib, position) {
    syncSidebar();
    const list = document.getElementById("lib-list");
    list.innerHTML = libs.map(libraryCard).join("");
    const note = document.getElementById("order-saved");
    note.hidden = false;
    say(`${lib.name} moved to ${position + 1} of ${libs.length}. Order saved.`);
    return list;
  }

  /* Needs a match */

  // With no TMDB key (?tmdb=off), what no provider has looked up waits for one.
  const waitingFor = (sc) =>
    sc.list.length || S.tmdb.key !== "none"
      ? sc.waiting || ""
      : "Waiting for a metadata provider (Settings → Connections).";
  function matchItem(n) {
    const lib = libs.find((l) => l.id === n.library);
    const sc = scoring[n.id] || { list: [] };
    const done = S.matched[n.id];
    const parsedBits = Object.entries(n.parsed)
      .map(([k, v]) => `<span><span class="k">${cap(k)}</span> ${esc(String(v))}</span>`)
      .join("");
    const folder = n.path.slice(0, n.path.lastIndexOf("/") + 1),
      fileName = n.path.slice(folder.length);
    const kind = n.library === "shows" ? "Show" : "Movie";
    return `<li class="match-item${done ? " is-done" : ""}" id="item-${n.id}">
      <div class="match-head">
        <h2 class="match-name">${svg(kind === "Show" ? "tv" : "film")}${esc(n.parsed.title)}${n.parsed.year ? ` <span class="media-meta">${n.parsed.year}</span>` : ""}</h2>
        <p class="path"><span class="dir">${esc(folder)}</span>${esc(fileName)}</p>
        <p class="parsed" aria-label="Parsed from the path">${parsedBits}</p>
        <p class="match-why">${esc(lib?.name || "")} · ${(n.files || 1) === 1 ? "1 file" : `${n.files} files`} · ${esc(waitingFor(sc))} Meanwhile it's in the library as “${esc(n.parsed.title)}”, marked as waiting, and plays like any other.</p>
      </div>
      ${
        done
          ? `<div class="notice done" role="status">${svg("check")}<div><p>${done.text}</p><button type="button" class="btn quiet" data-undo-match="${n.id}">Undo</button></div></div>`
          : `${n.alike ? `<label class="alike"><input type="checkbox" checked data-alike="${n.id}"> Also match the ${n.alike} other files named alike in ${esc(folder.split("/").slice(-3, -1).join("/"))}</label>` : ""}
        ${candidateList(
          n.id,
          sc.list.map(([id, s, r]) => [id, s, r]),
        )}
        <details class="more-ways"${sc.list.length ? "" : " open"}><summary>${svg("down", "chev")}Not these? Search again, enter an id, or mark it as your own</summary>${otherWays(n.id, { title: n.parsed.title, year: n.parsed.year, kind })}</details>`
      }
    </li>`;
  }
  function matchPage() {
    const waiting = serverSample.needsMatch;
    return `${areaHead("libraries", { guide: "match", title: "Needs a match", back: ["#settings/libraries", "Libraries"] })}
      ${libTabs("match")}
      <p class="area-line">Movies and shows Bosh couldn't match with confidence, each with what it read from the path and its best candidates. A choice for a movie can go to others in its folder named alike, and a show's goes to all its episodes.</p>
      ${waiting.length ? `<ol class="match-list">${waiting.map(matchItem).join("")}</ol>` : `<p class="empty-line">Nothing needs a match.</p>`}`;
  }
  function chooseMatch(ctx, candId, how) {
    const n = serverSample.needsMatch.find((x) => x.id === ctx);
    if (!n) return chooseFix(ctx, candId);
    const c = candId && byId(candId);
    const alike = n.alike && view.querySelector(`[data-alike="${ctx}"]`)?.checked;
    S.matched[ctx] = {
      text:
        how === "own"
          ? `<strong>${esc(n.parsed.title)}</strong> is now your own. It keeps the name from its path; fill in the rest on its page.`
          : `Matched to <strong>${esc(c.title)} (${c.year})</strong>${alike ? `, with the ${n.alike} other files named alike` : ""}. Bosh is fetching its details; it keeps playing meanwhile.`,
    };
    const li = document.getElementById("item-" + ctx);
    // Chosen from the work's own page: said there, under its title.
    if (!li) {
      dialog.close();
      const text = S.matched[ctx].text;
      view.querySelector(".state-notice.is-match")?.remove();
      say(text.replace(/<[^>]+>/g, ""));
      flashOnPage(text);
      refreshCounts();
      return;
    }
    li.outerHTML = matchItem(n);
    const fresh = document.getElementById("item-" + ctx);
    fresh.querySelector("[data-undo-match]").focus();
    say(fresh.querySelector(".notice p").textContent);
    refreshCounts();
  }
  function refreshCounts() {
    const tabs = view.querySelector(".lib-tabs");
    if (tabs) tabs.outerHTML = libTabs(location.hash.split("/")[2] || "");
    window.boshNotifications?.paint();
  }

  /* Files with problems */

  function problemsPage() {
    return `${areaHead("libraries", { guide: "problems", title: "Files with problems", back: ["#settings/libraries", "Libraries"] })}
      ${libTabs("problems")}
      <p class="area-line">Files Bosh couldn't read or probe, with the reason. They never stop the rest of a scan, and each is tried again on the next one.</p>
      <ul class="problem-list">${serverSample.problems
        .map((p, i) => {
          const checked = S.problemsChecked[i];
          return `<li>${svg("file")}<div class="problem-text"><p class="path">${esc(p.path)}</p><p class="reason">${esc(p.reason)}</p>
          <p class="problem-meta" id="problem-${i}" aria-live="polite">${checked === "busy" ? "Trying it again…" : checked ? `Tried again ${when("2026-11-24T09:31")}: still the same.` : `Since ${when(p.since)} · Tried again on the next scan`}</p></div>
          <button type="button" class="btn secondary" data-retry-problem="${i}"${checked === "busy" ? ' aria-disabled="true"' : ""}>${svg("scan")}Try again now</button></li>`;
        })
        .join("")}</ul>`;
  }

  /* Playback */

  function sw(id, label, checked, desc, disabled = false) {
    return `<div class="switch-row"><label class="switch" for="${id}"><input type="checkbox" role="switch" id="${id}"${checked ? " checked" : ""}${disabled ? " disabled" : ""}${desc ? ` aria-describedby="${id}-desc"` : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">${label}</span></label>${desc ? `<p class="hint" id="${id}-desc">${desc}</p>` : ""}</div>`;
  }
  function savedMark(key) {
    return `<span class="saved-note" id="saved-${key}"${S.pb.saved[key] ? "" : " hidden"}>${svg("check")}Saved</span>`;
  }
  // The space converted downloads may take in the data folder: 1 GB to 100 TB,
  // in decimal units, as GB or TB. Past it, the oldest ready ones no device is
  // collecting are cleared, and made again when their device asks.
  // In use now: nearly all of it while a download waits for room (Tasks' scene).
  const budgetUsed = () => (window.boshTasks?.scene?.() === "dlroom" ? 48.8 : 12.4);
  const budgetText = (gbs) => (gbs >= 1000 ? `${+(gbs / 1000).toFixed(2)} TB` : `${+gbs.toFixed(1)} GB`);
  function saveBudget(gbs, unit, focusId) {
    Object.assign(S.pb, { budget: gbs, budgetUnit: unit });
    S.pb.saved.budget = true;
    route();
    say(`Space for converted downloads: ${budgetText(gbs)}. Saved.`);
    view.querySelector(`#${focusId}`).focus();
  }
  function budgetSection() {
    const pb = S.pb;
    const shown = pb.budgetUnit === "TB" ? +(pb.budget / 1000).toFixed(3) : pb.budget;
    const under = pb.budget < budgetUsed();
    return `<section class="pb-section" aria-labelledby="dlb-h">
        <div class="pb-head"><h2 id="dlb-h">Downloads</h2>${savedMark("budget")}</div>
        <div class="field pb-budget"><label for="pb-budget">Space for converted downloads</label>
          <div class="unit-field"><input id="pb-budget" type="number" inputmode="decimal" min="0" step="${pb.budgetUnit === "TB" ? "0.001" : "1"}" value="${shown}" aria-describedby="pb-budget-hint"><div class="control"><select id="pb-budget-unit" aria-label="Unit"><option${pb.budgetUnit === "GB" ? " selected" : ""}>GB</option><option${pb.budgetUnit === "TB" ? " selected" : ""}>TB</option></select>${svg("down", "chev")}</div></div>
          <p class="hint" id="pb-budget-hint">Converted downloads wait in the data folder for up to 7 days. Once collected, they stay for up to 30, ready for another device. When it’s full, those already collected go first, then the oldest. They’re made again when asked.</p>
          <p class="pb-budget-use${under ? " is-under" : ""}" id="pb-budget-use">${under ? `${svg("alert")}<span>${budgetUsed()} GB is in use now, so some are cleared within the hour, those already collected first.</span>` : `<span><b>${budgetUsed()} GB</b> in use now.</span>`} <a href="#activity/downloads">See the queue in Activity</a></p>
        </div>
        ${pb.budget !== 50 ? '<button type="button" class="btn quiet" data-budget-default>Use the default, 50 GB</button>' : ""}
      </section>`;
  }
  // Low disk space: the smaller of the two applies to each disk. The point
  // where downloads under way stop is the server's own, and stays under it.
  function lowDiskSection() {
    const pb = S.pb;
    const field = (id, label, value, most) =>
      `<div class="field num"><label for="${id}">${label}</label><input id="${id}" type="number" inputmode="numeric" min="1" max="${most}" value="${value}"></div>`;
    return `<section class="pb-section" aria-labelledby="low-h">
        <div class="pb-head"><h2 id="low-h">Low disk space</h2>${savedMark("low")}</div>
        <p class="area-sub">When a disk has less free than the smaller of these, administrators are told and new downloads wait.</p>
        <div class="row limits">
          ${field("pb-low-gb", "Free space, in GB", pb.lowGb, 1000)}
          ${field("pb-low-percent", "Share of the disk, in %", pb.lowPercent, 50)}
        </div>
        <p class="hint">On a large disk, the free space is usually the smaller. Downloads under way always stop at 1 GB free, or at 5% of a disk smaller than 20 GB, and a disk is always low by then.</p>
        ${pb.lowGb !== 5 || pb.lowPercent !== 5 ? '<button type="button" class="btn quiet" data-low-defaults>Use the defaults, 5 GB and 5%</button>' : ""}
      </section>`;
  }
  function playbackPage() {
    const pb = S.pb;
    const changedLimits = pb.conversions !== 4 || pb.streams !== 8;
    return `${areaHead("playback")}
      ${pb.restart ? `<div class="notice trouble restart" role="status">${svg("restart")}<div><p>${pb.restart === "busy" ? "Restarting Bosh…" : pb.restart === "done" ? "Bosh restarted, and the new scratch folder is in use." : "<strong>Restart Bosh to use the new scratch folder.</strong> Until then, conversions use the old one."}</p>${pb.restart === "needed" ? '<button type="button" class="btn secondary" data-restart>Restart now…</button>' : ""}</div></div>` : ""}
      <section class="pb-section" aria-labelledby="tc-h">
        <div class="pb-head"><h2 id="tc-h">Transcoder</h2><span class="pill ok">Running</span></div>
        <p class="area-sub">Converts what a device can't play as it is. It runs FFmpeg, fenced in to read media and write only its scratch folder. What it's converting now is in <a href="#activity">Activity</a>.</p>
        <dl class="facts">
          <div><dt>Address</dt><dd><span class="mono">http://127.0.0.1:2675</span>, started and managed by Bosh</dd></div>
          <div><dt>Hardware found</dt><dd>Intel Quick Sync (UHD Graphics 600): encodes H.264 and HEVC, decodes 10-bit HEVC, tone maps HDR</dd></div>
          <div><dt>Cores</dt><dd>4, all of them available to it</dd></div>
          <div><dt>Kept to its folders</dt><dd>Yes <span class="adm-muted">· Landlock</span></dd></div>
          <div><dt>Checked</dt><dd id="tc-checked" aria-live="polite">${pb.checking ? "Checking…" : cap(when(pb.checked))}</dd></div>
        </dl>
        <button type="button" class="btn secondary" data-check-tc${pb.checking ? ' aria-disabled="true"' : ""}>${svg("scan")}Check again</button>
      </section>
      <section class="pb-section" aria-labelledby="lim-h">
        <div class="pb-head"><h2 id="lim-h">Limits</h2>${savedMark("limits")}</div>
        <p class="area-sub">How much it does at once. The defaults follow the hardware: with a hardware encoder, 4 video conversions; all streams, twice that, since copying and converting audio are cheap.</p>
        <div class="row limits">
          <div class="field num"><label for="pb-conversions">Video conversions</label><div class="stepper"><button type="button" data-adm-step="pb-conversions" data-by="-1" aria-label="Fewer video conversions">${svg("minus")}</button><input id="pb-conversions" type="number" inputmode="numeric" min="1" max="32" value="${pb.conversions}" aria-describedby="pb-conversions-hint"><button type="button" data-adm-step="pb-conversions" data-by="1" aria-label="More video conversions">${svg("plus")}</button></div><p class="hint" id="pb-conversions-hint">Default 4, for a hardware encoder. Each one plays to one device.</p></div>
          <div class="field num"><label for="pb-streams">All streams</label><div class="stepper"><button type="button" data-adm-step="pb-streams" data-by="-1" aria-label="Fewer streams">${svg("minus")}</button><input id="pb-streams" type="number" inputmode="numeric" min="1" max="64" value="${pb.streams}" aria-describedby="pb-streams-hint"><button type="button" data-adm-step="pb-streams" data-by="1" aria-label="More streams">${svg("plus")}</button></div><p class="hint" id="pb-streams-hint">Default 8: twice the conversions, since playing a file as it is costs little.</p></div>
        </div>
        ${changedLimits ? '<button type="button" class="btn quiet" data-limit-defaults>Use the defaults</button>' : ""}
      </section>
      <section class="pb-section" aria-labelledby="vc-h">
        <div class="pb-head"><h2 id="vc-h">Video conversion</h2>${savedMark("conversion")}</div>
        ${sw("pb-conversion", "Convert video for devices that can't play it", pb.conversion, pb.conversion ? "On: a device gets every copy, converted where it needs to be." : "Off: devices play only copies whose video they can play as it is, and say why when they can't. Audio is still converted.")}
      </section>
      ${budgetSection()}
      <section class="pb-section" aria-labelledby="sub-h">
        <div class="pb-head"><h2 id="sub-h">Subtitles</h2>${savedMark("subs")}</div>
        <fieldset class="choice"><legend>Picture subtitles (PGS, VobSub, DVB), for players that can't draw them</legend>
          <label><input type="radio" name="pb-pictures" value="burn"${pb.pictureSubs === "burn" ? " checked" : ""}><span>Burn them into the picture<small>Converts the video while they show</small></span></label>
          <label><input type="radio" name="pb-pictures" value="off"${pb.pictureSubs === "off" ? " checked" : ""}><span>Leave them out on those players<small>Text subtitles still show</small></span></label>
        </fieldset>
        <p class="hint pb-moved">Text subtitles inside files are made ready ahead of time as background work, which each library turns on or off. <a href="#settings/libraries/library">A library's Edit page</a></p>
      </section>
      <section class="pb-section" aria-labelledby="scr-h">
        <div class="pb-head"><h2 id="scr-h">Scratch folder</h2><span class="pill">Needs a restart</span></div>
        <form class="row" id="scratch-form" novalidate>
          <div class="field grow"><label for="pb-scratch">Where conversions are written while they play</label><input id="pb-scratch" class="mono" value="${esc(pb.scratch)}" spellcheck="false" aria-describedby="pb-scratch-hint"><p class="hint" id="pb-scratch-hint">A fast disk with room for a few gigabytes. Changing it takes effect after a restart.</p></div>
          <button class="btn secondary">Save</button>
        </form>
      </section>
      ${lowDiskSection()}`;
  }

  /* Server: phase 1a has only what setup's Your server step can skip */

  // The same lists as setup's (signin.html).
  const languages = [
    "Deutsch",
    "English",
    "Español",
    "Français",
    "Italiano",
    "Nederlands",
    "Português",
    "Svenska",
    "日本語",
  ];
  const countries = [
    "Australia",
    "Canada",
    "France",
    "Germany",
    "Ireland",
    "Netherlands",
    "New Zealand",
    "Spain",
    "United Kingdom",
    "United States",
  ];
  const choose = (id, label, options, value) =>
    `<div class="field"><label for="${id}">${label}</label><div class="control"><select id="${id}">${options.map((o) => `<option${o === value ? " selected" : ""}>${esc(o)}</option>`).join("")}</select>${svg("down", "chev")}</div></div>`;
  // `servers` first (the choice that follows the server's), then a line, then `options`.
  const chooseApart = (id, label, servers, options, value) =>
    `<div class="field"><label for="${id}">${label}</label><div class="control"><select id="${id}"><option value=""${value ? "" : " selected"}>${esc(servers)}</option><hr>${options.map((o) => `<option${o === value ? " selected" : ""}>${esc(o)}</option>`).join("")}</select>${svg("down", "chev")}</div></div>`;
  const serverSaved = (key) =>
    `<span class="saved-note" id="saved-${key}"${S.server.saved[key] ? "" : " hidden"}>${svg("check")}Saved</span>`;
  // A saved zone Bosh's time zone database no longer has: ?zone=unknown#settings/server.
  let zoneUnknown = new URLSearchParams(location.search).get("zone") === "unknown";
  const zones = [
    "The computer Bosh runs on: America/New York (GMT-5)",
    "America/Chicago (GMT-6)",
    "America/Los Angeles (GMT-8)",
    "Europe/London (GMT)",
  ];
  function setZone(zone) {
    S.server.zone = zone;
    S.server.saved.zone = true;
    zoneUnknown = false;
    route();
    view.querySelector("#sv-zone").focus();
    say("Saved.");
  }
  function serverPage() {
    const sv = S.server;
    return `${areaHead("server")}
      <section class="pb-section" aria-labelledby="sv-name-h">
        <div class="pb-head"><h2 id="sv-name-h">Name</h2>${serverSaved("name")}</div>
        <div class="field sv-name"><label for="sv-name">Server name</label><input id="sv-name" value="${esc(serverSample.name)}" autocomplete="off" aria-describedby="sv-name-hint"><p class="hint" id="sv-name-hint">People see it when they sign in, and in their apps.</p></div>
      </section>
      <section class="pb-section" aria-labelledby="sv-art-h">
        <div class="pb-head"><h2 id="sv-art-h">Sign-in page</h2></div>
        ${sw("sv-art", "Show artwork behind sign-in", false, "Anyone who opens the sign-in page can see this picture. Bosh chooses a backdrop from a title every profile can see.")}
      </section>
      <section class="pb-section" aria-labelledby="sv-place-h">
        <div class="pb-head"><h2 id="sv-place-h">Language and country</h2>${serverSaved("place")}</div>
        <p class="area-sub">The language Bosh uses for titles and summaries, and the country for age ratings and streaming services. Bosh's own screens stay in English.</p>
        <div class="row sv-place">${choose("sv-language", "Language for titles and summaries", languages, sv.language)}${choose("sv-country", "Country", countries, sv.country)}</div>
        ${sv.refetch.length ? `<div class="notice trouble" role="status">${svg("busy")}<p>${sv.refetch.join(" ")} This runs in the background, and each work keeps what it has until then.</p></div>` : ""}
      </section>
      <section class="pb-section" aria-labelledby="sv-zone-h">
        <div class="pb-head"><h2 id="sv-zone-h">Time zone</h2>${serverSaved("zone")}</div>
        <p class="area-sub">The daily backup runs by this clock, and a profile's age limit goes up on their birthday by it.</p>
        ${zoneUnknown ? `<div class="notice trouble" role="status">${svg("clock")}<div><p><strong>Bosh doesn't recognize the saved time zone US/Pacific-New. It uses America/New York until you choose another.</strong></p><button type="button" class="btn secondary" data-sv-host-zone>Use the server's own</button></div></div>` : ""}
        <div class="row">${choose("sv-zone", "Server time zone", zones, sv.zone)}</div>
      </section>
      <section class="pb-section" aria-labelledby="sv-history-h">
        <div class="pb-head"><h2 id="sv-history-h">History</h2>${serverSaved("history")}</div>
        <p class="area-sub">How long Activity keeps who played what. Watched marks and resume points stay whatever you choose. Backups hold History as it was when they were made.</p>
        <div class="row">${choose("sv-history", "Keep plays for", ["3 months", "1 year", "2 years", "Forever"], sv.history)}</div>
      </section>
      ${quietHoursSection()}`;
  }

  /* Connections: TMDB, followed by the sections from other integrations. */

  function connectionsPage() {
    const t = S.tmdb,
      k = t.key;
    const keyText =
      k === "built-in"
        ? "Bosh's own, built into this copy"
        : k === "yours" || k === "environment"
          ? `Yours, ending in <span class="mono">${esc(t.last)}</span>`
          : "None";
    return `${areaHead("connections")}
      <section class="pb-section" aria-labelledby="tmdb-h">
        <div class="pb-head"><h2 id="tmdb-h">TMDB</h2>${k === "none" ? '<span class="pill bad">No key</span>' : '<span class="pill ok">Working</span>'}<span class="saved-note" id="saved-tmdb"${t.saved ? "" : " hidden"}>${svg("check")}Saved</span></div>
        <p class="area-sub">The free movie and TV database Bosh matches against. Titles, summaries, artwork and age ratings come from it.</p>
        ${k === "none" ? `<div class="notice problem">${svg("alert")}<div><p>TMDB needs a key. Until you add one, movies and shows aren't matched: they play under the titles their files' and folders' names give, and wait for a match.</p><p><a href="#settings/libraries/match">See what's waiting</a></p></div></div>` : ""}
        <dl class="facts">
          <div><dt>Key</dt><dd>${keyText}</dd></div>
          ${k === "none" ? "" : `<div><dt>Checked</dt><dd>${cap(when(t.checked))}</dd></div>`}
        </dl>
        ${
          k === "built-in"
            ? '<p class="area-sub">This copy comes with a key, so there\'s nothing to set.</p>'
            : k === "environment"
              ? `<p class="rp-locked">${svg("lock")}<span>Set by <span class="mono">BOSH_TMDB_API_KEY</span> in the server’s environment.</span></p>`
              : `
        <form id="tmdb-form" novalidate>
          <div class="field"><label for="tmdb-key">${k === "yours" ? "Replace your key" : "TMDB API key"}</label><div class="control"><input id="tmdb-key" type="password" class="mono has-toggle" autocomplete="off" spellcheck="false" autocapitalize="none" aria-describedby="tmdb-key-hint"><button type="button" class="reveal" aria-pressed="false" aria-controls="tmdb-key">Show</button></div><p class="hint" id="tmdb-key-hint">The API key from your TMDB account's API settings, 32 letters and numbers. Bosh checks it with TMDB before saving.</p></div>
          <div class="row-actions"><button class="btn secondary">Save</button><a class="btn quiet" href="https://www.themoviedb.org/settings/api" target="_blank" rel="noopener">Get a key at themoviedb.org<span class="adm-sr"> (opens in a new tab)</span></a>${k === "yours" ? '<button type="button" class="btn quiet danger" data-tmdb-remove>Remove your key…</button>' : ""}</div>
        </form>`
        }
        <p class="credit"><img class="credit-logo" src="credits/tmdb.svg" width="96" height="12" alt="TMDB"><span>This product uses the TMDB API but is not endorsed or certified by TMDB.</span></p>
      </section>`;
  }

  /* ---------- A work's page ---------- */

  const NUM = (id) => id.replace("film-", "");
  function copiesOf(film) {
    const listed = serverSample.copies[film[0]];
    if (listed) return listed;
    const [, title, year] = film,
      [, res, range] = formats[film[0]] || [, "1080p", "SDR"];
    const name = title.replace(/ \(\d{4}\)$/, ""),
      dots = name.replace(/[^A-Za-z0-9]+/g, ".").replace(/\.$/, "");
    const is4k = res === "4K";
    const loc = serverSample.unavailable.includes(film[0]) ? "loc-movies-4k" : "loc-movies";
    return [
      {
        id: film[0] + "-copy",
        edition: "Theatrical",
        resolution: res,
        hdr: range,
        audio: "Dolby Digital Plus 5.1",
        size: is4k ? "19.6 GB" : "6.2 GB",
        location: loc,
        file: {
          path: `${locById(loc)?.path || "/volume1/media/Movies"}/${name} (${year})/${dots}.${year}.${is4k ? "2160p" : "1080p"}.mkv`,
          container: "Matroska",
          video: is4k
            ? "HEVC Main 10 · 3840×2160 · 23.976 fps · 16.2 Mbps"
            : "H.264 High · 1920×1080 · 23.976 fps · 6.1 Mbps",
          hdr: range === "SDR" ? "None (SDR)" : range,
          audio: ["English · E-AC-3 5.1 (default)", "English · AAC 2.0"],
          subtitles: ["English · SubRip", "English · SubRip · SDH"],
          runtime: "",
          probed: "2026-11-12T02:10",
        },
      },
    ];
  }
  const online = (copy) => locById(copy.location)?.online !== false;
  const copyWhere = (copy) => {
    const l = locById(copy.location);
    return l ? `${l.lib.name}${l.path.startsWith("//") ? " on " + l.path.split("/")[2] : ""}` : "This server";
  };
  // The copy, for the work's playback menu (index.html → playLine), when
  // there are several: what plays here in a word, which are offline, and
  // the choice as radios.
  window.boshCopies = (id) => {
    const film = films.find((f) => f[0] === id);
    if (!film) return null;
    const copies = copiesOf(film);
    if (copies.length < 2) return null;
    const choice = S.copyChoice[id] || "auto";
    const auto = copies.find(online) || copies[0];
    const playing = choice === "auto" ? auto : copies.find((c) => c.id === choice);
    const offline = copies
      .filter((c) => !online(c))
      .map((c) => c.resolution)
      .join(" and ");
    // Watchers get the copy in plain words: what it's like, not its formats
    // (those, the size and the library are for administrators).
    const editions = new Set(copies.map((c) => c.edition)).size > 1;
    const label = (c) => `${editions ? esc(c.edition) + " · " : ""}${esc(c.resolution)}`;
    const plain = (c) =>
      c.resolution === "4K"
        ? `Best picture${c.hdr !== "SDR" ? ", in HDR" : ""}`
        : c.hdr === "SDR"
          ? "Plays on every device"
          : "HDR";
    const detail = (c) =>
      mock.admin
        ? `<small>${esc(c.hdr)} · ${esc(c.audio)}</small><small>${esc(c.size)} · ${esc(copyWhere(c))}${online(c) ? "" : ' · <b class="off">Offline</b>'}</small>`
        : online(c)
          ? `<small>${plain(c)}</small>`
          : `<small>${plain(c)}</small><small class="off">Offline: its folder can't be reached</small>`;
    return {
      summary: choice === "auto" ? playing.resolution : `${playing.edition} ${playing.resolution}`,
      offline,
      fieldset: `<fieldset><legend>Copy</legend>
          <label class="copy-opt"><input type="radio" name="copy" value="auto"${choice === "auto" ? " checked" : ""}><span><strong>Best for each device</strong><small>Bosh picks what plays best on each screen. Here, ${esc(auto.resolution)}.</small></span></label>
          ${copies.map((c) => `<label class="copy-opt${online(c) ? "" : " is-off"}"><input type="radio" name="copy" value="${c.id}"${choice === c.id ? " checked" : ""}${online(c) ? "" : " disabled"}><span><strong>${label(c)}</strong>${detail(c)}</span></label>`).join("")}
        </fieldset>`,
    };
  };
  // A number keeps its unit on the same line.
  const units = (text) => esc(text).replace(/ (Mbps|kbps|fps|GB|MB)\b/g, "\u00a0$1");

  function decorateFilm(film) {
    const sheet = view.querySelector(".film-sheet");
    if (!sheet) return;
    const id = film[0],
      copies = copiesOf(film);
    const m = S.meta[id];
    if (m?.title?.value) view.querySelector(".sheet-info h1").textContent = m.title.value;
    if (S.art[id]?.poster) view.querySelector(".sheet-poster").src = S.art[id].poster;

    if (!mock.admin) return;

    // For administrators: Manage's items at the foot of the work's More menu,
    // and each copy's files. A work waiting for a match, or still being
    // fetched, has no match to fix yet.
    const more =
      view.querySelector("#more-menu") ||
      (() => {
        // The same More as every work's, so administrators find their items in one place.
        view
          .querySelector(".sheet-actions")
          .insertAdjacentHTML(
            "beforeend",
            `<button type="button" class="sheet-secondary sheet-more" popovertarget="more-menu">${icon("more")}More</button><div class="flyout more-menu" id="more-menu" popover aria-label="More for this work"></div>`,
          );
        return view.querySelector("#more-menu");
      })();
    more.insertAdjacentHTML(
      "beforeend",
      `${more.children.length ? "<hr>" : ""}<div class="adm-items"><p class="menu-head">For administrators</p>${adminItems(id)}</div>`,
    );
    const files = document.createElement("section");
    files.className = "adm adm-files";
    files.setAttribute("aria-labelledby", "files-h");
    // Folded away: what an administrator looks up now and then, not what the page is for.
    files.innerHTML = `<details class="files-fold"><summary><h2 id="files-h">Copies and files <span class="pill">Administrators</span></h2>${svg("down", "chev")}</summary>
      <p class="area-sub">Each copy's files, as the transcoder probed them.</p>
      <ul class="copy-files">${copies
        .map(
          (
            c,
          ) => `<li><details><summary>${svg("down", "chev")}<span class="cf-title"><strong>${esc(c.edition)} · ${esc(c.resolution)} · ${esc(c.hdr)}</strong><small>${esc(c.size)} · ${esc(copyWhere(c))}</small></span><span class="pill ${online(c) ? "ok" : "bad"}">${online(c) ? "Online" : "Offline"}</span></summary>
        <dl class="facts probe">
          <div><dt>File</dt><dd class="path">${esc(copyFile(c).path)}</dd></div>
          <div><dt>Container</dt><dd>${esc(c.file.container)}${c.file.runtime ? " · " + c.file.runtime : ""}</dd></div>
          <div><dt>Video</dt><dd>${units(c.file.video)}</dd></div>
          <div><dt>HDR</dt><dd>${esc(c.file.hdr)}</dd></div>
          <div><dt>Audio</dt><dd><ul>${c.file.audio.map((a) => `<li>${esc(a)}</li>`).join("")}</ul></dd></div>
          <div><dt>Subtitles</dt><dd>${c.file.subtitles.length ? `<ul>${c.file.subtitles.map((a) => `<li>${esc(a)}</li>`).join("")}</ul>` : "None"}</dd></div>
          <div><dt>Size</dt><dd>${units(c.size)}</dd></div>
          <div><dt>Probed</dt><dd>${cap(when(c.file.probed))}</dd></div>
          <div><dt>Seek previews</dt><dd id="previews-${c.id}">${copyPreviews(c)}</dd></div>
        </dl></details></li>`,
        )
        .join("")}</ul></details>`;
    view.append(files);
  }
  // A work's items for administrators, in the order its page's More has
  // them: the match (Choose the match while it waits for one), Episode order
  // for a show, Edit details, Choose artwork, then Scan its folder. A work
  // without its details (waiting for a match, on the way, or just found) has
  // no match to fix yet. A card's ⋯ holds the same behind Manage
  // (collections.js), each marked with its work so it opens over the grid.
  function adminItems(id) {
    const show = shows.find((x) => x.id === id);
    const placeholder =
      Boolean(window.boshPlaceholderKind?.(id)) ||
      [...serverSample.needsMatch, ...serverSample.noMetadata].some((n) => n.id === id);
    const waiting = serverSample.needsMatch.some((n) => n.id === id) && !S.matched[id];
    const scan = `<button type="button" data-scan-folder>${svg("scan")}<span>Scan its folder<small>Look for changed or new files now</small></span></button>`;
    if (placeholder)
      return `${waiting ? `<button type="button" data-open="choose">${svg("match")}<span>Choose the match<small>Bosh couldn't tell which it is</small></span></button>` : ""}${scan}`;
    return `<button type="button" data-open="fix">${svg("match")}<span>Fix the match<small>Matched to TMDB ${tmdbOf(id)}</small></span></button>
        ${show ? `<button type="button" data-open="order">${svg("list")}<span>Episode order<small>${orderNames[showOrders[id] || "aired"]}</small></span></button>` : ""}
        <button type="button" data-open="meta">${svg("pencil")}<span>Edit details<small>Title, summary, genres and more</small></span></button>
        <button type="button" data-open="art">${svg("image")}<span>Choose artwork<small>Poster, backdrop and logo</small></span></button>
        ${scan}`;
  }
  window.boshCardManage = (id) =>
    mock.admin ? `<div class="adm-items" data-work-id="${esc(id)}">${adminItems(id)}</div>` : "";
  window.boshChosenPoster = (id) => S.art[id]?.poster;
  // A sample TMDB id for each work: Tenet's and Slow Horses' real ones, else made from the id.
  const tmdbOf = (id) =>
    id === "film-1538251548"
      ? "577922"
      : id === "show-slow-horses"
        ? "95480"
        : id.startsWith("show-")
          ? String([...id].reduce((n, c) => (n * 31 + c.charCodeAt(0)) % 90000, 7) + 10000)
          : String((parseInt(NUM(id), 10) % 900000) + 10000);

  // A show's More, for administrators: the same items as a film's, and the
  // show's episode order where its providers give more than one (catalog.md →
  // Show orders). Episodes follow their show's match; they have none of their own.
  const showOrders = {};
  const orderNames = { aired: "Aired order", dvd: "DVD order", absolute: "Absolute order" };
  const orderInLine = { aired: "aired order", dvd: "DVD order", absolute: "absolute order" };
  const asWork = (show) =>
    Object.assign([show.id, show.title, show.year, show.genres.join(", "), show.description], { show });
  function decorateShow(show) {
    if (!view.querySelector(".film-sheet")) return;
    // What an administrator changed stays through every redraw, as a film's does.
    const m = S.meta[show.id];
    if (m?.title?.value) view.querySelector(".sheet-info h1").textContent = m.title.value;
    if (S.art[show.id]?.poster) view.querySelector(".sheet-poster").src = S.art[show.id].poster;
    if (!mock.admin) return;
    if (show.raw) {
      // A show waiting for a match: its More holds the administrators' items alone.
      view
        .querySelector(".sheet-actions")
        .insertAdjacentHTML(
          "beforeend",
          `<button type="button" class="sheet-secondary sheet-more" popovertarget="more-menu">${icon("more")}More</button><div class="flyout more-menu" id="more-menu" popover aria-label="More for ${esc(show.title)}"><div class="adm-items"><p class="menu-head">For administrators</p>${adminItems(show.id)}</div></div>`,
        );
      return;
    }
    const more = view.querySelector("#more-menu");
    if (!more) return;
    more.insertAdjacentHTML(
      "beforeend",
      `<hr><div class="adm-items"><p class="menu-head">For administrators</p>${adminItems(show.id)}</div>`,
    );
  }
  function showFixDialog(work) {
    const show = work.show,
      seasons = show.seasons.filter((s) => s.number !== 0),
      episodes = seasons.reduce((n, s) => n + s.episodes.length, 0);
    const current = `tmdb-${tmdbOf(show.id)}`;
    if (!byId(current))
      providerIndex.push({
        id: current,
        provider: "TMDB",
        title: show.title,
        year: show.year,
        kind: "Show",
        poster: show.poster,
      });
    const list = [
      [
        current,
        96,
        [
          [1, "The title matches exactly"],
          [1, `The year matches: ${show.year}`],
          [1, `The folder has ${seasons.length} seasons and ${episodes} episodes, and so does this show`],
        ],
      ],
      ...searchResults("fix", show.title, show.year).filter(([id]) => id !== current),
    ];
    openDialog(`${closeX}<h2 id="adm-dialog-title">Fix the match</h2>
      <p class="dialog-lede">Now matched to <strong>${esc(show.title)} (${show.year})</strong>, TMDB ${tmdbOf(show.id)}. Another match replaces its details and artwork, and its episodes are matched again by their numbers; your own edits and everyone's watched marks stay.</p>
      <div class="fix-results" id="fix-list">${candidateList("fix", list, { current })}</div>
      ${otherWays("fix", { title: show.title, year: show.year, kind: "Show", own: false })}`);
    dialog.querySelector("#mw-fix-title").focus();
  }
  function orderDialog(work) {
    const show = work.show,
      chosen = showOrders[show.id] || "aired";
    const seasons = show.seasons.filter((s) => s.number !== 0),
      episodes = seasons.reduce((n, s) => n + s.episodes.length, 0);
    const orders = [
      ["aired", "Aired order", `As it was first shown: ${seasons.length} seasons, ${episodes} episodes. From TMDB.`],
      ["dvd", "DVD order", `As the discs number them: ${seasons.length} seasons, ${episodes} episodes. From TheTVDB.`],
      ["absolute", "Absolute order", `One run, numbered 1 to ${episodes}, as anime often is. From TheTVDB.`],
    ];
    openDialog(
      `${closeX}<h2 id="adm-dialog-title">Episode order</h2>
      <p class="dialog-lede">How ${esc(possessive(show.title))} seasons and episodes are numbered, for everyone and in every app. Watched marks and places stay with their episodes, and its files are matched again by the new numbers.</p>
      <fieldset class="order-choice"><legend class="adm-sr">Episode order</legend>${orders.map(([id, name, what]) => `<label class="copy-opt order-opt"><input type="radio" name="show-order" value="${id}"${id === chosen ? " checked" : ""}><span><strong>${name}</strong>${id === chosen ? ' <span class="pill ok">Now</span>' : ""}<small>${what}</small></span></label>`).join("")}</fieldset>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn primary" data-set-order="${show.id}">Use this order</button></div>`,
      false,
    );
    dialog.querySelector('input[name="show-order"]:checked').focus();
  }

  // Dialogs: Fix the match, Edit details, Choose artwork, and asking first.
  const dialog = document.createElement("dialog");
  dialog.className = "adm adm-dialog";
  dialog.setAttribute("aria-labelledby", "adm-dialog-title");
  document.body.append(dialog);
  let dialogFilm, returnFocus;
  function openDialog(html, wide = true) {
    returnFocus = document.activeElement;
    dialog.classList.toggle("wide", wide);
    dialog.onclick = dialog.oninput = dialog.onchange = null;
    dialog.innerHTML = html;
    dialog.showModal();
  }
  dialog.addEventListener("close", () => {
    const back = otherDraft?.returnTo?.();
    otherDraft?.closed?.();
    otherDraft = null;
    (back || returnFocus)?.focus?.();
  });
  const closeX = `<button type="button" class="icon-btn dialog-x" data-close aria-label="Close">${svg("close")}</button>`;

  function fixDialog(film) {
    const name = film[1].replace(/ \(\d{4}\)$/, "");
    const list = film[0] === "film-1538251548" ? scoring["fix-tenet"].list : searchResults("fix", name, film[2]);
    openDialog(`${closeX}<h2 id="adm-dialog-title">Fix the match</h2>
      <p class="dialog-lede">Now matched to <strong>${esc(name)} (${film[2]})</strong>, TMDB ${tmdbOf(film[0])}. Another match replaces its details and artwork; your own edits stay.</p>
      <div class="fix-results" id="fix-list">${candidateList("fix", list, { current: film[0] === "film-1538251548" ? "tmdb-577922" : undefined })}</div>
      ${otherWays("fix", { title: name, year: film[2] })}`);
    dialog.querySelector("#mw-fix-title").focus();
  }
  // A work waiting for a match, chosen from its own page: the same candidates as Needs a match.
  function chooseDialog(id) {
    const n = serverSample.needsMatch.find((x) => x.id === id);
    if (!n) return;
    const sc = scoring[n.id] || { list: [] };
    const kind = n.library === "shows" ? "Show" : "Movie";
    const fileName = n.path.slice(n.path.lastIndexOf("/") + 1);
    openDialog(`${closeX}<h2 id="adm-dialog-title">Choose the match</h2>
      <p class="dialog-lede">Bosh read <strong>${esc(n.parsed.title)}${n.parsed.year ? ` (${n.parsed.year})` : ""}</strong> from ${esc(fileName)}, and couldn't tell which ${kind.toLowerCase()} it is.</p>
      <div class="fix-results">${candidateList(
        n.id,
        sc.list.map(([cid, s, r]) => [cid, s, r]),
      )}</div>
      ${otherWays(n.id, { title: n.parsed.title, year: n.parsed.year, kind })}`);
    dialog.querySelector("[data-choose], input")?.focus();
  }
  function chooseFix(ctx, candId) {
    const c = byId(candId);
    dialog.close();
    say(`Matched to ${c.title} (${c.year}). Bosh is fetching its details.`);
    flashOnPage(`Matched to <strong>${esc(c.title)} (${c.year})</strong>. Bosh is fetching its details and artwork.`);
  }
  // A work's cards on this page (it may be in more than one shelf), by their ⋯.
  const cardsOf = (id) =>
    [...view.querySelectorAll(".card :is([data-card-more], [data-show-card-more])")]
      .filter((b) => (b.dataset.cardMore || b.dataset.showCardMore) === id)
      .map((b) => b.closest(".card"));
  // An item chosen in a card's ⋯: its menu closes and focus goes back to the ⋯,
  // so a dialog opened from it returns there too.
  function fromCard(el) {
    const card = el.closest("#card-menu");
    if (!card) return false;
    const trigger = document.querySelector(".card-more[aria-expanded=true]");
    card.hidePopover();
    trigger?.focus();
    return true;
  }
  function flashOnPage(html) {
    view.querySelector(".page-flash")?.remove();
    view
      .querySelector(".sheet-actions")
      ?.insertAdjacentHTML(
        "beforebegin",
        `<div class="adm page-flash"><p class="notice done" role="status">${svg("check")}<span>${html}</span></p></div>`,
      );
  }

  const metaFields = (film) => {
    const meta = filmCredits[film[0]] || {};
    const name = film[1].replace(/ \(\d{4}\)$/, "");
    // A show's own: its rating, and when it first aired.
    if (film.show) {
      const first = film.show.seasons.find((s) => s.number !== 0)?.episodes[0]?.[3] || `${film[2]}-01-01`;
      return [
        ["title", "Title", name, "TMDB"],
        ["sort", "Sort title", name.replace(/^(The|A|An) /, ""), "the title"],
        ["released", "First aired", first, "TMDB"],
        ["rating", "Rating", film.show.rating || "", "TMDB, for the United States"],
        ["genres", "Genres", film[3], "TMDB"],
        ["summary", "Summary", film[4] || "", "TMDB"],
      ];
    }
    return [
      ["title", "Title", name, "TMDB"],
      ["sort", "Sort title", name.replace(/^(The|A|An) /, ""), "the title"],
      ["released", "Release date", meta.released || `${film[2]}-01-01`, "TMDB"],
      ["rating", "Rating", meta.rating || "PG-13", "TMDB, for the United States"],
      ["genres", "Genres", film[3], "TMDB", "Action, Thriller, Science Fiction", "2026-11-02"],
      ["summary", "Summary", film[4] || "", "TMDB"],
    ];
  };
  // Edit details and Choose artwork change nothing until Save (DESIGN.md,
  // Saving in a dialog): the dialog holds a draft, Save writes it, and
  // backing out with something changed asks "Discard changes?" first.
  let draft = null;
  const savedMeta = (film, f) => {
    const [key, , value, , replaced, on] = f;
    const o = S.meta[film[0]]?.[key];
    return o ? { ...o } : { value, override: Boolean(replaced), was: replaced || value, on };
  };
  const sameMeta = (a, b) => a.value === b.value && a.override === b.override;
  function metaSource(film, f, st, saved) {
    const [key, , , source] = f;
    // A rating's names its country too: "TMDB, for the United States".
    const from = esc(source.split(",")[0]);
    const country = source.slice(source.split(",")[0].length);
    if (st.override)
      return `${svg("pencil")}<span>Your edit${st.on ? `, ${dayFmt.format(new Date(st.on + "T12:00"))}` : ""}${esc(country)}. It replaced the value from ${from}: “${esc(st.was)}”</span><button type="button" class="btn quiet" data-revert="${key}">Use ${possessive(from)}</button>`;
    if (saved.override)
      return `<span>${possessive(from)}: “${esc(st.was)}”. It goes back on Save.</span><button type="button" class="btn quiet" data-keep-mine="${key}">Keep mine</button>`;
    return `<span>From ${esc(source)}</span>`;
  }
  function metaRow(film, f, st, saved) {
    const [key, label] = f;
    const id = "meta-" + key;
    const input =
      key === "summary"
        ? `<textarea id="${id}" rows="5" aria-describedby="${id}-src">${esc(st.value)}</textarea>`
        : `<input id="${id}" value="${esc(st.value)}" aria-describedby="${id}-src"${key === "released" ? ' type="date"' : ""}>`;
    return `<div class="field meta-field" data-key="${key}"><label for="${id}">${label}</label>${input}
      <p class="source${st.override ? " is-override" : ""}" id="${id}-src">${metaSource(film, f, st, saved)}</p></div>`;
  }
  const saveFoot = (label = "Save") =>
    `<div class="dialog-foot end dialog-save"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn primary" data-save aria-disabled="true">${label}</button></div>`;
  function metaDialog(film) {
    const fields = metaFields(film);
    const saved = Object.fromEntries(fields.map((f) => [f[0], savedMeta(film, f)]));
    draft = { kind: "meta", film, fields, saved, now: structuredClone(saved) };
    openDialog(`${closeX}<h2 id="adm-dialog-title">Edit details</h2>
      <p class="dialog-lede">Each field you change becomes your own and stays through refreshes. The value it replaced is kept, so you can go back to it.</p>
      <form class="meta-form" novalidate>${fields.map((f) => metaRow(film, f, draft.now[f[0]], saved[f[0]])).join("")}</form>
      ${saveFoot()}`);
    dialog.querySelector("#meta-title").focus();
  }
  function redrawSource(key) {
    const f = draft.fields.find((x) => x[0] === key);
    const p = dialog.querySelector(`#meta-${key}-src`);
    p.className = "source" + (draft.now[key].override ? " is-override" : "");
    p.innerHTML = metaSource(draft.film, f, draft.now[key], draft.saved[key]);
  }
  function editMeta(key, value) {
    const st = draft.now[key];
    st.value = value;
    st.override = value !== st.was;
    st.on = sameMeta(st, draft.saved[key]) ? draft.saved[key].on : undefined;
    redrawSource(key);
    clearMetaError(key);
    refreshSave();
  }
  // A dialog another file draws (a collection's Choose artwork) says whether
  // it has changes, and what they're to, so backing out asks the same way.
  let otherDraft = null; // { dirty: () => boolean, what: "Oscar Nights’ artwork" }
  const isDirty = () =>
    otherDraft
      ? otherDraft.dirty()
      : Boolean(draft) &&
        (draft.kind === "meta"
          ? draft.fields.some((f) => !sameMeta(draft.now[f[0]], draft.saved[f[0]]))
          : ["poster", "backdrop", "logo"].some((k) => draft.now[k] !== draft.saved[k]));
  function refreshSave() {
    dialog.querySelector("[data-save]")?.setAttribute("aria-disabled", String(!isDirty()));
  }
  // On a phone, removing what a dialog edits is under Cancel and Save: moved in the page, so Tab follows what's seen.
  const removeUnder = matchMedia("(max-width: 480px)");
  // A dialog another file draws that edits in its own form: its foot stays
  // in view, Save waits until a control differs from how it opened, and
  // backing out with changes asks. `ready`: it opens with something to save
  // already (a password made up for you).
  function editing({ ready = false } = {}) {
    const foot = dialog.querySelector(".dialog-foot"),
      save = foot.querySelector(".btn.primary");
    foot.classList.add("dialog-save");
    const remove = foot.querySelector(".btn.danger");
    removeUnder.onchange = () => remove && (removeUnder.matches ? foot.append(remove) : foot.prepend(remove));
    removeUnder.onchange();
    const controls = () => [...dialog.querySelectorAll("input, select, textarea")];
    const valueOf = (c) => (["checkbox", "radio"].includes(c.type) ? c.checked : c.value);
    const first = new Map(controls().map((c) => [c, valueOf(c)]));
    const dirty = () => controls().some((c) => first.has(c) && first.get(c) !== valueOf(c));
    const draw = () => save.setAttribute("aria-disabled", String(!ready && !dirty()));
    otherDraft = { dirty };
    dialog.oninput = dialog.onchange = draw;
    draw();
  }
  // Off, Save does nothing; nor does Enter in a field, which presses it.
  dialog.addEventListener(
    "click",
    (e) => {
      if (!e.target.closest(".dialog-save .btn.primary[aria-disabled=true]")) return;
      e.preventDefault();
      e.stopPropagation();
    },
    true,
  );
  function clearMetaError(key) {
    const input = dialog.querySelector("#meta-" + key);
    if (!input || input.getAttribute("aria-invalid") !== "true") return;
    input.removeAttribute("aria-invalid");
    input.setAttribute("aria-describedby", `meta-${key}-src`);
    dialog.querySelector(`#meta-${key}-error`)?.remove();
  }
  function saveDraft() {
    if (!isDirty()) return;
    const name = draft.film[1].replace(/ \(\d{4}\)$/, "");
    if (draft.kind === "meta") {
      if (!draft.now.title.value.trim()) {
        const input = dialog.querySelector("#meta-title");
        input.setAttribute("aria-invalid", "true");
        input.setAttribute("aria-describedby", "meta-title-error meta-title-src");
        if (!dialog.querySelector("#meta-title-error"))
          input.insertAdjacentHTML(
            "afterend",
            `<p class="field-error" id="meta-title-error">${svg("alert")}Give it a title. To use TMDB's, choose Use TMDB's.</p>`,
          );
        input.focus();
        return;
      }
      const changed = draft.fields.filter((f) => !sameMeta(draft.now[f[0]], draft.saved[f[0]]));
      S.meta[draft.film[0]] ||= {};
      for (const f of changed) {
        const st = draft.now[f[0]];
        S.meta[draft.film[0]][f[0]] = { ...st, on: st.override ? st.on || "2026-12-05" : undefined };
      }
      if (changed.some((f) => f[0] === "title")) {
        // A heading holding a logo (logos.js) keeps it: only its text changes,
        // in the <bdi> a title in another script has.
        const h1 = view.querySelector(".sheet-info h1");
        const text = h1?.querySelector(".title-text") || h1;
        if (text) (text.querySelector("bdi") || text).replaceChildren(draft.now.title.value);
        // Chosen from a card's ⋯: that work's cards show the new title at once
        // (in the <bdi> a title in another script has), and the ⋯'s name says it.
        const now = draft.now.title.value.trim();
        for (const card of cardsOf(draft.film[0])) {
          const strong = card.querySelector(".entry strong"),
            text = strong?.querySelector("bdi") || strong,
            was = text?.textContent;
          if (!was) continue;
          text.replaceChildren(now);
          card.querySelector(".card-more")?.setAttribute("aria-label", `More for ${now}`);
        }
      }
      const words = changed.map((f) => (f[1] === "First aired" ? "first air date" : f[1].toLowerCase()));
      const list = words.length > 1 ? `${words.slice(0, -1).join(", ")} and ${words.at(-1)}` : words[0];
      const title = S.meta[draft.film[0]].title?.value || name;
      draft = null;
      dialog.close();
      say(`Saved: ${possessive(title)} ${list}.`);
      return;
    }
    const kinds = ["poster", "backdrop", "logo"].filter((k) => draft.now[k] !== draft.saved[k]);
    S.art[draft.film[0]] ||= {};
    for (const k of kinds) S.art[draft.film[0]][k] = draft.now[k];
    // A logo shows where the title sits over art (logos.js); "none" keeps the title as text.
    if (kinds.includes("logo"))
      window.boshLogos?.choose(
        draft.film[0],
        draft.now.logo === "none"
          ? "none"
          : window.boshLogos.offered(draft.film[0]).find((l) => l.src === draft.now.logo),
      );
    const poster = view.querySelector(".sheet-poster");
    if (kinds.includes("poster") && poster) poster.src = draft.now.poster;
    // Chosen from a card's ⋯: the card shows it at once, in place.
    if (kinds.includes("poster"))
      for (const card of cardsOf(draft.film[0])) {
        const img = card.querySelector(".cover img");
        if (img) img.src = draft.now.poster;
      }
    // No logo, or a dark one (never drawn over art): the title shows as text.
    const asText =
      kinds.includes("logo") &&
      (draft.now.logo === "none" ||
        !window.boshLogos?.drawn(window.boshLogos.offered(draft.film[0]).find((l) => l.src === draft.now.logo)));
    draft = null;
    dialog.close();
    const pics = asText ? kinds.filter((k) => k !== "logo") : kinds;
    const these = pics.length > 1 ? `${pics.slice(0, -1).join(", ")} and ${pics.at(-1)}` : pics[0];
    const shown = pics.length ? `This ${these} show${pics.length > 1 ? "" : "s"} for everyone` : "";
    say(
      !asText
        ? `Saved. ${shown}.`
        : shown
          ? `Saved. ${shown}, and the title shows as text.`
          : "Saved. The title shows as text for everyone.",
    );
  }

  // Backing out: at once with nothing changed, else asked first.
  const ask = document.createElement("dialog");
  ask.className = "adm adm-dialog ask-discard";
  ask.setAttribute("aria-labelledby", "ask-discard-title");
  ask.setAttribute("aria-describedby", "ask-discard-body");
  document.body.append(ask);
  let askFocus = null;
  function tryClose() {
    if (!isDirty()) {
      dialog.close();
      return;
    }
    const what = otherDraft
      ? otherDraft.what
      : `${esc(possessive(draft.film[1].replace(/ \(\d{4}\)$/, ""), "’"))} ${draft.kind === "meta" ? "details" : "artwork"}`;
    askFocus = document.activeElement;
    ask.innerHTML = `<h2 id="ask-discard-title">Discard changes?</h2>
      <p class="dialog-lede" id="ask-discard-body">Your changes ${what ? `to ${what} ` : ""}aren’t saved.</p>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-ask-keep>Keep editing</button><button type="button" class="btn danger-fill" data-ask-discard>Discard changes</button></div>`;
    ask.showModal();
    ask.querySelector("[data-ask-keep]").focus();
  }
  ask.addEventListener("click", (e) => {
    if (e.target.closest("[data-ask-discard]")) {
      draft = null;
      askFocus = null;
      ask.close();
      dialog.close();
    } else if (e.target.closest("[data-ask-keep]")) ask.close();
  });
  ask.addEventListener("close", () => {
    if (askFocus?.isConnected) askFocus.focus();
    askFocus = null;
  });
  // Escape asks the same way. Caught on keydown: a second Escape's cancel
  // event can't be prevented in Chrome, so it would close without asking.
  document.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Escape" || e.repeat || e.isComposing || !dialog.open || ask.open || !isDirty()) return;
      e.preventDefault();
      tryClose();
    },
    true,
  );
  // A TV remote's Back sends cancel (tv.js), as Escape would.
  dialog.addEventListener("cancel", (e) => {
    if (!isDirty()) return;
    e.preventDefault();
    tryClose();
  });
  // A click outside the dialog backs out too: pressed and let go outside,
  // so a drag that starts in a field and ends outside doesn't count.
  const outside = (e) => {
    const r = dialog.getBoundingClientRect();
    return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
  };
  let downOutside = false;
  dialog.addEventListener("pointerdown", (e) => {
    downOutside = e.target === dialog && outside(e);
  });
  dialog.addEventListener("click", (e) => {
    const wasOutside = downOutside;
    downOutside = false;
    if (e.target !== dialog || !(draft || otherDraft) || !wasOutside || !outside(e)) return;
    tryClose();
  });
  // Closing or reloading the tab asks as the browser does.
  addEventListener("beforeunload", (e) => {
    if (!isDirty()) return;
    e.preventDefault();
    e.returnValue = "";
  });

  // Choose artwork's Logo tab: each logo on night, as it shows over art, its
  // tone said; a dark one shows the title as text there. Then the title as
  // text by choice, and a picture of the owner's.
  function logoGrid(logos, saved, name) {
    const tile = (value, inner, from, what, i) => {
      const on = saved === value;
      return `<label class="art-opt logo-opt"><input type="radio" name="art-logo" value="${value}"${on ? " checked" : ""}><span class="logo-tile">${inner}</span><span><strong>${from}</strong><small>${what}${i === 0 ? " · Automatic choice" : ""}${on ? " · Shown now" : ""}</small></span></label>`;
    };
    return `<fieldset class="art-grid art-logo"><legend class="adm-sr">Logo</legend>${logos
      .map((l, i) =>
        tile(
          l.src,
          `<img src="${l.src}" alt="" style="--ratio: ${l.width} / ${l.height}">`,
          l.from,
          l.tone === "dark"
            ? `Dark · ${l.width} × ${l.height}: over art, the title shows as text`
            : `Light · ${l.width} × ${l.height}`,
          i,
        ),
      )
      .join(
        "",
      )}${tile("none", `<span class="logo-as-text">${esc(name)}</span>`, "No logo", "The title as text", logos.length ? -1 : 0)}<label class="art-opt logo-opt add"><input type="file" accept="image/png" class="adm-sr" data-art-file="logo"><span class="add-tile">${svg("plus")}Add a picture</span><span><strong>From this computer</strong><small>PNG, see-through around the words</small></span></label></fieldset>`;
  }

  function artDialog(film) {
    const n = NUM(film[0]);
    const name = String(film[1]).replace(/ \(\d{4}\)$/, "");
    const chosen = S.art[film[0]] || {};
    // A show's frame grab comes from its first episode's file.
    const grab = film.show ? film.show.seasons.find((s) => s.number !== 0)?.episodes[0]?.[5] : `stills/${n}.jpg`;
    const grabbed = grab ? [[grab, "Frame grab from the file", "Made by Bosh"]] : [];
    const poster = [[film.show?.poster || `${film[0]}.jpg`, "TMDB · English", "2000 × 3000"], ...grabbed];
    const provided = providerBackdrops[film[0]]?.src || film.show?.backdrop?.src;
    const backdrop = [...(provided ? [[provided, "TMDB · No text", "3840 × 2160"]] : []), ...grabbed];
    // Logos TMDB offers (logos.js), each with its tone; and the title as text.
    const logos = window.boshLogos?.offered(film[0]) || [];
    const saved = {
      poster: chosen.poster || poster[0][0],
      backdrop: chosen.backdrop || backdrop[0]?.[0],
      logo: chosen.logo || logos[0]?.src || "none",
    };
    draft = { kind: "art", film, saved, now: { ...saved } };
    const grid = (kind, opts) =>
      `<fieldset class="art-grid art-${kind}"><legend class="adm-sr">${cap(kind)}</legend>${opts
        .map(([src, from, size], i) => {
          const on = saved[kind] === src;
          return `<label class="art-opt"><input type="radio" name="art-${kind}" value="${src}"${on ? " checked" : ""}><img src="${src}" alt="" loading="lazy"><span><strong>${from}</strong><small>${size}${i === 0 ? " · Automatic choice" : ""}${on ? " · Shown now" : ""}</small></span></label>`;
        })
        .join(
          "",
        )}<label class="art-opt add"><input type="file" accept="image/*" class="adm-sr" data-art-file="${kind}"><span class="add-tile">${svg("plus")}Add a picture</span><span><strong>From this computer</strong><small>JPEG, PNG or WebP</small></span></label></fieldset>`;
    openDialog(`${closeX}<h2 id="adm-dialog-title">Choose artwork</h2>
      <p class="dialog-lede">Without a choice, Bosh uses local artwork, then the file's own, then the provider's best in the library's language.</p>
      <div class="art-tabs" role="tablist" aria-label="Kind of picture"><button type="button" role="tab" id="tab-poster" aria-selected="true" aria-controls="panel-poster">Poster</button><button type="button" role="tab" id="tab-backdrop" aria-selected="false" aria-controls="panel-backdrop" tabindex="-1">Backdrop</button><button type="button" role="tab" id="tab-logo" aria-selected="false" aria-controls="panel-logo" tabindex="-1">Logo</button></div>
      <div role="tabpanel" id="panel-poster" aria-labelledby="tab-poster">${grid("poster", poster)}</div>
      <div role="tabpanel" id="panel-backdrop" aria-labelledby="tab-backdrop" hidden>${grid("backdrop", backdrop)}</div>
      <div role="tabpanel" id="panel-logo" aria-labelledby="tab-logo" hidden>${logoGrid(logos, saved.logo, name)}</div>
      ${saveFoot()}`);
  }

  // Asking first, for what can't be undone.
  function askFirst({ title, body, confirm, danger = true, onConfirm }) {
    openDialog(
      `<h2 id="adm-dialog-title">${title}</h2><div class="dialog-lede">${body}</div>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn ${danger ? "danger-fill" : "primary"}" data-confirm>${confirm}</button></div>`,
      false,
    );
    dialog.querySelector("[data-close]").focus();
    dialog.onclick = (e) => {
      if (e.target.closest("[data-confirm]")) {
        dialog.onclick = null;
        dialog.close();
        onConfirm();
      }
    };
  }

  /* ---------- Events ---------- */

  document.addEventListener("click", (e) => {
    const t = e.target;
    if (t.closest(".adm-dialog [data-close]")) {
      // A Save that only closes, in the mockup, isn't backing out.
      if ((draft || otherDraft) && dialog.contains(t) && !t.closest(".btn.primary")) tryClose();
      else t.closest("dialog").close();
      return;
    }
    if (t.closest(".adm-dialog [data-save]")) {
      saveDraft();
      return;
    }
    const reveal = t.closest(".adm .reveal");
    if (reveal) {
      const input = document.getElementById(reveal.getAttribute("aria-controls"));
      const show = input.type === "password";
      input.type = show ? "text" : "password";
      reveal.setAttribute("aria-pressed", String(show));
      reveal.textContent = show ? "Hide" : "Show";
      return;
    }
    const move = t.closest("[data-move]");
    if (move) {
      if (move.getAttribute("aria-disabled") === "true") return;
      const id = move.closest("[data-lib]").dataset.lib,
        by = Number(move.dataset.move);
      moveLibrary(id, by);
      const again = view.querySelector(`[data-lib="${id}"] [data-move="${by}"]`);
      (again.getAttribute("aria-disabled") === "true"
        ? view.querySelector(`[data-lib="${id}"] [data-move="${-by}"]`)
        : again
      ).focus();
      return;
    }
    const scan = t.closest("[data-scan]");
    if (scan) {
      if (scan.getAttribute("aria-disabled") !== "true") startScan(scan.dataset.scan);
      return;
    }
    const check = t.closest("[data-check-loc]");
    if (check) {
      check.setAttribute("aria-disabled", "true");
      check.lastChild.textContent = "Checking…";
      later(() => {
        check.removeAttribute("aria-disabled");
        check.lastChild.textContent = "Check again";
        say("Still offline. Bosh keeps checking, and the copies return as they were when the folder does.");
        check.closest(".loc-notice").querySelector(".loc-why").textContent =
          `Checked ${when("2026-11-24T09:31")}: still offline. Bosh keeps checking every minute.`;
      }, 1100);
      return;
    }
    const goneMissing = t.closest("[data-gone-missing]");
    if (goneMissing) {
      const loc = locById(goneMissing.dataset.goneMissing);
      askFirst({
        title:
          loc.missing === 1
            ? `Forget the missing file in ${esc(loc.lib.name)}?`
            : `Forget the ${num(loc.missing)} missing files in ${esc(loc.lib.name)}?`,
        body: `<p>Nothing on disk is touched: Bosh only reads.</p><p>The files missing from <span class="mono">${esc(loc.path)}</span> leave ${esc(loc.lib.name)}, with the copies they are. Works with no copy left go from the library. The files there now stay.</p>`,
        confirm: `Forget ${num(loc.missing)} files`,
        onConfirm: () => {
          S.missingForgotten[loc.id] = true;
          route();
          say(`Forgot ${num(loc.missing)} files.`);
        },
      });
      return;
    }
    const gone = t.closest("[data-gone]");
    if (gone) {
      const loc = locById(gone.dataset.gone);
      askFirst({
        title:
          loc.files === 1
            ? `Forget the unreachable file in ${esc(loc.lib.name)}?`
            : `Forget the ${num(loc.files)} unreachable files in ${esc(loc.lib.name)}?`,
        body: `<p>Nothing on your disk is touched. Bosh stops waiting for <span class="mono">${esc(loc.path)}</span> and forgets the copies it found there.</p><p>${serverSample.unavailable.length} works have no other copy. They stay while anyone has progress, ratings or a list with them in it, and the rest go from the library in 30 days.</p><p>If the folder comes back, its files are scanned as new. This can't be undone.</p>`,
        confirm: `Forget ${num(loc.files)} files`,
        onConfirm: () => {
          S.goneConfirmed[loc.id] = true;
          S.flash = `Bosh forgot the ${num(loc.files)} files in ${esc(loc.lib.name)}. Your disk is as it was.`;
          route();
          say(`Forgot ${loc.files} files.`);
          view.querySelector("h1")?.focus();
        },
      });
      return;
    }
    const removeLib = t.closest("[data-remove-lib]");
    if (removeLib) {
      const lib = libs.find((l) => l.id === removeLib.dataset.removeLib);
      askFirst({
        title: `Remove ${esc(lib.name)}?`,
        body: `<p>Its works leave Bosh for everyone. The files on disk stay where they are, and adding the folders again brings the works back, but not their watch history or ratings.</p><p>This can't be undone.</p>`,
        confirm: `Remove ${esc(lib.name)}`,
        onConfirm: () => {
          libs.splice(libs.indexOf(lib), 1);
          syncSidebar();
          S.flash = `Removed ${esc(lib.name)}.`;
          location.hash = "#settings/libraries";
        },
      });
      return;
    }
    const choose = t.closest("[data-choose][data-ctx]");
    if (choose) {
      chooseMatch(choose.dataset.ctx, choose.dataset.choose);
      return;
    }
    const own = t.closest("[data-own]");
    if (own) {
      if (own.dataset.own === "fix") {
        dialog.close();
        flashOnPage("This movie is now your own. Its details stay as they are; edit them as you like.");
        say("Marked as your own.");
        return;
      }
      chooseMatch(own.dataset.own, null, "own");
      return;
    }
    const undo = t.closest("[data-undo-match]");
    if (undo) {
      const id = undo.dataset.undoMatch;
      delete S.matched[id];
      const n = serverSample.needsMatch.find((x) => x.id === id);
      document.getElementById("item-" + id).outerHTML = matchItem(n);
      document.querySelector(`#item-${id} [data-choose], #item-${id} summary`)?.focus();
      say("Undone. It waits for a match again.");
      refreshCounts();
      return;
    }
    const retry = t.closest("[data-retry-problem]");
    if (retry) {
      if (retry.getAttribute("aria-disabled") === "true") return;
      const i = retry.dataset.retryProblem;
      S.problemsChecked[i] = "busy";
      retry.setAttribute("aria-disabled", "true");
      document.getElementById("problem-" + i).textContent = "Trying it again…";
      later(() => {
        S.problemsChecked[i] = true;
        retry.removeAttribute("aria-disabled");
        document.getElementById("problem-" + i).textContent =
          `Tried again ${when("2026-11-24T09:31")}: still the same.`;
      }, 1200);
      return;
    }
    const bgRemove = t.closest("[data-bg-remove]");
    if (bgRemove) {
      const k = BG_KINDS.find((x) => x.id === bgRemove.dataset.bgRemove),
        lib = libs.find((l) => l.id === bgRemove.dataset.libId);
      const size = bgRemove.textContent.match(/Remove (\S+ \S+)/)[1];
      askFirst({
        title: `Remove ${possessive(esc(lib.name))} ${k.name.toLowerCase()}?`,
        body: `<p>Frees ${size} in Bosh's data folder. Nothing in your media folders is touched.</p><p>${k.id === "previews" ? "The seek bar shows the time and chapter without a picture." : "Players go without them."} If you turn ${k.name.toLowerCase()} on again, they're made again in quiet hours.</p>`,
        confirm: `Remove ${size}`,
        onConfirm: () => {
          S.bg.removed[`${lib.id}-${k.id}`] = true;
          S.pb.saved.bglib = true;
          bgRefresh();
          view.querySelector(`#bg-${k.id}`)?.focus();
          say(`Removed. ${size} freed.`);
        },
      });
      return;
    }
    const copyRetry = t.closest("[data-copy-retry]");
    if (copyRetry) {
      // It stays marked as being tried again until it's made or fails again.
      const dd = copyRetry.closest("dd");
      const paint = (st, at) => {
        S.bg.copy = st;
        S.bg.copyAt = at;
        if (dd.isConnected) dd.innerHTML = copyPreviews({ id: "tenet-1080", location: "loc-movies" });
      };
      paint("retrying", "line");
      dd.closest("details").querySelector("summary").focus();
      say("Trying again. Its seek previews are next in line.");
      later(() => paint("retrying", 0), 700);
      later(() => paint("retrying", 38), 1400);
      later(() => paint("retrying", 81), 2100);
      later(() => {
        const works = S.bg.copyWorks !== false;
        paint(works ? "madenow" : "again");
        say(works ? "Seek previews made." : "They failed again, the same way.");
      }, 2800);
      return;
    }
    if (t.closest("[data-check-tc]")) {
      if (S.pb.checking) return;
      S.pb.checking = true;
      document.getElementById("tc-checked").textContent = "Checking…";
      later(() => {
        S.pb.checking = false;
        S.pb.checked = "2026-11-24T09:31";
        document.getElementById("tc-checked").textContent = cap(when(S.pb.checked));
      }, 1000);
      return;
    }
    if (t.closest("[data-budget-default]")) {
      saveBudget(50, "GB", "pb-budget");
      return;
    }
    if (t.closest("[data-low-defaults]")) {
      Object.assign(S.pb, { lowGb: 5, lowPercent: 5 });
      S.pb.saved.low = true;
      route();
      say("Saved: the defaults, 5 GB and 5%.");
      view.querySelector("#pb-low-gb").focus();
      return;
    }
    if (t.closest("[data-limit-defaults]")) {
      S.pb.conversions = 4;
      S.pb.streams = 8;
      S.pb.saved.limits = true;
      route();
      say("Limits back to their defaults. Saved.");
      view.querySelector("#pb-conversions").focus();
      return;
    }
    if (t.closest("[data-tmdb-remove]")) {
      askFirst({
        title: "Remove your TMDB key?",
        body: "Without a key, movies and shows aren't matched until you add one again, and what's already matched stays. To use it again, you'll need to enter it again.",
        confirm: "Remove the key",
        onConfirm: () => {
          Object.assign(S.tmdb, { key: "none", last: "", saved: false });
          S.flash = "Your TMDB key is removed.";
          route();
          view.querySelector("h1").focus();
        },
      });
      return;
    }
    if (t.closest("[data-sv-host-zone]")) return setZone(zones[0]);
    if (t.closest("[data-restart]")) {
      askFirst({
        title: "Restart Bosh now?",
        body: "<p>1 person is watching. Their playback pauses for about 10 seconds while Bosh restarts, then carries on. Scans pick up where they were.</p>",
        confirm: "Restart now",
        danger: false,
        onConfirm: () => {
          S.pb.restart = "busy";
          route();
          say("Restarting Bosh.");
          later(() => {
            S.pb.restart = "done";
            S.pb.scratchSaved = S.pb.scratch;
            if (location.hash.startsWith("#settings/playback")) route();
            say("Bosh restarted.");
          }, 2400);
        },
      });
      return;
    }
    const opener = t.closest(".more-menu [data-open]");
    if (opener) {
      document.getElementById("more-menu")?.hidePopover();
      // From a card's ⋯: its work, and focus goes back to that ⋯ on close.
      fromCard(opener);
      const workId = opener.closest("[data-work-id]")?.dataset.workId || location.hash.split("/")[1];
      if (opener.dataset.open === "choose") {
        chooseDialog(workId);
        return;
      }
      const show = shows.find((s) => s.id === workId);
      dialogFilm = show ? asWork(show) : films.find((f) => f[0] === workId);
      ({ fix: show ? showFixDialog : fixDialog, order: orderDialog, meta: metaDialog, art: artDialog })[
        opener.dataset.open
      ](dialogFilm);
      return;
    }
    const setOrder = t.closest("[data-set-order]");
    if (setOrder) {
      const id = setOrder.dataset.setOrder,
        show = shows.find((s) => s.id === id),
        value = dialog.querySelector('input[name="show-order"]:checked').value;
      const was = showOrders[id] || "aired";
      dialog.close();
      if (value === was) return;
      showOrders[id] = value;
      // Chosen from a card: nothing on the grid is renumbered, so it's said,
      // and focus stays on the card's ⋯.
      if (!view.querySelector(".film-sheet")) {
        say(`${show.title} now goes by ${orderInLine[value]}. Bosh is numbering its seasons and episodes again.`);
        return;
      }
      route();
      flashOnPage(
        `${esc(show.title)} now goes by ${orderInLine[value]}. Bosh is numbering its seasons and episodes again.`,
      );
      say(`${show.title} now goes by ${orderInLine[value]}.`);
      return;
    }
    // The limits' steppers, as in setup: a step saves like typing does.
    const stepBy = t.closest("[data-adm-step]");
    if (stepBy) {
      const input = document.getElementById(stepBy.dataset.admStep);
      input.value = Math.min(Number(input.max), Math.max(1, (Number(input.value) || 0) + Number(stepBy.dataset.by)));
      input.dispatchEvent(new Event("change", { bubbles: true }));
      return;
    }
    if (t.closest("[data-scan-folder]")) {
      document.getElementById("more-menu")?.hidePopover();
      // From a card's ⋯ (Manage): said, and focus back to that ⋯.
      if (fromCard(t)) {
        say("Scanning its folder. Its card changes when it’s done.");
        return;
      }
      flashOnPage("Scanning its folder. Changes show here when it’s done.");
      say("Scanning its folder.");
      return;
    }
    // Use TMDB's and Keep mine change the form only; Save writes them.
    const revert = t.closest("[data-revert]");
    if (revert && draft?.kind === "meta") {
      const key = revert.dataset.revert;
      editMeta(key, draft.now[key].was);
      dialog.querySelector("#meta-" + key).value = draft.now[key].value;
      (dialog.querySelector(`#meta-${key}-src [data-keep-mine]`) || dialog.querySelector("#meta-" + key)).focus();
      return;
    }
    const keep = t.closest("[data-keep-mine]");
    if (keep && draft?.kind === "meta") {
      const key = keep.dataset.keepMine;
      draft.now[key] = { ...draft.saved[key] };
      dialog.querySelector("#meta-" + key).value = draft.now[key].value;
      redrawSource(key);
      clearMetaError(key);
      refreshSave();
      dialog.querySelector(`#meta-${key}-src [data-revert]`)?.focus();
      return;
    }
    const tab = t.closest(".art-tabs [role=tab]");
    if (tab) selectArtTab(tab);
  });

  function selectArtTab(tab) {
    dialog.querySelectorAll(".art-tabs [role=tab]").forEach((b) => {
      const on = b === tab;
      b.setAttribute("aria-selected", String(on));
      b.tabIndex = on ? 0 : -1;
      dialog.querySelector("#" + b.getAttribute("aria-controls")).hidden = !on;
    });
    tab.focus();
  }
  dialog.addEventListener("keydown", (e) => {
    const tab = e.target.closest?.(".art-tabs [role=tab]");
    if (!tab || !["ArrowLeft", "ArrowRight"].includes(e.key)) return;
    e.preventDefault();
    const tabs = [...dialog.querySelectorAll(".art-tabs [role=tab]")];
    const step = (e.key === "ArrowLeft") === (getComputedStyle(tab).direction !== "rtl") ? -1 : 1;
    selectArtTab(tabs[(tabs.indexOf(tab) + step + tabs.length) % tabs.length]);
  });

  dialog.addEventListener("input", (e) => {
    const field = e.target.closest(".meta-field");
    if (field && draft?.kind === "meta") editMeta(field.dataset.key, e.target.value);
  });
  dialog.addEventListener("close", () => {
    draft = null;
  });

  document.addEventListener("change", (e) => {
    const t = e.target;
    if (t.name === "bg-hours") {
      S.bg.hours = t.value;
      S.server.saved.quiet = true;
      bgRefresh();
      view.querySelector(`input[name="bg-hours"][value="${t.value}"]`).focus();
      say(
        t.value === "learned"
          ? "Saved. Quiet hours are learned: now 3:00 AM to 7:00 AM."
          : `Saved. Quiet hours are ${S.bg.from} to ${S.bg.to}.`,
      );
      return;
    }
    if (t.id === "bg-from" || t.id === "bg-to") {
      S.bg[t.id === "bg-from" ? "from" : "to"] = t.value;
      S.server.saved.quiet = true;
      bgRefresh();
      view.querySelector("#" + t.id).focus();
      say(`Saved. Quiet hours are ${S.bg.from} to ${S.bg.to}.`);
      return;
    }
    if (t.id?.startsWith("bg-") && t.closest(".bg-lib")) {
      const k = t.id.slice(3),
        lib = libs.find((l) => l.id === location.hash.split("/")[2]);
      const off = S.bg.off[k];
      if (t.checked) {
        const i = off.indexOf(lib.id);
        if (i > -1) off.splice(i, 1);
        delete S.bg.removed[`${lib.id}-${k}`];
      } else off.push(lib.id);
      S.pb.saved.bglib = true;
      bgRefresh();
      view.querySelector("#" + t.id)?.focus();
      say(`Saved. ${BG_KINDS.find((x) => x.id === k).name} ${t.checked ? "on" : "off"} for ${lib.name}.`);
      return;
    }
    if (t.name === "copy") {
      const film = films.find((f) => f[0] === location.hash.split("/")[1]);
      S.copyChoice[film[0]] = t.value;
      const c = copiesOf(film).find((x) => x.id === t.value);
      window.boshPlaybackChanged?.();
      say(
        t.value === "auto"
          ? "Best for each device: Bosh chooses the copy that plays best."
          : `Plays the ${c.resolution} copy. Bosh remembers it for this movie.`,
      );
      return;
    }
    if (t.name?.startsWith("art-") && draft?.kind === "art") {
      draft.now[t.name.slice(4)] = t.value;
      refreshSave();
      return;
    }
    if (t.dataset.artFile) {
      say(`Adding ${t.files[0]?.name || "the picture"} isn't in this mockup.`);
      return;
    }
    if (t.id === "sv-name") {
      const field = t.closest(".field"),
        v = t.value.trim();
      field.querySelector(".field-error")?.remove();
      if (!v) {
        t.setAttribute("aria-invalid", "true");
        t.setAttribute("aria-describedby", "sv-name-error sv-name-hint");
        field.insertAdjacentHTML(
          "beforeend",
          `<p class="field-error" id="sv-name-error" role="alert">${svg("alert")}Enter a name. People see it when they sign in.</p>`,
        );
        return;
      }
      t.removeAttribute("aria-invalid");
      t.setAttribute("aria-describedby", "sv-name-hint");
      serverSample.name = v;
      S.server.saved.name = true;
      document.getElementById("saved-name").hidden = false;
      say("Saved.");
      return;
    }
    if (t.id === "sv-history") {
      const order = ["3 months", "1 year", "2 years", "Forever"],
        sv = S.server,
        before = sv.history;
      const save = () => {
        sv.history = t.value;
        sv.saved.history = true;
        route();
        view.querySelector("#sv-history").focus();
        say(`Saved. Plays are kept for ${t.value === "Forever" ? "good" : t.value}.`);
      };
      if (order.indexOf(t.value) < order.indexOf(before)) {
        const n = t.value === "3 months" ? (before === "1 year" ? "4,212" : "9,870") : "5,658";
        openDialog(
          `<form method="dialog" id="hist-form"><h2>Keep plays for ${t.value}?</h2><p>${n} plays from before then are removed from History within the hour. Watched marks and resume points stay. Backups made before now still have them.</p>
          <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn danger-fill">Remove ${n} plays</button></div></form>`,
          false,
        );
        // Cancel, Escape or the close button leave the setting as it was.
        dialog.addEventListener(
          "close",
          () => {
            if (sv.history === before) {
              const sel = view.querySelector("#sv-history");
              if (sel) {
                sel.value = before;
                sel.focus();
              }
            }
          },
          { once: true },
        );
        dialog.querySelector("#hist-form").onsubmit = (e) => {
          e.preventDefault();
          sv.history = t.value;
          dialog.close();
          save();
        };
        return;
      }
      save();
      return;
    }
    if (t.id === "new-lib-language" || t.id === "new-lib-country") {
      S.newPlace[t.id === "new-lib-language" ? "language" : "country"] = t.value || null;
      return;
    }
    if (t.id === "lib-language" || t.id === "lib-country") {
      const lib = libs.find((l) => l.id === location.hash.split("/")[2]);
      if (!lib) return;
      lib[t.id === "lib-language" ? "language" : "country"] = t.value || null;
      S.pb.saved[`libplace-${lib.id}`] = true;
      // Only this section again: the form above keeps what's typed in it.
      view.querySelector(".lib-place").outerHTML = libraryPlace(lib);
      view.querySelector(`#${t.id}`).focus();
      say("Saved.");
      return;
    }
    if (t.id === "sv-zone") return setZone(t.value);
    if (t.id === "sv-language" || t.id === "sv-country") {
      const sv = S.server,
        lang = t.id === "sv-language";
      sv[lang ? "language" : "country"] = t.value;
      sv.saved.place = true;
      const lines = [];
      if (lang) lines.push(`Titles and summaries are being fetched again in ${t.value}.`);
      else lines.push(`Age ratings and streaming services are being fetched again for ${t.value}.`);
      const other = sv.refetch.find((l) => l.startsWith(lang ? "Age" : "Titles"));
      sv.refetch = lang ? [...lines, ...(other ? [other] : [])] : [...(other ? [other] : []), ...lines];
      route();
      view.querySelector(`#${t.id}`).focus();
      say(`Saved. ${lines[0]}`);
      return;
    }
    if (t.id === "pb-conversion") {
      S.pb.conversion = t.checked;
      S.pb.saved.conversion = true;
      route();
      view.querySelector("#pb-conversion").focus();
      say(`Video conversion ${t.checked ? "on" : "off"}. Saved.`);
      return;
    }
    if (t.id === "pb-extract" || t.name === "pb-pictures") {
      if (t.id === "pb-extract") S.pb.extract = t.checked;
      else S.pb.pictureSubs = t.value;
      S.pb.saved.subs = true;
      document.getElementById("saved-subs").hidden = false;
      say("Saved.");
      return;
    }
    if (t.id === "pb-budget" || t.id === "pb-budget-unit") {
      const input = view.querySelector("#pb-budget");
      const unit = view.querySelector("#pb-budget-unit").value;
      // A new unit shows the same space in it, and changes nothing.
      if (t.id === "pb-budget-unit") {
        input.closest(".field").querySelector(".field-error")?.remove();
        input.removeAttribute("aria-invalid");
        input.setAttribute("aria-describedby", "pb-budget-hint");
        S.pb.budgetUnit = unit;
        input.value = unit === "TB" ? +(S.pb.budget / 1000).toFixed(3) : S.pb.budget;
        input.step = unit === "TB" ? "0.001" : "1";
        return;
      }
      // Kept in whole gigabytes, as the server keeps it.
      const gbs = Math.round(Number(input.value) * (unit === "TB" ? 1000 : 1));
      const field = input.closest(".field");
      field.querySelector(".field-error")?.remove();
      if (!input.value || !(gbs >= 1 && gbs <= 100000)) {
        input.setAttribute("aria-invalid", "true");
        input.setAttribute("aria-describedby", "pb-budget-error pb-budget-hint");
        input
          .closest(".unit-field")
          .insertAdjacentHTML(
            "afterend",
            `<p class="field-error" id="pb-budget-error" role="alert">${svg("alert")}Enter from 1 GB to 100 TB.</p>`,
          );
        return;
      }
      saveBudget(gbs, unit, t.id);
      return;
    }
    if (t.id === "pb-low-gb" || t.id === "pb-low-percent") {
      const gb = t.id === "pb-low-gb";
      const v = Number(t.value);
      const field = t.closest(".field");
      field.querySelector(".field-error")?.remove();
      if (!Number.isInteger(v) || v < 1 || v > Number(t.max)) {
        t.setAttribute("aria-invalid", "true");
        t.setAttribute("aria-describedby", `${t.id}-error`);
        field.insertAdjacentHTML(
          "beforeend",
          `<p class="field-error" id="${t.id}-error" role="alert">${svg("alert")}Enter from 1 to ${gb ? "1,000 GB" : "50%"}.</p>`,
        );
        return;
      }
      S.pb[gb ? "lowGb" : "lowPercent"] = v;
      S.pb.saved.low = true;
      route();
      say("Saved.");
      view.querySelector(`#${t.id}`).focus();
      return;
    }
    if (t.id === "pb-conversions" || t.id === "pb-streams") {
      const v = Math.round(Number(t.value));
      const field = t.closest(".field");
      field.querySelector(".field-error")?.remove();
      if (!v || v < 1 || v > Number(t.max)) {
        t.setAttribute("aria-invalid", "true");
        t.setAttribute("aria-describedby", `${t.id}-error ${t.id}-hint`);
        field.insertAdjacentHTML(
          "beforeend",
          `<p class="field-error" id="${t.id}-error" role="alert">${svg("alert")}Enter a number from 1 to ${t.max}.</p>`,
        );
        return;
      }
      t.removeAttribute("aria-invalid");
      t.setAttribute("aria-describedby", `${t.id}-hint`);
      S.pb[t.id === "pb-conversions" ? "conversions" : "streams"] = v;
      S.pb.saved.limits = true;
      document.getElementById("saved-limits").hidden = false;
      say("Saved.");
      if (!view.querySelector("[data-limit-defaults]"))
        t.closest(".pb-section").insertAdjacentHTML(
          "beforeend",
          '<button type="button" class="btn quiet" data-limit-defaults>Use the defaults</button>',
        );
    }
  });

  document.addEventListener("submit", (e) => {
    const form = e.target;
    if (form.id === "adm-confirm-form") {
      e.preventDefault();
      const pw = form.querySelector("#confirm-password");
      if (form.querySelector("[aria-disabled=true]")) return;
      if (!pw.value) {
        view.innerHTML = confirmPanel({ error: "empty" });
        view.querySelector("#confirm-password").focus();
        return;
      }
      // The second step, where two-step is on (sign-in-safety.js).
      const code = form.querySelector("#confirm-code");
      if (code && !code.value.trim()) {
        const typed = pw.value;
        view.innerHTML = confirmPanel({ error: "code" });
        view.querySelector("#confirm-password").value = typed;
        view.querySelector("#confirm-code").focus();
        return;
      }
      const btn = form.querySelector("#confirm-button");
      btn.classList.add("busy");
      btn.setAttribute("aria-disabled", "true");
      btn.innerHTML = `${svg("busy", "spin")}Checking…`;
      later(() => {
        if (S.confirmOutcome === "wrong") {
          S.confirmTries++;
          if (S.confirmTries >= 5) {
            view.innerHTML = confirmPanel({ locked: true });
            view.querySelector("h1").focus();
            setTimeout(() => {
              const n = view.querySelector("#confirm-notice");
              if (n) n.innerHTML = n.innerHTML;
            }, 50);
            return;
          }
          view.innerHTML = confirmPanel({ error: "password" });
          view.querySelector("#confirm-password").focus();
          return;
        }
        mock.confirmed = true;
        syncMock();
        say("Confirmed. Bosh won’t ask again for 4 hours.");
        route();
        view.querySelector("h1")?.focus();
      }, 800);
      return;
    }
    const search = form.dataset.search;
    if (search) {
      e.preventDefault();
      const p = "mw-" + search,
        title = form.querySelector(`#${p}-title`).value,
        year = form.querySelector(`#${p}-year`).value.trim();
      const out = (search === "fix" ? dialog : document).querySelector(`#${p}-results`);
      const titleInput = form.querySelector(`#${p}-title`);
      form.querySelector(".field-error")?.remove();
      titleInput.removeAttribute("aria-invalid");
      if (!title.trim()) {
        titleInput.setAttribute("aria-invalid", "true");
        titleInput.setAttribute("aria-describedby", `${p}-title-error`);
        titleInput
          .closest(".field")
          .insertAdjacentHTML(
            "beforeend",
            `<p class="field-error" id="${p}-title-error">${svg("alert")}Enter a title to search for.</p>`,
          );
        titleInput.focus();
        return;
      }
      out.innerHTML = `<p class="searching">${svg("busy", "spin")}Searching TMDB…</p>`;
      later(() => {
        const found = searchResults(search, title, year);
        out.innerHTML = found.length
          ? `<h4>Results for “${esc(title)}”${year ? ` (${esc(year)})` : ""}</h4>${candidateList(search, found)}`
          : `<p class="cand-none">No matches for “${esc(title)}”${year ? ` in ${esc(year)}` : ""}. Try another spelling, or leave out the year.</p>`;
      }, 600);
      return;
    }
    const lookup = form.dataset.lookup;
    if (lookup) {
      e.preventDefault();
      const p = "mw-" + lookup,
        input = form.querySelector(`#${p}-id`),
        provider = form.querySelector(`#${p}-provider`).value,
        v = input.value.trim();
      const out = (lookup === "fix" ? dialog : document).querySelector(`#${p}-results`);
      form.querySelector(".field-error")?.remove();
      input.removeAttribute("aria-invalid");
      input.setAttribute("aria-describedby", `${p}-id-hint`);
      const bad = !v
        ? "Enter an id."
        : provider === "IMDb" && !/^tt\d+$/.test(v)
          ? "IMDb ids start with “tt”, like tt6723592."
          : provider !== "IMDb" && !/^\d+$/.test(v)
            ? `${provider} ids are numbers, like 577922.`
            : "";
      if (bad) {
        input.setAttribute("aria-invalid", "true");
        input.setAttribute("aria-describedby", `${p}-id-error ${p}-id-hint`);
        input
          .closest(".field")
          .insertAdjacentHTML("beforeend", `<p class="field-error" id="${p}-id-error">${svg("alert")}${bad}</p>`);
        input.focus();
        return;
      }
      out.innerHTML = `<p class="searching">${svg("busy", "spin")}Looking it up…</p>`;
      later(() => {
        const c = providerIndex.find(
          (x) => x.id === "tmdb-" + v || (provider === "IMDb" && v === "tt6723592" && x.id === "tmdb-577922"),
        );
        out.innerHTML = c
          ? `<h4>Found on ${provider}</h4>${candidateList(lookup, [[c.id, 100, [[1, `${provider} ${esc(v)}, entered by you`]]]])}`
          : `<div class="notice problem" role="alert">${svg("alert")}<div><p>${provider} has nothing with the id ${esc(v)}.</p><button type="button" class="btn quiet" data-retry-lookup="${lookup}">Try again</button></div></div>`;
      }, 600);
      return;
    }
    if (form.id === "tmdb-form") {
      e.preventDefault();
      const input = form.querySelector("#tmdb-key"),
        v = input.value.trim(),
        field = input.closest(".field");
      field.querySelector(".field-error")?.remove();
      input.removeAttribute("aria-invalid");
      input.setAttribute("aria-describedby", "tmdb-key-hint");
      // The server checks the key with TMDB; this is its answer for a key of the wrong shape.
      const error = !v
        ? "Enter the key, or leave this for now."
        : !/^[0-9a-f]{32}$/i.test(v)
          ? "TMDB didn't accept that key. Copy the API key from your TMDB account's API settings, not the longer read access token."
          : "";
      if (error) {
        input.setAttribute("aria-invalid", "true");
        input.setAttribute("aria-describedby", "tmdb-key-error tmdb-key-hint");
        field.insertAdjacentHTML(
          "beforeend",
          `<p class="field-error" id="tmdb-key-error" role="alert">${svg("alert")}${error}</p>`,
        );
        input.focus();
        return;
      }
      const was = S.tmdb.key;
      Object.assign(S.tmdb, {
        key: "yours",
        last: v.slice(-4).toLowerCase(),
        checked: new Date().toISOString().slice(0, 16),
        saved: true,
      });
      S.flash =
        was === "none"
          ? "TMDB accepted the key. Bosh is matching what was waiting."
          : "TMDB accepted the key, and Bosh uses it from now on.";
      route();
      view.querySelector("h1").focus();
      say(S.flash || "Saved.");
      return;
    }
    if (form.id === "scratch-form") {
      e.preventDefault();
      const input = form.querySelector("#pb-scratch"),
        v = input.value.trim();
      form.querySelector(".field-error")?.remove();
      input.removeAttribute("aria-invalid");
      input.setAttribute("aria-describedby", "pb-scratch-hint");
      if (!v.startsWith("/")) {
        input.setAttribute("aria-invalid", "true");
        input.setAttribute("aria-describedby", "pb-scratch-error pb-scratch-hint");
        input
          .closest(".field")
          .insertAdjacentHTML(
            "beforeend",
            `<p class="field-error" id="pb-scratch-error" role="alert">${svg("alert")}Enter a full path on the server, starting with /.</p>`,
          );
        input.focus();
        return;
      }
      S.pb.scratch = v;
      if (v !== S.pb.scratchSaved) S.pb.restart = "needed";
      route();
      view.querySelector(".restart [data-restart]")?.focus();
    }
  });
  document.addEventListener("click", (e) => {
    const r = e.target.closest("[data-retry-lookup]");
    if (r) {
      const form = (r.dataset.retryLookup === "fix" ? dialog : document).querySelector(
        `[data-lookup="${r.dataset.retryLookup}"]`,
      );
      form.requestSubmit();
    }
  });

  // Dragging libraries by their handles (the arrows do the same without a pointer).
  let dragging;
  document.addEventListener("pointerdown", (e) => {
    const grip = e.target.closest(".lib-card .grip");
    if (!grip) return;
    const card = grip.closest(".lib-card");
    card.draggable = true;
    dragging = card;
  });
  document.addEventListener("dragstart", (e) => {
    if (!dragging) return;
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", dragging.dataset.lib);
    requestAnimationFrame(() => dragging?.classList.add("is-dragging"));
  });
  document.addEventListener("dragover", (e) => {
    if (!dragging) return;
    const over = e.target.closest?.(".lib-card");
    if (!over || over === dragging) return;
    e.preventDefault();
    const box = over.getBoundingClientRect();
    over.parentElement.insertBefore(dragging, e.clientY < box.top + box.height / 2 ? over : over.nextSibling);
  });
  document.addEventListener("drop", (e) => {
    if (dragging) e.preventDefault();
  });
  document.addEventListener("dragend", () => {
    if (!dragging) return;
    const id = dragging.dataset.lib;
    dragging.classList.remove("is-dragging");
    dragging.draggable = false;
    dragging = null;
    const order = [...document.querySelectorAll("#lib-list .lib-card")].map((c) => c.dataset.lib);
    libs.sort((a, b) => order.indexOf(a.id) - order.indexOf(b.id));
    const lib = libs.find((l) => l.id === id);
    orderSaved(lib, libs.indexOf(lib));
  });
  document.addEventListener("pointerup", () => {
    if (dragging && !dragging.classList.contains("is-dragging")) {
      dragging.draggable = false;
      dragging = null;
    }
  });

  // Popovers that open beside their button (the copies picker and Manage).
  function placeBy(pop, anchor) {
    // On phones menus are sheets from the bottom (index.html), not placed by their button;
    // on a TV a .tv-panel menu is a panel in the middle of the screen (its own CSS).
    if (
      matchMedia("(max-width:680px)").matches ||
      (document.documentElement.classList.contains("tv") && pop.matches(".tv-panel"))
    ) {
      pop.style.cssText = "";
      return;
    }
    const gap = 8,
      edge = 12;
    const w = document.documentElement.clientWidth,
      h = document.documentElement.clientHeight;
    pop.style.inset = "auto";
    let a = anchor.getBoundingClientRect();
    // How it plays is long: it always opens below its line, the page moving
    // up to make room (as far as the top bar), so it never covers the bar or
    // its own button.
    const long = pop.matches(".settings-menu");
    if (long) {
      const bar = document.querySelector(".toolbar")?.getBoundingClientRect().bottom || 0;
      const short = pop.scrollHeight - (h - a.bottom - gap - edge);
      if (short > 0) {
        window.scrollBy({ top: Math.max(0, Math.min(short, a.top - bar - gap)), behavior: "instant" });
        a = anchor.getBoundingClientRect();
      }
    }
    const below = h - a.bottom - gap - edge,
      above = a.top - gap - edge;
    const up = !long && below < pop.scrollHeight && above > below;
    pop.style.maxHeight = Math.max(160, up ? above : below) + "px";
    pop.style.top = Math.max(edge, up ? a.top - gap - pop.offsetHeight : a.bottom + gap) + "px";
    pop.style.left = Math.max(edge, Math.min(a.left, w - edge - pop.offsetWidth)) + "px";
  }
  document.addEventListener(
    "toggle",
    (e) => {
      const pop = e.target;
      if (e.newState !== "open" || !pop.matches?.(".more-menu")) return;
      const anchor = document.querySelector(`[popovertarget="${pop.id}"]`);
      if (anchor) placeBy(pop, anchor);
      pop
        .querySelector(
          pop.matches(".rate-menu") ? "[role=slider]" : pop.matches(".settings-menu") ? "input:checked" : "button, a",
        )
        ?.focus();
    },
    true,
  );

  /* ---------- Wiring into the mockup ---------- */

  extraPages.settings = {
    title: (parts) => {
      if (parts[1] === "connections" && parts[2] === "smtp")
        return `${parts[3] === "edit" && window.boshMail.connected() ? "Replace mail server" : "Mail server"} · Connections · Settings`;
      const a = areaOf(parts[1]);
      const own = window.boshAreas?.[parts[1]]?.title?.(parts);
      if (own) return own + " · Settings";
      return parts[2] === "match"
        ? "Needs a match"
        : parts[2] === "problems"
          ? "Files with problems"
          : parts[2] === "new"
            ? "Add a library"
            : a
              ? a[1] + " · Settings"
              : "Settings";
    },
    active: "settings",
    render: renderSettings,
  };
  renderHooks.push((parts) => {
    if (parts[0] === "title") {
      const film = films.find((f) => f[0] === parts[1]);
      if (film && view.querySelector(".film-sheet")) decorateFilm(film);
    }
    if (parts[0] === "show") {
      const show = shows.find((s) => s.id === parts[1]);
      if (show) decorateShow(show);
    }
  });
  // A phone turned to a wider screen leaves the Settings list for an area.
  matchMedia("(max-width: 680px)").addEventListener("change", () => {
    if (location.hash === "#settings") route();
  });

  const group = addMock(
    "Administration",
    `
    <a href="#settings">Settings (asks to confirm first)</a>
    <a href="#settings/libraries">Libraries, with a scan and an offline folder</a>
    <a href="#settings/libraries/new">Add a library</a>
    <a href="#settings/libraries/library">Edit a library</a>
    <a href="#settings/libraries/match">Needs a match</a>
    <a href="#settings/libraries/problems">Files with problems</a>
    <a href="#settings/playback">Playback</a>
    <a href="#settings/server">Server: name, language, history and quiet hours</a>
    <a href="?zone=unknown#settings/server">Server, its saved time zone no longer known</a>
    <a href="#settings/connections">Connections</a>
    <label>TMDB key <select id="mock-tmdb-key"><option value="built-in">Built into this copy</option><option value="yours">The owner's own</option><option value="environment">Set by the server's environment</option><option value="none">None</option></select></label>
    <a href="#settings/network">Network: reverse proxies, casting and places for addresses</a>
    <a href="#title/film-1538251548">Tenet: copies picker and Manage</a>
    <label><input type="checkbox" id="mock-bg-first"> First build: seek previews only</label>
    <label>Tenet's 1080p previews <select id="mock-bg-copy"><option value="making">Being made</option><option value="made">Made</option><option value="waiting">In line</option><option value="failed">Couldn't be made</option><option value="retrying">Being made again, after Try again</option><option value="madenow">Made, after Try again</option><option value="again">Failed again, after Try again</option><option value="off">Off for Movies</option><option value="strm">A .strm copy: none</option><option value="several">In several files: none</option><option value="remote">In a bucket: none</option></select></label>
    <label><input type="checkbox" id="mock-bg-copy-works"${S.bg.copyWorks ? " checked" : ""}> Try again makes them</label>
    <a href="#settings/libraries/library">Movies' background work (Edit)</a>
    <label><input type="checkbox" id="mock-confirmed"> Confirmed in the last 4 hours</label>
    <label>Password check <select id="mock-confirm-outcome"><option value="right">Accepts it</option><option value="wrong">Says it's wrong</option></select></label>
    <label><input type="checkbox" id="mock-admin" checked> Signed in as an administrator</label>`,
  );
  function syncMock() {
    group.querySelector("#mock-confirmed").checked = mock.confirmed;
  }
  group.querySelector("#mock-confirmed").onchange = (e) => {
    mock.confirmed = e.target.checked;
    if (/^#(settings|activity)/.test(location.hash)) route();
  };
  group.querySelector("#mock-confirm-outcome").onchange = (e) => {
    S.confirmOutcome = e.target.value;
    S.confirmTries = 0;
  };
  group.querySelector("#mock-tmdb-key").onchange = (e) => {
    Object.assign(S.tmdb, {
      key: e.target.value,
      last: ["yours", "environment"].includes(e.target.value) ? "7c1e" : "",
      saved: false,
    });
    // Requests' rows and titles that aren't here need a key too (requests.js), so every page is drawn again.
    route();
  };
  group.querySelector("#mock-tmdb-key").value = S.tmdb.key;
  const bgRedraw = () => {
    if (location.hash.startsWith("#settings/libraries") || location.hash.startsWith("#title/")) route();
  };
  group.querySelector("#mock-bg-first").onchange = (e) => {
    S.bg.first = e.target.checked;
    bgRedraw();
  };
  group.querySelector("#mock-bg-copy").value = S.bg.copy;
  group.querySelector("#mock-bg-copy-works").onchange = (e) => {
    S.bg.copyWorks = e.target.checked;
  };
  group.querySelector("#mock-bg-copy").onchange = (e) => {
    S.bg.copy = e.target.value;
    S.bg.copyAt = 38;
    bgRedraw();
  };
  group.querySelector("#mock-admin").onchange = (e) => {
    mock.admin = e.target.checked;
    route();
  };
})();
